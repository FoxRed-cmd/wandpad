using System.ComponentModel;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.ViewModels;
using Windows.ApplicationModel.DataTransfer;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// The live Status page. It reads the shared <see cref="StatusViewModel"/> and
/// re-renders on every change; it never invents a value.
/// </summary>
public sealed partial class StatusPage : Page
{
    private static readonly TimeSpan CopiedMessageDuration = TimeSpan.FromSeconds(2);

    private readonly StatusViewModel _status = ((App)Application.Current).Status;
    private DispatcherQueueTimer? _copiedTimer;

    public StatusPage()
    {
        InitializeComponent();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _status.PropertyChanged += OnStatusChanged;
        Render();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        _status.PropertyChanged -= OnStatusChanged;
        _copiedTimer?.Stop();
    }

    private void OnStatusChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (DispatcherQueue.HasThreadAccess)
        {
            Render();
        }
        else
        {
            DispatcherQueue.TryEnqueue(Render);
        }
    }

    private void Render()
    {
        RenderConnection();
        // Only live state is worth showing; a stopped or starting Host must
        // not leave yesterday's port and Session on screen.
        StatusDetails.Visibility = _status.IsConnected && _status.HasSnapshot
            ? Visibility.Visible
            : Visibility.Collapsed;
        RenderListener();
        RenderFingerprint();
        RenderSession();
        RenderFullText();
        RenderConfigWarning();
    }

    private void RenderConnection()
    {
        if (!_status.IsConnectionProblem)
        {
            ConnectionBar.IsOpen = false;
            return;
        }

        ConnectionBar.Title = ResourceText.Get(
            ResourceKeys.ConnectionTitle(_status.ConnectionCode));
        ConnectionBar.Message = ConnectionBarMessage();
        ConnectionBar.IsOpen = true;

        CloseWindowButton.Content = ResourceText.Get("ConnectionClose");
        CloseWindowButton.Visibility = _status.OffersClose
            ? Visibility.Visible
            : Visibility.Collapsed;

        StartHostButton.Content = ResourceText.Get("ConnectionStartHost");
        StartHostButton.Visibility =
            _status.IsHostStopped || _status.IsStartFailed
                ? Visibility.Visible
                : Visibility.Collapsed;
    }

    private string ConnectionBarMessage()
    {
        var corePath = _status.CorePath ?? string.Empty;
        if (_status.IsStartingCore)
        {
            return ResourceText.Format("ConnectionHostStartingMessage", corePath);
        }
        if (_status.IsStartFailed)
        {
            return ResourceText.Format(
                "ConnectionStartFailedMessage",
                corePath,
                _status.ConnectionMessage ?? string.Empty);
        }
        return ResourceKeys.ConnectionMessage(_status.ConnectionCode)
            is { } messageKey
            ? ResourceText.Get(messageKey)
            : _status.ConnectionMessage ?? ResourceText.Get("ConnectionProtocolTitle");
    }

    private void RenderListener()
    {
        ListenerText.Text = _status.IsListening
            ? ResourceText.Format("StatusListenerListening", _status.Port)
            : ResourceText.Get("StatusListenerStopped");
        ListenerDot.Fill = ThemeBrush(
            _status.IsListening ? "SystemFillColorSuccessBrush" : "SystemFillColorCriticalBrush");
        RestartRequiredText.Visibility = _status.RestartRequired
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    private void RenderFingerprint()
    {
        FingerprintBox.Text = _status.HasFingerprint
            ? _status.Fingerprint
            : ResourceText.Get("StatusFingerprintUnavailable");
        CopyFingerprintButton.IsEnabled = _status.HasFingerprint;
    }

    private void RenderSession()
    {
        SessionSummaryText.Text = _status.SessionSummary;
        ActiveClientText.Text = _status.HasActiveClient
            ? ResourceText.Format("StatusActiveClient", _status.ActiveClient)
            : string.Empty;
        ActiveClientText.Visibility = _status.HasActiveClient
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    private void RenderFullText()
    {
        FullTextValueText.Text = ResourceKeys.TextState(_status.TextStateCode) is { } stateKey
            ? ResourceText.Get(stateKey)
            : _status.TextLabel;

        var notice = _status.TextNotice;
        FullTextBar.Message = notice is null
            ? FullTextValueText.Text
            : NoticeFormatter.Format(notice, ResourceText.Lookup);
        FullTextBar.Severity = _status.TextFull
            ? InfoBarSeverity.Informational
            : InfoBarSeverity.Warning;

        // The action exists only when the core says it can restore. The grant
        // case (no stored token) has no command here yet, so no dead button.
        FullTextActionButton.Content = ResourceText.Get("FullTextActionRestore");
        FullTextActionButton.IsEnabled = _status.ShowTextAction;
        FullTextActionButton.Visibility = _status.ShowTextAction
            ? Visibility.Visible
            : Visibility.Collapsed;

        // When the Host is gone, the stale limitation is hidden so the only
        // message is the connection state.
        FullTextBar.IsOpen = _status.IsConnected && _status.HasSnapshot && _status.ShowFullTextNotice;
    }

    private void RenderConfigWarning()
    {
        if (_status.ConfigWarning is not { } warning)
        {
            ConfigWarningBar.IsOpen = false;
            return;
        }

        ConfigWarningBar.Message = NoticeFormatter.Format(warning, ResourceText.Lookup);
        ConfigWarningBar.IsOpen = _status.IsConnected && _status.HasSnapshot;
    }

    private async void FullTextAction_Click(object sender, RoutedEventArgs e)
    {
        if (!_status.ShowTextAction || ((App)Application.Current).Bridge is not { } bridge)
        {
            return;
        }
        await bridge.TextOpenAsync();
    }

    private void CopyFingerprint_Click(object sender, RoutedEventArgs e)
    {
        if (_status.Fingerprint is not { Length: > 0 } fingerprint)
        {
            return;
        }

        var package = new DataPackage();
        package.SetText(fingerprint);
        Clipboard.SetContent(package);

        CopyStatusText.Visibility = Visibility.Visible;
        _copiedTimer ??= DispatcherQueue.CreateTimer();
        _copiedTimer.Interval = CopiedMessageDuration;
        _copiedTimer.IsRepeating = false;
        _copiedTimer.Tick -= HideCopiedMessage;
        _copiedTimer.Tick += HideCopiedMessage;
        _copiedTimer.Stop();
        _copiedTimer.Start();
    }

    private void HideCopiedMessage(DispatcherQueueTimer sender, object args) =>
        CopyStatusText.Visibility = Visibility.Collapsed;

    private async void StartHost_Click(object sender, RoutedEventArgs e) =>
        await ((App)Application.Current).StartHostAsync();

    private void CloseWindow_Click(object sender, RoutedEventArgs e) =>
        ((App)Application.Current).MainWindow?.Close();

    private static Brush ThemeBrush(string key) =>
        Application.Current.Resources.TryGetValue(key, out var value) && value is Brush brush
            ? brush
            : new SolidColorBrush(Colors.Gray);
}
