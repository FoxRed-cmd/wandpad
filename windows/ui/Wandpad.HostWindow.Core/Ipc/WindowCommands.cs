namespace Wandpad.HostWindow.Core.Ipc;

/// <summary>
/// The commands the core addresses to a connected window. The core library
/// stays UI-free; the app implements this on its window.
/// </summary>
public interface IWindowCommandSink
{
    /// <summary>Show the window; when <paramref name="focus"/> is false, do not steal focus.</summary>
    void Show(bool focus);

    /// <summary>Bring one page to the front.</summary>
    void Navigate(string page);
}

/// <summary>The pages a window can open on.</summary>
public enum WindowPage
{
    Status,
    Pair,
    Clients,
    Settings,
}

/// <summary>The <c>--page &lt;page&gt;</c> argument a launcher passes to a new window.</summary>
public static class WindowPageArgument
{
    /// <summary>The option name shared with the Rust core's window launcher.</summary>
    public const string Option = "--page";

    /// <summary>The page named on the command line, or <see cref="WindowPage.Status"/>.</summary>
    public static WindowPage Parse(IReadOnlyList<string> arguments)
    {
        for (var index = 0; index < arguments.Count - 1; index++)
        {
            if (string.Equals(arguments[index], Option, StringComparison.OrdinalIgnoreCase))
            {
                return FromName(arguments[index + 1]);
            }
        }
        return WindowPage.Status;
    }

    /// <summary>The wire spelling, or Status for anything unknown.</summary>
    public static WindowPage FromName(string? name) => name?.ToLowerInvariant() switch
    {
        "pair" => WindowPage.Pair,
        "clients" => WindowPage.Clients,
        "settings" => WindowPage.Settings,
        _ => WindowPage.Status,
    };

    /// <summary>The navigation tag the shell understands.</summary>
    public static string Tag(WindowPage page) => page switch
    {
        WindowPage.Pair => "pair",
        WindowPage.Clients => "clients",
        WindowPage.Settings => "settings",
        _ => "status",
    };
}

/// <summary>
/// The <c>--no-focus</c> argument: the core starts a window for a takeover
/// raise, and it must appear without taking focus from the app the person is
/// typing in.
/// </summary>
public static class WindowFocusArgument
{
    /// <summary>The option name shared with the Rust core's window launcher.</summary>
    public const string Option = "--no-focus";

    /// <summary>Whether a normal launch should activate its window.</summary>
    public static bool ShouldFocus(IReadOnlyList<string> arguments) =>
        !arguments.Any(argument =>
            string.Equals(argument, Option, StringComparison.OrdinalIgnoreCase));
}
