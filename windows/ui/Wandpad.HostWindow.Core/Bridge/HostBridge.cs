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
public sealed class HostBridge : IAsyncDisposable
{
    private static readonly TimeSpan DefaultQuitTimeout = TimeSpan.FromSeconds(2);

    private readonly IHostTransport _transport;
    private readonly IHostStateSink _sink;
    private readonly IWindowCommandSink? _window;
    private readonly IHostMessageSink? _messages;
    private readonly HostState _state = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private TaskCompletionSource<bool>? _commandReply;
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
                    if (error.Message.Contains("shutting down", StringComparison.OrdinalIgnoreCase))
                    {
                        Publish(HostConnectionStatus.Stopped());
                        return HostRunResult.Ended;
                    }
                    // Before the snapshot an error can only be the handshake.
                    // After it, a rejected `set` is a displayable error and the
                    // feed stays live (the connection must not drop on a typo).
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
                    _commandReply?.TrySetResult(true);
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
            _commandReply?.TrySetResult(false);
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
        var reply = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _commandReply = reply;
        try
        {
            await SendAsync(ClientMessages.Command("quit"), cancellationToken).ConfigureAwait(false);
        }
        catch (Exception error) when (IsConnectionFailure(error))
        {
            if (ReferenceEquals(_commandReply, reply))
            {
                _commandReply = null;
            }
            return false;
        }

        using var timeoutSource = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeoutSource.CancelAfter(timeout ?? DefaultQuitTimeout);
        try
        {
            return await reply.Task.WaitAsync(timeoutSource.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            return false;
        }
        finally
        {
            if (ReferenceEquals(_commandReply, reply))
            {
                _commandReply = null;
            }
        }
    }

    public async ValueTask DisposeAsync()
    {
        await DisposeQuietlyAsync().ConfigureAwait(false);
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
