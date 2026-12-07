using System.ComponentModel;
using System.Reflection;
using System.Runtime.InteropServices;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.Consent;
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

    private readonly PairingViewModel _pairings = ((App)Application.Current).Pairings;
    private readonly TakeoverViewModel _takeovers = ((App)Application.Current).Takeovers;
    private readonly DialogCoordinator _dialogs = ((App)Application.Current).Dialogs;
    private bool _dialogPumpRunning;
    private ContentDialog? _openDialog;
    private DialogRequest? _openRequest;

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

        _pairings.PropertyChanged += OnPairingsChanged;
        _takeovers.PropertyChanged += OnTakeoversChanged;
        _dialogs.Queue.Changed += OnDialogQueueChanged;
        RootGrid.Loaded += (_, _) => _ = PumpDialogsAsync();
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
}
