using System.IO.Pipes;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow.Core.Bridge;

/// <summary>What ended one bridge run.</summary>
public enum HostRunResult
{
    /// <summary>The pipe was missing or could not be reached.</summary>
    NotAvailable,

    /// <summary>The connection opened and then the Host went away.</summary>
    Ended,

    /// <summary>The Host refused the handshake or a message.</summary>
    Refused,

    /// <summary>The caller cancelled the run.</summary>
    Cancelled,
}

/// <summary>
/// Owns one connection to the Host core: the version handshake, the live
/// subscription, revision filtering and the commands the window can send.
///
/// The bridge is deliberately the only component that knows the wire format.
/// It hands a complete <see cref="HostState"/> to an <see cref="IHostStateSink"/>
/// after every change, so the view models never see JSON.
/// </summary>
public sealed class HostBridge : IAsyncDisposable, IPairingCommands, ITakeoverCommands, IPairingAdminCommands
{
    private static readonly TimeSpan DefaultQuitTimeout = TimeSpan.FromSeconds(2);

    private static readonly TimeSpan DefaultCommandTimeout = TimeSpan.FromSeconds(2);

    private readonly IHostTransport _transport;
    private readonly IHostStateSink _sink;
    private readonly IWindowCommandSink? _window;
    private readonly IHostMessageSink? _messages;
    private readonly HostState _state = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private readonly SemaphoreSlim _commandLock = new(1, 1);
    private readonly object _commandGate = new();
    private TaskCompletionSource<CommandResult>? _pendingCommand;
    private HostConnectionStatus _connection = HostConnectionStatus.Connecting;
    private int _started;

    public HostBridge(
        IHostTransport transport,
        IHostStateSink sink,
        IWindowCommandSink? window = null,
        IHostMessageSink? messages = null)
    {
        _transport = transport;
        _sink = sink;
        _window = window;
        _messages = messages;
    }

    /// <summary>The latest connection state.</summary>
    public HostConnectionStatus Connection => _connection;

    /// <summary>A copy of the latest core state.</summary>
    public HostState State => _state.Clone();

    /// <summary>
    /// Connect, handshake, subscribe and read deltas until the stream ends or
    /// the token is cancelled. Never throws for an expected disconnect.
    /// </summary>
    public async Task<HostRunResult> RunAsync(CancellationToken cancellationToken = default)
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
            return HostRunResult.Cancelled;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            // The startup state machine decides whether to launch the core;
            // the bridge only reports that this attempt found nothing.
            Publish(HostConnectionStatus.NotRunning());
            await DisposeQuietlyAsync().ConfigureAwait(false);
            return HostRunResult.NotAvailable;
        }

        try
        {
            await SendAsync(ClientMessages.Command("hello"), cancellationToken).ConfigureAwait(false);
            var greeting = await ReadAsync(cancellationToken).ConfigureAwait(false);
            if (greeting is null)
            {
                Publish(HostConnectionStatus.Stopped());
                return HostRunResult.Ended;
            }

            switch (greeting)
            {
                case ErrorMessage error:
                    Publish(HostConnectionStatus.Refused(error.Code, error.Message));
                    return HostRunResult.Refused;
                case HelloOkMessage hello when hello.Proto != ProtocolVersion.Current:
                    Publish(HostConnectionStatus.Refused(
                        "protocol_mismatch",
                        $"the Host speaks protocol {hello.Proto}; this window speaks {ProtocolVersion.Current}"));
                    return HostRunResult.Refused;
                case HelloOkMessage:
                    break;
                default:
                    Publish(HostConnectionStatus.Refused(
                        "bad_request",
                        "the Host sent an unexpected handshake reply"));
                    return HostRunResult.Refused;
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
                    return HostRunResult.Ended;
                }

                if (message is ErrorMessage error)
                {
                    // A typed error belongs to the command this window just
                    // sent; the connection stays open for the next decision.
                    if (ResolveCommand(CommandResult.Refused(error.Code, error.Message)))
                    {
                        continue;
                    }

                    // The core's live feed ends with a typed code, never a
                    // phrase: matching display prose would break on wording.
                    if (error.Code == "host_stopping")
                    {
                        Publish(HostConnectionStatus.Stopped());
                        return HostRunResult.Ended;
                    }
                    // Before the snapshot an error can only be the handshake.
                    // After it, a rejected command is a displayable error and
                    // the feed stays live (the connection must not drop on a
                    // typo or a stale consent id).
                    if (!_state.HasSnapshot || IsConnectionLevel(error.Code))
                    {
                        Publish(HostConnectionStatus.Refused(error.Code, error.Message));
                        return HostRunResult.Refused;
                    }
                    if (_state.Apply(message))
                    {
                        _messages?.ApplyMessage(message);
                        _sink.ApplyState(_state.Clone());
                    }
                    continue;
                }

                if (message is ReplyMessage)
                {
                    ResolveCommand(CommandResult.Success);
                    continue;
                }

                // Window commands are addressed to this process, not state.
                if (message is WindowShowMessage show)
                {
                    _window?.Show(show.Focus);
                    continue;
                }

                if (message is WindowNavigateMessage navigate)
                {
                    _window?.Navigate(navigate.Page);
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
                    _messages?.ApplyMessage(message);
                    _sink.ApplyState(_state.Clone());
                }
            }

            return HostRunResult.Cancelled;
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return HostRunResult.Cancelled;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            Publish(HostConnectionStatus.Stopped());
            return HostRunResult.Ended;
        }
        catch (FormatException error)
        {
            Publish(HostConnectionStatus.Refused("bad_request", error.Message));
            return HostRunResult.Refused;
        }
        finally
        {
            ResolveCommand(CommandResult.Stopped());
            await DisposeQuietlyAsync().ConfigureAwait(false);
        }
    }

    /// <summary>
    /// Send a field-level <c>set</c>. The core applies it, echoes the accepted
    /// value in <c>set_ack</c> and persists it after it settles.
    /// </summary>
    public async Task<bool> SetAsync(
        string field,
        object? value,
        CancellationToken cancellationToken = default)
    {
        try
        {
            await SendAsync(ClientMessages.Set(field, value), cancellationToken)
                .ConfigureAwait(false);
            return true;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            return false;
        }
    }

    /// <summary>
    /// Ask the core to restore the stored full-text grant or open a new one.
    /// The core owns the portal dialog; the window only asks.
    /// </summary>
    public async Task<bool> TextOpenAsync(CancellationToken cancellationToken = default)
    {
        try
        {
            await SendAsync(ClientMessages.Command("text_open"), cancellationToken)
                .ConfigureAwait(false);
            return true;
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            return false;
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

    /// <summary>Remove one saved Pairing and close its live Session.</summary>
    public Task<CommandResult> RevokePairingAsync(
        string id,
        CancellationToken cancellationToken = default) =>
        SendCommandAsync(
            ClientMessages.PairingRevoke(id),
            DefaultCommandTimeout,
            cancellationToken);

    /// <summary>Allow one pending takeover request.</summary>
    public Task<CommandResult> AllowTakeoverAsync(
        string id,
        CancellationToken cancellationToken = default) =>
        SendCommandAsync(
            ClientMessages.TakeoverAllow(id),
            DefaultCommandTimeout,
            cancellationToken);

    /// <summary>Deny one pending takeover request with an English reason.</summary>
    public Task<CommandResult> DenyTakeoverAsync(
        string id,
        string? reason = null,
        CancellationToken cancellationToken = default) =>
        SendCommandAsync(
            ClientMessages.TakeoverDeny(id, reason),
            DefaultCommandTimeout,
            cancellationToken);

    /// <summary>
    /// Tell the core whether this window is shown and not minimized, so the
    /// notifier and the takeover prompt know whether a toast is the only way
    /// to reach the person at the Host. Best effort.
    /// </summary>
    public async Task ReportVisibilityAsync(
        bool visible,
        CancellationToken cancellationToken = default)
    {
        try
        {
            await SendAsync(ClientMessages.WindowVisible(visible), cancellationToken)
                .ConfigureAwait(false);
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            // A window that is closing cannot report; the core clears the flag
            // when the pipe closes.
        }
    }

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

    private static bool IsConnectionLevel(string code) => code is
        "protocol_mismatch" or "handshake_required" or "forbidden";

    private static bool IsConnectionFailure(Exception error) =>
        error is IOException
            or TimeoutException
            or UnauthorizedAccessException
            or ObjectDisposedException
            or InvalidOperationException
            or NotSupportedException
            or System.Security.SecurityException;
}
