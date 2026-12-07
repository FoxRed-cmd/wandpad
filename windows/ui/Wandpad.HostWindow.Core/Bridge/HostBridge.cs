using System.IO.Pipes;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow.Core.Bridge;

/// <summary>
/// Owns one connection to the Host core: the version handshake, the live
/// subscription, revision filtering and the commands the window can send.
///
/// The bridge is deliberately the only component that knows the wire format.
/// It hands a complete <see cref="HostState"/> to an <see cref="IHostStateSink"/>
/// after every change, so the view models never see JSON.
/// </summary>
public sealed class HostBridge : IAsyncDisposable, IPairingCommands
{
    private static readonly TimeSpan DefaultQuitTimeout = TimeSpan.FromSeconds(2);

    private static readonly TimeSpan DefaultCommandTimeout = TimeSpan.FromSeconds(2);

    private readonly IHostTransport _transport;
    private readonly IHostStateSink _sink;
    private readonly HostState _state = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private readonly SemaphoreSlim _commandLock = new(1, 1);
    private readonly object _commandGate = new();
    private TaskCompletionSource<CommandResult>? _pendingCommand;
    private HostConnectionStatus _connection = HostConnectionStatus.Connecting;
    private int _started;

    public HostBridge(IHostTransport transport, IHostStateSink sink)
    {
        _transport = transport;
        _sink = sink;
    }

    /// <summary>The latest connection state.</summary>
    public HostConnectionStatus Connection => _connection;

    /// <summary>A copy of the latest core state.</summary>
    public HostState State => _state.Clone();

    /// <summary>
    /// Connect, handshake, subscribe and read deltas until the stream ends or
    /// the token is cancelled. Never throws for an expected disconnect.
    /// </summary>
    public async Task RunAsync(CancellationToken cancellationToken = default)
    {
        if (Interlocked.Exchange(ref _started, 1) == 1)
        {
            throw new InvalidOperationException("the bridge can only run once");
        }

        Publish(HostConnectionStatus.Connecting);

        try
        {
            await _transport.ConnectAsync(cancellationToken).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            Publish(HostConnectionStatus.NotRunning());
            await DisposeQuietlyAsync().ConfigureAwait(false);
            return;
        }

        try
        {
            await SendAsync(ClientMessages.Command("hello"), cancellationToken).ConfigureAwait(false);
            var greeting = await ReadAsync(cancellationToken).ConfigureAwait(false);
            if (greeting is null)
            {
                Publish(HostConnectionStatus.Stopped());
                return;
            }

            switch (greeting)
            {
                case ErrorMessage error:
                    Publish(HostConnectionStatus.Refused(error.Code, error.Message));
                    return;
                case HelloOkMessage hello when hello.Proto != ProtocolVersion.Current:
                    Publish(HostConnectionStatus.Refused(
                        "protocol_mismatch",
                        $"the Host speaks protocol {hello.Proto}; this window speaks {ProtocolVersion.Current}"));
                    return;
                case HelloOkMessage:
                    break;
                default:
                    Publish(HostConnectionStatus.Refused(
                        "bad_request",
                        "the Host sent an unexpected handshake reply"));
                    return;
            }

            Publish(HostConnectionStatus.Connected);
            await SendAsync(ClientMessages.Command("subscribe"), cancellationToken)
                .ConfigureAwait(false);

            while (!cancellationToken.IsCancellationRequested)
            {
                var message = await ReadAsync(cancellationToken).ConfigureAwait(false);
                if (message is null)
                {
                    Publish(HostConnectionStatus.Stopped());
                    return;
                }

                if (message is ErrorMessage error)
                {
                    // A typed error belongs to the command this window just
                    // sent; the connection stays open for the next decision.
                    if (ResolveCommand(CommandResult.Refused(error.Code, error.Message)))
                    {
                        continue;
                    }
                    Publish(error.Message.Contains("shutting down", StringComparison.OrdinalIgnoreCase)
                        ? HostConnectionStatus.Stopped()
                        : HostConnectionStatus.Refused(error.Code, error.Message));
                    return;
                }

                if (message is ReplyMessage)
                {
                    ResolveCommand(CommandResult.Success);
                    continue;
                }

                // The snapshot is the whole truth. Everything before it is
                // either stale or will be repeated in it, so it is ignored
                // rather than applied to an empty projection.
                if (!_state.HasSnapshot && message is not SnapshotMessage)
                {
                    continue;
                }

                if (_state.Apply(message))
                {
                    _sink.ApplyState(_state.Clone());
                }
            }
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            Publish(HostConnectionStatus.Stopped());
        }
        catch (FormatException error)
        {
            Publish(HostConnectionStatus.Refused("bad_request", error.Message));
        }
        finally
        {
            ResolveCommand(CommandResult.Stopped());
            await DisposeQuietlyAsync().ConfigureAwait(false);
        }
    }

    /// <summary>End the active Session immediately. No confirmation, no waiting for a delta.</summary>
    public async Task<bool> DisconnectAsync(CancellationToken cancellationToken = default)
    {
        try
        {
            await SendAsync(ClientMessages.Command("disconnect"), cancellationToken)
                .ConfigureAwait(false);
            return true;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            return false;
        }
    }

    /// <summary>Create (or replace) the one-time pairing offer.</summary>
    public Task<CommandResult> StartPairingAsync(CancellationToken cancellationToken = default) =>
        SendCommandAsync(ClientMessages.PairingStart(), DefaultCommandTimeout, cancellationToken);

    /// <summary>Cancel the live pairing offer and deny a waiting request.</summary>
    public Task<CommandResult> CancelPairingAsync(CancellationToken cancellationToken = default) =>
        SendCommandAsync(ClientMessages.PairingCancel(), DefaultCommandTimeout, cancellationToken);

    /// <summary>Approve one pending pairing request.</summary>
    public Task<CommandResult> ApprovePairingAsync(
        string id,
        CancellationToken cancellationToken = default) =>
        SendCommandAsync(
            ClientMessages.PairingApprove(id),
            DefaultCommandTimeout,
            cancellationToken);

    /// <summary>Deny one pending pairing request with a stable reason code.</summary>
    public Task<CommandResult> DenyPairingAsync(
        string id,
        string? reason = "denied_by_user",
        CancellationToken cancellationToken = default) =>
        SendCommandAsync(
            ClientMessages.PairingDeny(id, reason),
            DefaultCommandTimeout,
            cancellationToken);

    /// <summary>
    /// Ask the core to stop and wait briefly for its reply. The caller closes
    /// the window whether or not the reply arrived, because the core may exit
    /// before its writer flushes.
    /// </summary>
    public async Task<bool> QuitAsync(
        TimeSpan? timeout = null,
        CancellationToken cancellationToken = default)
    {
        var result = await SendCommandAsync(
                ClientMessages.Command("quit"),
                timeout ?? DefaultQuitTimeout,
                cancellationToken)
            .ConfigureAwait(false);
        return result.Ok;
    }

    public async ValueTask DisposeAsync()
    {
        await DisposeQuietlyAsync().ConfigureAwait(false);
    }

    private async Task<CommandResult> SendCommandAsync(
        string line,
        TimeSpan timeout,
        CancellationToken cancellationToken)
    {
        await _commandLock.WaitAsync(cancellationToken).ConfigureAwait(false);
        var completion = new TaskCompletionSource<CommandResult>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        lock (_commandGate)
        {
            _pendingCommand = completion;
        }

        try
        {
            try
            {
                await SendAsync(line, cancellationToken).ConfigureAwait(false);
            }
            catch (Exception error) when (IsConnectionFailure(error))
            {
                return CommandResult.Stopped();
            }

            using var timeoutSource =
                CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            timeoutSource.CancelAfter(timeout);
            try
            {
                return await completion.Task.WaitAsync(timeoutSource.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return CommandResult.Stopped();
            }
        }
        finally
        {
            lock (_commandGate)
            {
                if (ReferenceEquals(_pendingCommand, completion))
                {
                    _pendingCommand = null;
                }
            }
            _commandLock.Release();
        }
    }

    /// <summary>
    /// Resolve the command currently waiting for a reply. Returns <c>false</c>
    /// when no command is waiting, so an unsolicited error keeps its fatal
    /// meaning.
    /// </summary>
    private bool ResolveCommand(CommandResult result)
    {
        TaskCompletionSource<CommandResult>? pending;
        lock (_commandGate)
        {
            pending = _pendingCommand;
        }
        return pending?.TrySetResult(result) ?? false;
    }

    private async Task SendAsync(string line, CancellationToken cancellationToken)
    {
        await _writeLock.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            await _transport.WriteLineAsync(line, cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _writeLock.Release();
        }
    }

    private async Task<HostMessage?> ReadAsync(CancellationToken cancellationToken)
    {
        var line = await _transport.ReadLineAsync(cancellationToken).ConfigureAwait(false);
        if (line is null)
        {
            return null;
        }
        if (string.IsNullOrWhiteSpace(line))
        {
            return new ReplyMessage(ProtocolVersion.Current, string.Empty);
        }
        return HostMessageParser.Parse(line);
    }

    private void Publish(HostConnectionStatus status)
    {
        _connection = status;
        _sink.ApplyConnection(status);
    }

    private async Task DisposeQuietlyAsync()
    {
        try
        {
            await _transport.DisposeAsync().ConfigureAwait(false);
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            // Disposing a broken pipe is not a user-visible failure.
        }
    }

    private static bool IsConnectionFailure(Exception error) =>
        error is IOException
            or TimeoutException
            or UnauthorizedAccessException
            or ObjectDisposedException
            or InvalidOperationException
            or NotSupportedException
            or System.Security.SecurityException;
}
