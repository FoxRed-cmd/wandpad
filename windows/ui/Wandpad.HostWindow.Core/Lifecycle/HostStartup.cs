using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow.Core.Lifecycle;

/// <summary>
/// The window-side startup state machine: connect to an existing Host, start
/// the sibling core when there is none, retry with bounded backoff until its
/// channel appears, and explain a failure with the expected executable path.
///
/// One instance survives reconnects. <see cref="StartAsync"/> may be called
/// again after the Host stopped, which is how the window's "Start Host" action
/// works; it never starts a second core while one is answering.
/// </summary>
public sealed class HostStartup
{
    private readonly StartupSink _sink;
    private readonly Func<IHostStateSink, HostBridge> _bridgeFactory;
    private readonly ICoreLauncher _launcher;
    private readonly IStartupClock _clock;
    private readonly RetryPolicy _policy;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private HostBridge? _bridge;

    public HostStartup(
        IHostStateSink sink,
        Func<IHostStateSink, HostBridge> bridgeFactory,
        ICoreLauncher launcher,
        IStartupClock clock,
        RetryPolicy? policy = null)
    {
        _sink = new StartupSink(sink);
        _bridgeFactory = bridgeFactory;
        _launcher = launcher;
        _clock = clock;
        _policy = policy ?? RetryPolicy.Default;
    }

    /// <summary>The current displayable state.</summary>
    public HostConnectionStatus Status => _sink.Status;

    /// <summary>The expected core path, named in a failure.</summary>
    public string CoreExecutablePath => _launcher.ExecutablePath;

    /// <summary>The bridge of the current connection, when one is live.</summary>
    public HostBridge? Bridge => _bridge;

    /// <summary>
    /// Run one startup attempt and then keep the connection until it ends or
    /// is cancelled. Returns the final state; cancellation is not a failure.
    /// </summary>
    public async Task<HostConnectionStatus> StartAsync(CancellationToken cancellationToken = default)
    {
        await _gate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            _sink.Publish(HostConnectionStatus.Connecting);
            var first = await ConnectOnceAsync(cancellationToken).ConfigureAwait(false);
            if (cancellationToken.IsCancellationRequested)
            {
                return Status;
            }
            if (first != HostRunResult.NotAvailable)
            {
                // An existing Host answered, refused us, or ended: the bridge
                // has already published the state to display.
                return Status;
            }
            return await StartCoreAndRetryAsync(cancellationToken).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return Status;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>End the Session through the current connection, if any.</summary>
    public Task<bool> DisconnectAsync(CancellationToken cancellationToken = default) =>
        _bridge?.DisconnectAsync(cancellationToken) ?? Task.FromResult(false);

    /// <summary>Ask the core to stop through the current connection, if any.</summary>
    public Task<bool> QuitAsync(
        TimeSpan? timeout = null,
        CancellationToken cancellationToken = default) =>
        _bridge?.QuitAsync(timeout, cancellationToken) ?? Task.FromResult(false);

    /// <summary>Report this window's visibility through the current connection.</summary>
    public Task ReportVisibilityAsync(
        bool visible,
        CancellationToken cancellationToken = default) =>
        _bridge?.ReportVisibilityAsync(visible, cancellationToken) ?? Task.CompletedTask;

    private async Task<HostRunResult> ConnectOnceAsync(CancellationToken cancellationToken)
    {
        var bridge = _bridgeFactory(_sink);
        _bridge = bridge;
        try
        {
            return await bridge.RunAsync(cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _bridge = null;
            await bridge.DisposeAsync().ConfigureAwait(false);
        }
    }

    private async Task<HostConnectionStatus> StartCoreAndRetryAsync(
        CancellationToken cancellationToken)
    {
        ICoreProcess process;
        try
        {
            process = await _launcher.LaunchAsync(cancellationToken).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return Status;
        }
        catch (Exception error) when (IsLaunchFailure(error))
        {
            return _sink.Publish(HostConnectionStatus.StartFailed(
                _launcher.ExecutablePath,
                Describe(error)));
        }

        using (process)
        {
            _sink.Publish(HostConnectionStatus.StartingCore(_launcher.ExecutablePath));
            var deadline = _clock.Now + _policy.Budget;
            var delay = _policy.InitialDelay;

            while (!cancellationToken.IsCancellationRequested && _clock.Now < deadline)
            {
                await _clock.DelayAsync(delay, cancellationToken).ConfigureAwait(false);
                if (cancellationToken.IsCancellationRequested)
                {
                    return Status;
                }

                var result = await ConnectOnceAsync(cancellationToken).ConfigureAwait(false);
                if (cancellationToken.IsCancellationRequested)
                {
                    return Status;
                }
                if (result != HostRunResult.NotAvailable)
                {
                    return Status;
                }
                if (process.HasExited)
                {
                    return _sink.Publish(HostConnectionStatus.StartFailed(
                        _launcher.ExecutablePath,
                        "the Host stopped before its channel appeared"));
                }
                delay = _policy.Next(delay);
            }

            if (cancellationToken.IsCancellationRequested)
            {
                return Status;
            }
            return _sink.Publish(HostConnectionStatus.StartFailed(
                _launcher.ExecutablePath,
                $"the Host did not answer within {_policy.Budget.TotalSeconds:0.#} seconds"));
        }
    }

    private static bool IsLaunchFailure(Exception error) =>
        error is System.ComponentModel.Win32Exception
            or FileNotFoundException
            or DirectoryNotFoundException
            or UnauthorizedAccessException
            or InvalidOperationException
            or IOException
            or NotSupportedException;

    private static string Describe(Exception error) =>
        string.IsNullOrWhiteSpace(error.Message)
            ? error.GetType().Name
            : error.Message;

    /// <summary>
    /// Holds the state shown to the window. The bridge's "nothing on the pipe"
    /// report is an input to this machine, not something to flash on screen.
    /// </summary>
    private sealed class StartupSink(IHostStateSink inner) : IHostStateSink
    {
        public HostConnectionStatus Status { get; private set; } = HostConnectionStatus.Connecting;

        public void ApplyState(HostState state) => inner.ApplyState(state);

        public void ApplyConnection(HostConnectionStatus status)
        {
            if (status.State == HostConnectionState.Connecting)
            {
                return;
            }
            if (status.State == HostConnectionState.Stopped && status.Code == "host_not_running")
            {
                return;
            }
            Publish(status);
        }

        public HostConnectionStatus Publish(HostConnectionStatus status)
        {
            Status = status;
            inner.ApplyConnection(status);
            return status;
        }
    }
}
