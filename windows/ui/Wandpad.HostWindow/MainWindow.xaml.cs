using System.Reflection;
using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.ViewModels;
using Windows.Graphics;

namespace Wandpad.HostWindow;

/// <summary>
/// The Host window shell: a NavigationView with Status / Pair / Clients /
/// Settings and a footer of actions. Closing this window exits only this
/// process; the core, the tray and the Session keep running (ADR-0006).
/// </summary>
public sealed partial class MainWindow : Window, IWindowCommandSink
{
    // Logical window size in device-independent pixels. Converted to physical
    // pixels for the window's current monitor so the initial size is the same
    // at 100%, 150% and 200% scaling.
    private const int InitialWidth = 980;
    private const int InitialHeight = 720;
    private const int SwShowNoActivate = 4;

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

        VisibilityChanged += (_, _) => ReportVisibility();
        Activated += (_, _) => ReportVisibility();
        AppWindow.Changed += (_, args) =>
        {
            if (args.DidVisibilityChange || args.DidPresenterChange)
            {
                ReportVisibility();
            }
        };
        App.Status.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(StatusViewModel.IsConnectionProblem)
                && App.Status.IsConnectionProblem)
            {
                // A Host that stopped under another page must still say so.
                NavigateTo(WindowPage.Status);
            }
            if (args.PropertyName == nameof(StatusViewModel.IsConnected))
            {
                ReportVisibility();
            }
        };
        Closed += (_, _) => _ = App.ReportVisibilityAsync(false);
    }

    private App App => (App)Application.Current;

    /// <summary>
    /// Whether this window is shown and not minimized. This is exactly the
    /// value the notifier and the takeover prompt need: a minimized window is
    /// not somewhere the person will see a request.
    /// </summary>
    public bool IsShownOnScreen
    {
        get
        {
            if (!Visible)
            {
                return false;
            }
            return AppWindow.Presenter is not OverlappedPresenter
            {
                State: OverlappedPresenterState.Minimized,
            };
        }
    }

    /// <summary>Show and focus from the core's typed <c>window_show</c>.</summary>
    public void Show(bool focus) => DispatcherQueue.TryEnqueue(() =>
    {
        if (!Visible)
        {
            AppWindow.Show();
        }
        if (AppWindow.Presenter is OverlappedPresenter
            {
                State: OverlappedPresenterState.Minimized,
            } presenter)
        {
            presenter.Restore();
        }

        if (focus)
        {
            Activate();
        }
        else
        {
            // #30 asks for a takeover raise that does not steal focus.
            ShowWithoutActivation();
        }
        ReportVisibility();
    });

    /// <summary>Bring the page named by <c>window_navigate</c> to the front.</summary>
    public void Navigate(string page) => DispatcherQueue.TryEnqueue(() =>
        NavigateTo(WindowPageArgument.FromName(page)));

    /// <summary>Select a page, including when a launcher named one at startup.</summary>
    public void NavigateTo(WindowPage page)
    {
        var tag = WindowPageArgument.Tag(page);
        var item = NavView.MenuItems
            .OfType<NavigationViewItem>()
            .FirstOrDefault(entry => (entry.Tag as string) == tag);
        if (item is not null && !ReferenceEquals(NavView.SelectedItem, item))
        {
            NavView.SelectedItem = item;
        }
    }

    /// <summary>Tell the core about a visibility change; best effort.</summary>
    public void ReportVisibility() => _ = App.ReportVisibilityAsync(IsShownOnScreen);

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
                await App.Startup!.DisconnectAsync();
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
        var status = App.Status;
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
        if (App.Startup is { } startup)
        {
            await startup.QuitAsync();
        }
        Close();
    }

    private void ShowWithoutActivation()
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
        // A raise without activation is the takeover seam; `Activate` above is
        // the normal focus path.
        ShowWindow(hwnd, SwShowNoActivate);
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

    [DllImport("user32.dll")]
    private static extern bool ShowWindow(IntPtr hwnd, int command);
}
