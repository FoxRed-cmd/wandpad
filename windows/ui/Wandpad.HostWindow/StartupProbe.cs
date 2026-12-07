using System.Text.Json;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Windows.UI.ViewManagement;

namespace Wandpad.HostWindow;

/// <summary>
/// Writes a one-line JSON report when WANDPAD_HOSTWINDOW_PROBE points at a file.
/// This exists so a clean-VM check can prove which backdrop, theme, accent and
/// DPI the window actually got, instead of guessing from a screenshot. It is
/// inert unless the variable is set; remove it with the spike if #27 does not
/// keep using it for the manual checklist.
/// </summary>
internal static class StartupProbe
{
    internal static void WriteIfRequested(Window window, Microsoft.UI.Xaml.Controls.Panel root, uint dpi)
    {
        var path = Environment.GetEnvironmentVariable("WANDPAD_HOSTWINDOW_PROBE");
        if (string.IsNullOrWhiteSpace(path))
        {
            return;
        }

        var accent = new UISettings().GetColorValue(UIColorType.Accent);
        var report = new
        {
            osVersion = Environment.OSVersion.Version.ToString(),
            processArchitecture = System.Runtime.InteropServices.RuntimeInformation.ProcessArchitecture.ToString(),
            micaSupported = MicaController.IsSupported(),
            forcedFallback = Environment.GetEnvironmentVariable("WANDPAD_HOSTWINDOW_FORCE_NO_MICA") == "1",
            systemBackdrop = window.SystemBackdrop?.GetType().FullName,
            rootBackground = root.Background?.ToString(),
            actualTheme = root.ActualTheme.ToString(),
            accent = $"#{accent.R:X2}{accent.G:X2}{accent.B:X2}",
            dpi,
            windowX = window.AppWindow.Position.X,
            windowY = window.AppWindow.Position.Y,
            windowWidth = window.AppWindow.Size.Width,
            windowHeight = window.AppWindow.Size.Height,
        };

        try
        {
            File.WriteAllText(path, JsonSerializer.Serialize(report));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // The probe is diagnostic only; never fail the app because the
            // requested report path is unwritable.
        }
    }
}
