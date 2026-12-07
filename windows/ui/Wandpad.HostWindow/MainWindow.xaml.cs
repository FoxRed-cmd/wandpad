using System.ComponentModel;
using System.Reflection;
using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.Consent;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.Placement;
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
    private const uint MonitorInfoPrimary = 1;

    private readonly PairingViewModel _pairings = ((App)Application.Current).Pairings;
    private readonly TakeoverViewModel _takeovers = ((App)Application.Current).Takeovers;
    private readonly DialogCoordinator _dialogs = ((App)Application.Current).Dialogs;
    private readonly WindowPlacementStore _placement = WindowPlacementStore.ForCurrentUser();
    private bool _dialogPumpRunning;
    private bool _placementLoaded;
    private WindowRectangle _lastBounds;
    private DispatcherQueueTimer? _placementTimer;
    private ContentDialog? _openDialog;
    private DialogRequest? _openRequest;

    public MainWindow()
    {
        InitializeComponent();

        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);

        ApplyBackdrop();
        var dpi = RestorePlacement();

        Title = ResourceText.Get("AppTitle");
        AppTitleBar.Title = ResourceText.Get("AppTitle");

        NavView.SelectedItem = StatusItem;
        ContentFrame.Navigate(typeof(Views.StatusPage));

        _pairings.PropertyChanged += OnPairingsChanged;
        _takeovers.PropertyChanged += OnTakeoversChanged;
        _dialogs.Queue.Changed += OnDialogQueueChanged;
        RootGrid.Loaded += (_, _) => _ = PumpDialogsAsync();
        StartupProbe.WriteIfRequested(this, RootGrid, dpi);

        VisibilityChanged += (_, _) => ReportVisibility();
        Activated += (_, _) => ReportVisibility();
        AppWindow.Changed += OnAppWindowChanged;
        App.Status.PropertyChanged += (_, args) =>
        {
            // A Host that stopped under another page must still say so. Only a
            // dead Host redirects; the transient Connecting/StartingCore
            // states would also throw away the page a launcher asked for with
            // `--page` before the connection settles.
            if (args.PropertyName == nameof(StatusViewModel.IsHostUnavailable)
                && App.Status.IsHostUnavailable)
            {
                NavigateTo(WindowPage.Status);
            }
            if (args.PropertyName == nameof(StatusViewModel.IsConnected))
            {
                ReportVisibility();
            }
        };
        Closed += OnClosed;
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
            if (!AppWindow.IsVisible)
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
        if (focus)
        {
            if (!AppWindow.IsVisible)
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
            Activate();
        }
        else
        {
            // #30 asks for a takeover raise that does not steal focus.
            ShowWithoutActivation();
        }
        ReportVisibility();
    });

    /// <summary>
    /// Appear without activation. Used by a takeover raise when the window was
    /// started for this request, so the person's current app keeps focus.
    /// </summary>
    public void RaiseWithoutFocus()
    {
        ShowWithoutActivation();
        ReportVisibility();
    }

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

    /// <summary>
    /// Restore the saved size and position, or centre the default window on the
    /// primary display. The saved rectangle is physical pixels; the pure policy
    /// rescales it when the target display's DPI differs, clamps it fully into a
    /// work area that still exists, and falls back to the default for corrupt
    /// data (#23, user story 10).
    /// </summary>
    private uint RestorePlacement()
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
        var fallbackDpi = GetDpiForWindow(hwnd);
        var displays = ReadDisplays(fallbackDpi);
        var primary = displays.FirstOrDefault(display => display.IsPrimary);
        if (primary.WorkArea.Width <= 0)
        {
            primary = displays.FirstOrDefault();
        }

        var defaultBounds = DefaultBounds(primary, fallbackDpi);
        var restored = WindowPlacementPolicy.Restore(
            _placement.Load(),
            displays,
            defaultBounds);
        AppWindow.MoveAndResize(new RectInt32(
            restored.Bounds.X,
            restored.Bounds.Y,
            restored.Bounds.Width,
            restored.Bounds.Height));
        _lastBounds = restored.Bounds;

        if (restored.Maximized && AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.Maximize();
        }

        _placementLoaded = true;
        return GetDpiForWindow(hwnd);
    }

    private WindowRectangle DefaultBounds(DisplayAreaInfo? primary, uint fallbackDpi)
    {
        var dpi = primary is { Dpi: >= 48 and <= 768 } ? primary.Value.Dpi : fallbackDpi;
        if (dpi is < 48 or > 768)
        {
            dpi = 96;
        }
        var width = (int)Math.Round(InitialWidth * dpi / 96.0);
        var height = (int)Math.Round(InitialHeight * dpi / 96.0);
        var area = primary?.WorkArea ?? new WindowRectangle(0, 0, width, height);
        return new WindowRectangle(
            area.X + ((area.Width - width) / 2),
            area.Y + ((area.Height - height) / 2),
            width,
            height);
    }

    /// <summary>
    /// Every monitor's work area and effective DPI, in physical pixels. Win32
    /// enumeration is used rather than <c>DisplayArea.FindAll</c>: the WinRT
    /// projection throws on this unpackaged build, and the work area is what
    /// the clamp needs anyway.
    /// </summary>
    private static List<DisplayAreaInfo> ReadDisplays(uint fallbackDpi)
    {
        var displays = new List<DisplayAreaInfo>();
        MonitorEnumProc callback = (monitor, _, _, _) =>
        {
            var info = new MonitorInfo
            {
                Size = Marshal.SizeOf<MonitorInfo>(),
            };
            if (GetMonitorInfo(monitor, ref info))
            {
                var work = info.WorkArea;
                displays.Add(new DisplayAreaInfo(
                    new WindowRectangle(
                        work.Left,
                        work.Top,
                        work.Right - work.Left,
                        work.Bottom - work.Top),
                    DpiForMonitor(monitor, fallbackDpi),
                    (info.Flags & MonitorInfoPrimary) != 0));
            }
            return true;
        };
        EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, callback, IntPtr.Zero);
        return displays;
    }

    private static uint DpiForMonitor(IntPtr monitor, uint fallbackDpi)
    {
        if (GetDpiForMonitor(monitor, MonitorDpiType.Effective, out var dpiX, out _) == 0
            && dpiX is >= 48 and <= 768)
        {
            return dpiX;
        }
        return fallbackDpi;
    }

    private void OnAppWindowChanged(AppWindow sender, AppWindowChangedEventArgs args)
    {
        if (args.DidVisibilityChange || args.DidPresenterChange)
        {
            ReportVisibility();
        }
        if (args.DidSizeChange || args.DidPositionChange || args.DidPresenterChange)
        {
            SchedulePlacementSave();
        }
    }

    private void SchedulePlacementSave()
    {
        if (!_placementLoaded)
        {
            return;
        }
        _placementTimer ??= CreatePlacementTimer();
        // A drag produces many Changed events; one write after it settles is
        // enough, and the close path writes the final value.
        _placementTimer.Stop();
        _placementTimer.Start();
    }

    private DispatcherQueueTimer CreatePlacementTimer()
    {
        var timer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(500);
        timer.IsRepeating = false;
        timer.Tick += (_, _) => SavePlacement();
        return timer;
    }

    private void SavePlacement()
    {
        if (!_placementLoaded)
        {
            return;
        }

        try
        {
            var presenter = AppWindow.Presenter as OverlappedPresenter;
            if (presenter is { State: OverlappedPresenterState.Minimized })
            {
                // The minimized frame would restore as a tiny window.
                return;
            }

            if (presenter is not { State: OverlappedPresenterState.Maximized })
            {
                var position = AppWindow.Position;
                var size = AppWindow.Size;
                if (size.Width >= WindowPlacementPolicy.MinimumDimension
                    && size.Height >= WindowPlacementPolicy.MinimumDimension)
                {
                    _lastBounds = new WindowRectangle(
                        position.X,
                        position.Y,
                        size.Width,
                        size.Height);
                }
            }

            var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
            var placement = new WindowPlacement(
                _lastBounds,
                GetDpiForWindow(hwnd),
                presenter is { State: OverlappedPresenterState.Maximized });
            _placement.Save(placement);
        }
        catch (Exception error) when (error is IOException
            or UnauthorizedAccessException
            or InvalidOperationException
            or ObjectDisposedException
            or ArgumentException
            or COMException)
        {
            // Remembering a preference is best effort and must never turn a
            // close into a crash.
        }
    }

    private void OnClosed(object sender, WindowEventArgs args)
    {
        _placementTimer?.Stop();
        SavePlacement();
        _ = App.ReportVisibilityAsync(false);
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
                ShowAbout();
                break;
            case "quit":
                await QuitAsync();
                break;
        }
    }

    /// <summary>
    /// About shares the shell's one dialog lane, so it waits for an open
    /// consent dialog instead of stacking on top of it.
    /// </summary>
    private void ShowAbout() => _dialogs.RequestAbout();

    private void OnDialogQueueChanged(object? sender, EventArgs e)
    {
        // A request that vanished while its dialog was open (the phone gave up
        // or the offer expired) must close rather than linger as stale state.
        if (_openDialog is { } dialog
            && _openRequest is { } request
            && !_dialogs.Queue.Contains(request.Key)
            && _dialogs.Queue.Current is null)
        {
            dialog.Hide();
        }
        _ = PumpDialogsAsync();
    }

    /// <summary>
    /// The only place a dialog is shown. It drains the queue one dialog at a
    /// time, so a pairing request raised from any page cannot stack.
    /// </summary>
    private async Task PumpDialogsAsync()
    {
        if (_dialogPumpRunning || RootGrid.XamlRoot is null)
        {
            return;
        }

        _dialogPumpRunning = true;
        try
        {
            while (true)
            {
                var request = _dialogs.Queue.Dequeue();
                if (request is null)
                {
                    break;
                }

                var dialog = CreateDialog(request);
                if (dialog is null)
                {
                    _dialogs.Queue.Complete(request.Key);
                    continue;
                }

                _openRequest = request;
                _openDialog = dialog;
                ContentDialogResult result;
                try
                {
                    result = await dialog.ShowAsync();
                }
                finally
                {
                    _openDialog = null;
                }

                // A removed request was answered by the core already; a Deny
                // must not be sent for a request that no longer exists.
                var stillCurrent = ReferenceEquals(_dialogs.Queue.Current, request);
                _dialogs.Queue.Complete(request.Key);
                _openRequest = null;
                if (stillCurrent)
                {
                    await HandleDialogResultAsync(request, result);
                }
            }
        }
        finally
        {
            _dialogPumpRunning = false;
        }
    }

    private ContentDialog? CreateDialog(DialogRequest request) => request.Kind switch
    {
        DialogKind.PairingConsent => CreatePairingDialog(request.Pairing!),
        DialogKind.TakeoverConsent => CreateTakeoverDialog(request.Takeover!),
        DialogKind.RevokeConfirm => CreateRevokeDialog(request.Revoke!),
        DialogKind.About => CreateAboutDialog(),
        _ => null,
    };

    private ContentDialog CreatePairingDialog(PendingPairingView pending)
    {
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("PairingConsentBody", pending.ClientName),
            TextWrapping = TextWrapping.Wrap,
        });
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("PairingConsentRemote", pending.Remote),
            Foreground = SecondaryTextBrush(),
        });
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Get("PairingConsentHint"),
            TextWrapping = TextWrapping.Wrap,
            Foreground = SecondaryTextBrush(),
        });

        return new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = ResourceText.Get("PairingConsentTitle"),
            Content = content,
            PrimaryButtonText = ResourceText.Get("PairingAllow"),
            CloseButtonText = ResourceText.Get("PairingDeny"),
            DefaultButton = ContentDialogButton.Primary,
        };
    }

    /// <summary>
    /// The takeover dialog sits above whatever page is open. It names the
    /// requester and the client whose Session would be replaced; Allow evicts
    /// that Session with a reason, Deny leaves it untouched.
    /// </summary>
    private ContentDialog CreateTakeoverDialog(TakeoverPendingView pending)
    {
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format(
                "TakeoverConsentBody",
                pending.Requester,
                pending.ActiveClient),
            TextWrapping = TextWrapping.Wrap,
        });
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("TakeoverConsentRemote", pending.Remote),
            Foreground = SecondaryTextBrush(),
        });
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Get("TakeoverConsentHint"),
            TextWrapping = TextWrapping.Wrap,
            Foreground = SecondaryTextBrush(),
        });

        return new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = ResourceText.Get("TakeoverConsentTitle"),
            Content = content,
            PrimaryButtonText = ResourceText.Get("TakeoverAllow"),
            CloseButtonText = ResourceText.Get("TakeoverDeny"),
            DefaultButton = ContentDialogButton.Primary,
        };
    }

    private async Task HandleDialogResultAsync(DialogRequest request, ContentDialogResult result)
    {
        switch (request.Kind)
        {
            case DialogKind.PairingConsent:
                if (result == ContentDialogResult.Primary)
                {
                    await _pairings.AllowAsync();
                }
                else
                {
                    // Deny tells the phone why in wording the core owns.
                    await _pairings.DenyAsync();
                }
                break;

            case DialogKind.TakeoverConsent when request.Takeover is { } takeover:
                if (result == ContentDialogResult.Primary)
                {
                    await _takeovers.AllowAsync(takeover.Id);
                }
                else
                {
                    await _takeovers.DenyAsync(takeover.Id);
                }
                break;

            case DialogKind.RevokeConfirm when request.Revoke is { } pairing:
                if (result == ContentDialogResult.Primary)
                {
                    // The view model keeps the two-step command; the lane only
                    // owns the confirmation. If the Pairing is already gone, no
                    // command is sent.
                    if (App.Clients.RequestRevoke(pairing.Id))
                    {
                        await App.Clients.ConfirmRevokeAsync();
                    }
                }
                else
                {
                    App.Clients.CancelRevoke();
                }
                break;
        }
    }

    /// <summary>
    /// Revoke's confirmation shares the shell's one dialog lane with pairing
    /// and takeover consent, so a consent arriving while it is open waits
    /// instead of opening a second ContentDialog in the same XamlRoot.
    /// </summary>
    private ContentDialog CreateRevokeDialog(PairingView pairing)
    {
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("ClientsRevokeBody", pairing.Name),
            TextWrapping = TextWrapping.Wrap,
        });
        if (pairing.Connected)
        {
            content.Children.Add(new TextBlock
            {
                Text = ResourceText.Get("ClientsRevokeConnected"),
                TextWrapping = TextWrapping.Wrap,
                Foreground = SecondaryTextBrush(),
            });
        }

        return new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = ResourceText.Format("ClientsRevokeTitle", pairing.Name),
            Content = content,
            PrimaryButtonText = ResourceText.Get("ClientsRevokeConfirm"),
            CloseButtonText = ResourceText.Get("ClientsRevokeCancel"),
            DefaultButton = ContentDialogButton.Close,
        };
    }

    private ContentDialog CreateAboutDialog()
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

        return new ContentDialog
        {
            XamlRoot = RootGrid.XamlRoot,
            Title = ResourceText.Get("AboutTitle"),
            Content = content,
            CloseButtonText = ResourceText.Get("AboutClose"),
            DefaultButton = ContentDialogButton.Close,
        };
    }

    /// <summary>
    /// A pairing command refused by the core is shown from every page: the
    /// Allow that failed may have been clicked while the Pair page was not
    /// open. Known codes become resources; unknown ones keep the core's text.
    /// </summary>
    private void OnPairingsChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (!DispatcherQueue.HasThreadAccess)
        {
            DispatcherQueue.TryEnqueue(() => OnPairingsChanged(sender, e));
            return;
        }

        if (e.PropertyName is not (nameof(PairingViewModel.Failure)
            or nameof(PairingViewModel.HasFailure)))
        {
            return;
        }

        if (_pairings.Failure is not { } failure)
        {
            ShellNoticeBar.IsOpen = false;
            return;
        }

        ShellNoticeBar.Title = ResourceText.Get("PairingProblemTitle");
        ShellNoticeBar.Message = ResourceText.Notice(
            failure,
            ResourceKeys.PairingError(failure.Code));
        ShellNoticeBar.IsOpen = true;
    }

    /// <summary>
    /// A refused takeover Allow/Deny is shown from every page: the decision
    /// may have been made while the Clients or Settings page was open.
    /// </summary>
    private void OnTakeoversChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (!DispatcherQueue.HasThreadAccess)
        {
            DispatcherQueue.TryEnqueue(() => OnTakeoversChanged(sender, e));
            return;
        }

        if (e.PropertyName is not (nameof(TakeoverViewModel.Failure)
            or nameof(TakeoverViewModel.HasFailure)))
        {
            return;
        }

        if (_takeovers.Failure is not { } failure)
        {
            ShellNoticeBar.IsOpen = false;
            return;
        }

        ShellNoticeBar.Title = ResourceText.Get("TakeoverProblemTitle");
        ShellNoticeBar.Message = ResourceText.Notice(
            failure,
            ResourceKeys.TakeoverError(failure.Code));
        ShellNoticeBar.IsOpen = true;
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

    [DllImport("user32.dll")]
    private static extern bool EnumDisplayMonitors(
        IntPtr hdc,
        IntPtr clip,
        MonitorEnumProc callback,
        IntPtr data);

    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    private static extern bool GetMonitorInfo(IntPtr monitor, ref MonitorInfo info);

    [DllImport("Shcore.dll")]
    private static extern int GetDpiForMonitor(
        IntPtr monitor,
        MonitorDpiType dpiType,
        out uint dpiX,
        out uint dpiY);

    private delegate bool MonitorEnumProc(
        IntPtr monitor,
        IntPtr deviceContext,
        IntPtr monitorRect,
        IntPtr data);

    private enum MonitorDpiType
    {
        Effective = 0,
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRectangle
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo
    {
        public int Size;
        public NativeRectangle MonitorArea;
        public NativeRectangle WorkArea;
        public uint Flags;
    }
}
