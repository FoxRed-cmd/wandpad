namespace Wandpad.HostWindow.Core.Lifecycle;

/// <summary>
/// The core executable a window starts when it finds no Host. The default is
/// the sibling <c>wandpad.exe</c>; <c>WANDPAD_CORE_EXE</c> overrides it for
/// tests and developer runs and is inert in production.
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
        return Path.Combine(baseDirectory ?? AppContext.BaseDirectory, FileName);
    }
}
