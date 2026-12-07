using System.IO.Pipes;
using System.Text;

namespace Wandpad.HostWindow.Core.Ipc;

/// <summary>The byte transport under the JSON-lines protocol.</summary>
public interface IHostTransport : IAsyncDisposable
{
    /// <summary>Open the channel or throw when the Host is not running.</summary>
    Task ConnectAsync(CancellationToken cancellationToken);

    /// <summary>Read one line, or <c>null</c> at end of stream.</summary>
    Task<string?> ReadLineAsync(CancellationToken cancellationToken);

    /// <summary>Write one complete line, including its terminator.</summary>
    Task WriteLineAsync(string line, CancellationToken cancellationToken);
}

/// <summary>
/// The real transport: a named pipe created by the Rust core, spoken as UTF-8
/// JSON lines with a bare line feed.
/// </summary>
public sealed class NamedPipeTransport : IHostTransport
{
    private static readonly TimeSpan DefaultConnectTimeout = TimeSpan.FromSeconds(2);

    private readonly string _pipeName;
    private readonly TimeSpan _connectTimeout;
    private NamedPipeClientStream? _pipe;
    private StreamReader? _reader;
    private StreamWriter? _writer;

    public NamedPipeTransport(string pipeName, TimeSpan? connectTimeout = null)
    {
        _pipeName = pipeName;
        _connectTimeout = connectTimeout ?? DefaultConnectTimeout;
    }

    public async Task ConnectAsync(CancellationToken cancellationToken)
    {
        // `NamedPipeClientStream` maps to `\\.\pipe\<name>`, the same name the
        // Rust `GenericNamespaced` listener creates.
        var pipe = new NamedPipeClientStream(
            ".",
            _pipeName,
            PipeDirection.InOut,
            PipeOptions.Asynchronous);

        try
        {
            // The cancellation-only overload does not honour its token for a
            // missing Windows pipe; the timeout overload actually returns.
            var milliseconds = (int)Math.Clamp(
                _connectTimeout.TotalMilliseconds,
                1,
                int.MaxValue);
            await pipe.ConnectAsync(milliseconds, cancellationToken).ConfigureAwait(false);
        }
        catch
        {
            pipe.Dispose();
            throw;
        }

        _pipe = pipe;
        _writer = new StreamWriter(pipe, new UTF8Encoding(false))
        {
            AutoFlush = true,
            NewLine = "\n",
        };
        _reader = new StreamReader(pipe, new UTF8Encoding(false));
    }

    public async Task<string?> ReadLineAsync(CancellationToken cancellationToken)
    {
        var reader = _reader ?? throw new InvalidOperationException("connect first");
        return await reader.ReadLineAsync(cancellationToken).ConfigureAwait(false);
    }

    public async Task WriteLineAsync(string line, CancellationToken cancellationToken)
    {
        var writer = _writer ?? throw new InvalidOperationException("connect first");
        await writer.WriteLineAsync(line.AsMemory(), cancellationToken).ConfigureAwait(false);
    }

    public async ValueTask DisposeAsync()
    {
        if (_writer is not null)
        {
            await _writer.DisposeAsync().ConfigureAwait(false);
            _writer = null;
        }
        _reader?.Dispose();
        _reader = null;
        if (_pipe is not null)
        {
            await _pipe.DisposeAsync().ConfigureAwait(false);
            _pipe = null;
        }
    }
}
