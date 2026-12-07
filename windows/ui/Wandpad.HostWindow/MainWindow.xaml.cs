using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;

namespace Wandpad.HostWindow;

/// <summary>
/// The Host window shell. Ticket #27 grows this into a NavigationView with the
/// Status, Pair, Clients and Settings pages; for now it hosts the static
/// Status-shaped page and proves the delivery.
/// </summary>
public sealed partial class MainWindow : Window
{
    // Logical window size in device-independent pixels. Converted to physical
    // pixels for the window's current monitor so the initial size is the same
    // at 100%, 150% and 200% scaling.
    private const int InitialWidth = 980;
    private const int InitialHeight = 720;

    public MainWindow()
    {
        InitializeComponent();

        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);

        ApplyBackdrop();
        var dpi = ResizeForCurrentDpi();

        RootFrame.Navigate(typeof(Views.StatusPage));
        StartupProbe.WriteIfRequested(this, RootGrid, dpi);
    }

    /// <summary>
    /// Mica on Windows 11 22H2+, a solid system-coloured page background
    /// everywhere else (ADR-0007). MicaController.IsSupported() is false on
    /// Windows 10 and on Windows 11 builds without Mica.
    ///
    /// WANDPAD_HOSTWINDOW_FORCE_NO_MICA=1 exercises the Windows 10 path on a
    /// Windows 11 machine so the fallback can be verified without a second OS.
    /// </summary>
    private void ApplyBackdrop()
    {
        var forceFallback = Environment.GetEnvironmentVariable("WANDPAD_HOSTWINDOW_FORCE_NO_MICA") == "1";
        if (!forceFallback && MicaController.IsSupported())
        {
            SystemBackdrop = new MicaBackdrop();
            return;
        }

        RootGrid.Background = (Brush)Application.Current.Resources["ApplicationPageBackgroundThemeBrush"];
    }

    private uint ResizeForCurrentDpi()
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
        var dpi = GetDpiForWindow(hwnd);
        var scale = dpi / 96.0;
        AppWindow.Resize(new SizeInt32(
            (int)(InitialWidth * scale),
            (int)(InitialHeight * scale)));
        return dpi;
    }

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hwnd);
}
