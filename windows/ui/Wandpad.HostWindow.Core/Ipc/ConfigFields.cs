namespace Wandpad.HostWindow.Core.Ipc;

/// <summary>
/// The wire names of the settings a <c>set</c> command may change. They are
/// <c>camelCase</c> like every other IPC field; a typo in C# is a compile error
/// instead of a refused command at runtime.
/// </summary>
public static class ConfigFields
{
    public const string Port = "port";

    public const string Sensitivity = "sensitivity";

    public const string HostLayout = "hostLayout";

    public const string Autostart = "autostart";

    public const string StartMinimized = "startMinimized";
}
