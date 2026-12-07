using System.Reflection;
using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;

namespace Wandpad.HostWindow;

/// <summary>
/// The Host window shell: a NavigationView with Status / Pair / Clients /
/// Settings and a footer of actions. Closing this window exits only this
/// process; the core, the tray and the Session keep running (ADR-0006).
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

        Title = ResourceText.Get("AppTitle");
        AppTitleBar.Title = ResourceText.Get("AppTitle");

        NavView.SelectedItem = StatusItem;
        ContentFrame.Navigate(typeof(Views.StatusPage));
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

    private void NavView_SelectionChanged(
        NavigationView sender,
        NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItemContainer?.Tag is not string tag)
        {
            return;
        }

        var page = tag switch
        {
            "status" => typeof(Views.StatusPage),
            "pair" => typeof(Views.PairPage),
            "clients" => typeof(Views.ClientsPage),
            "settings" => typeof(Views.SettingsPage),
            _ => null,
        };
        if (page is not null && ContentFrame.CurrentSourcePageType != page)
        {
            ContentFrame.Navigate(page);
        }
    }

    private async void NavView_ItemInvoked(
        NavigationView sender,
        NavigationViewItemInvokedEventArgs args)
    {
        if (args.InvokedItemContainer?.Tag is not string tag)
        {
            return;
        }

        switch (tag)
        {
            case "disconnect":
                // The kill switch acts immediately, with no confirmation.
                if (((App)Application.Current).Bridge is { } bridge)
                {
                    await bridge.DisconnectAsync();
                }
                break;
            case "about":
                await ShowAboutAsync();
                break;
            case "quit":
                await QuitAsync();
                break;
        }
    }

    /// <summary>About is a dialog so it does not add a taskbar window.</summary>
    private async Task ShowAboutAsync()
    {
        var status = ((App)Application.Current).Status;
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Get("AboutDescription"),
            TextWrapping = TextWrapping.Wrap,
        });
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("AboutWindowVersion", WindowVersion()),
            Foreground = SecondaryTextBrush(),
        });
        content.Children.Add(new TextBlock
        {
            Text = status.HostVersion is { Length: > 0 } hostVersion
                ? ResourceText.Format("AboutHostVersion", hostVersion)
                : ResourceText.Get("AboutHostNotConnected"),
            Foreground = SecondaryTextBrush(),
        });

        var dialog = new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = ResourceText.Get("AboutTitle"),
            Content = content,
            CloseButtonText = ResourceText.Get("AboutClose"),
            DefaultButton = ContentDialogButton.Close,
        };
        await dialog.ShowAsync();
    }

    /// <summary>
    /// Ask the core to stop, wait briefly for its reply, then close. The window
    /// closes even when the reply is lost: the core may exit before it flushes.
    /// </summary>
    private async Task QuitAsync()
    {
        if (((App)Application.Current).Bridge is { } bridge)
        {
            await bridge.QuitAsync();
        }
        Close();
    }

    private static Brush SecondaryTextBrush() =>
        Application.Current.Resources.TryGetValue("TextFillColorSecondaryBrush", out var value)
            && value is Brush brush
            ? brush
            : new SolidColorBrush(Microsoft.UI.Colors.Gray);

    private static string WindowVersion() =>
        typeof(MainWindow).Assembly
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion
        ?? typeof(MainWindow).Assembly.GetName().Version?.ToString(3)
        ?? "unknown";

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hwnd);
}
