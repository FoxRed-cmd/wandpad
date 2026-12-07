namespace Wandpad.HostWindow.Core.Lifecycle;

/// <summary>
/// The core executable a window starts when it finds no Host. The default is
/// <c>wandpad.exe</c> beside the window, or one directory up in the installer's
/// packaged layout (the window lives in the <c>window</c> payload folder);
/// <c>WANDPAD_CORE_EXE</c> overrides it for tests and developer runs and is
/// inert in production.
/// </summary>
public static class CoreExecutable
{
    /// <summary>The executable shipped beside the Host window.</summary>
    public const string FileName = "wandpad.exe";

    /// <summary>Test-only override of the core executable path.</summary>
    public const string OverrideVariable = "WANDPAD_CORE_EXE";

    /// <summary>The absolute path the window should start.</summary>
    public static string Resolve(string? overridePath = null, string? baseDirectory = null)
    {
        var configured = string.IsNullOrWhiteSpace(overridePath)
            ? Environment.GetEnvironmentVariable(OverrideVariable)
            : overridePath;
        if (!string.IsNullOrWhiteSpace(configured))
        {
            return Path.GetFullPath(configured);
        }

        var directory = baseDirectory ?? AppContext.BaseDirectory;
        var sibling = Path.Combine(directory, FileName);
        if (File.Exists(sibling))
        {
            return sibling;
        }

        // The installer puts the window payload in `$INSTDIR\window`, so the
        // core is the parent directory's wandpad.exe. A development publish
        // folder has no packaged parent and keeps reporting the sibling.
        var parent = Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(directory));
        if (!string.IsNullOrEmpty(parent))
        {
            var packaged = Path.Combine(parent, FileName);
            if (File.Exists(packaged))
            {
                return packaged;
            }
        }
        return sibling;
    }
}
