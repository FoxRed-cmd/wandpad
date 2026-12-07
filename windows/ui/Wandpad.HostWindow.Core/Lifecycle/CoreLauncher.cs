using System.Diagnostics;

namespace Wandpad.HostWindow.Core.Lifecycle;

/// <summary>A core process the startup state machine can observe.</summary>
public interface ICoreProcess : IDisposable
{
    /// <summary>Whether the process has already gone.</summary>
    bool HasExited { get; }
}

/// <summary>Starts the core when the window is opened on its own.</summary>
public interface ICoreLauncher
{
    /// <summary>The path a user-facing failure must name.</summary>
    string ExecutablePath { get; }

    /// <summary>Start the core, or throw with a user-readable reason.</summary>
    Task<ICoreProcess> LaunchAsync(CancellationToken cancellationToken);
}

/// <summary>
/// Starts the sibling core with <c>--minimized</c>, so the core does not try to
/// open a second window while this one is connecting. No secret is passed on
/// the command line; the child inherits the same per-user channel name.
/// </summary>
public sealed class CoreLauncher(string executablePath) : ICoreLauncher
{
    /// <summary>The launcher for the published layout.</summary>
    public static CoreLauncher ForWindow() => new(CoreExecutable.Resolve());

    public string ExecutablePath { get; } = executablePath;

    public Task<ICoreProcess> LaunchAsync(CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        if (!File.Exists(ExecutablePath))
        {
            return Task.FromException<ICoreProcess>(new FileNotFoundException(
                "the Host executable was not found",
                ExecutablePath));
        }

        // `--minimized` keeps the core from opening its own window while this
        // one connects; `--from-window` keeps a racing second core from asking
        // the already-running Host to open yet another one.
        var start = new ProcessStartInfo(ExecutablePath, "--minimized --from-window")
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = Path.GetDirectoryName(ExecutablePath) ?? AppContext.BaseDirectory,
        };
        try
        {
            var process = Process.Start(start)
                ?? throw new InvalidOperationException($"could not start {ExecutablePath}");
            return Task.FromResult<ICoreProcess>(new SystemCoreProcess(process));
        }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception
                                        or InvalidOperationException)
        {
            return Task.FromException<ICoreProcess>(error);
        }
    }

    private sealed class SystemCoreProcess(Process process) : ICoreProcess
    {
        public bool HasExited
        {
            get
            {
                try
                {
                    return process.HasExited;
                }
                catch (InvalidOperationException)
                {
                    // The process was already reaped.
                    return true;
                }
            }
        }

        public void Dispose() => process.Dispose();
    }
}
