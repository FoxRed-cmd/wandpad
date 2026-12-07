using System.ComponentModel;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.Qr;
using Wandpad.HostWindow.Core.ViewModels;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// The live Pair page. The QR is one vector path built from the core's URI, so
/// it stays sharp at every window size and display scale; the code and
/// countdown tick locally between deltas and stop when the offer expires. The
/// page never starts, cancels, allows or denies anything by itself.
/// </summary>
public sealed partial class PairPage : Page
{
    private static readonly TimeSpan TickInterval = TimeSpan.FromMilliseconds(250);
    private static readonly TimeSpan CopiedMessageDuration = TimeSpan.FromSeconds(2);

    private readonly PairingViewModel _pairings = ((App)Application.Current).Pairings;
    private DispatcherQueueTimer? _countdownTimer;
    private DispatcherQueueTimer? _copiedTimer;
    private string? _qrUri;
    private bool _renderQueued;

    public PairPage()
    {
        InitializeComponent();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _pairings.PropertyChanged += OnPairingsChanged;
        _countdownTimer ??= DispatcherQueue.CreateTimer();
        _countdownTimer.Interval = TickInterval;
        _countdownTimer.IsRepeating = true;
        _countdownTimer.Tick -= OnCountdownTick;
        _countdownTimer.Tick += OnCountdownTick;
        _countdownTimer.Start();
        Render();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        _pairings.PropertyChanged -= OnPairingsChanged;
        _countdownTimer?.Stop();
        _copiedTimer?.Stop();
    }

    private void OnCountdownTick(DispatcherQueueTimer sender, object args)
    {
        _pairings.Tick(DateTimeOffset.UtcNow);
        QueueRender();
    }

    private void OnPairingsChanged(object? sender, PropertyChangedEventArgs e) => QueueRender();

    /// <summary>
    /// Coalesce the property-change storm one state update produces into one
    /// layout pass; a page that re-laid out per property was both wasteful and
    /// fragile.
    /// </summary>
    private void QueueRender()
    {
        if (_renderQueued)
        {
            return;
        }
        _renderQueued = true;
        DispatcherQueue.TryEnqueue(() =>
        {
            _renderQueued = false;
            Render();
        });
    }

    private void Render()
    {
        RenderError();
        RenderNotice();
        RenderOffer();
    }

    private void RenderError()
    {
        if (_pairings.Failure is not { } failure)
        {
            PairErrorBar.IsOpen = false;
            return;
        }

        PairErrorBar.Title = ResourceText.Get("PairingProblemTitle");
        PairErrorBar.Message = ResourceText.Notice(
            failure,
            ResourceKeys.PairingError(failure.Code));
        PairErrorBar.IsOpen = true;
    }

    private void RenderNotice()
    {
        // The decision is shown once the request is gone, not beside a live
        // offer or an open consent dialog.
        if (_pairings.DecisionNotice is not { } notice
            || _pairings.HasLiveOffer
            || _pairings.HasPending)
        {
            PairNoticeBar.IsOpen = false;
            return;
        }

        PairNoticeBar.Severity = notice.Code == "approved"
            ? InfoBarSeverity.Success
            : InfoBarSeverity.Warning;
        PairNoticeBar.Message = ResourceText.Notice(
            notice,
            ResourceKeys.PairingReason(notice.Code));
        PairNoticeBar.IsOpen = true;
    }

    private void RenderOffer()
    {
        var live = _pairings.HasLiveOffer;
        OfferCard.Visibility = live ? Visibility.Visible : Visibility.Collapsed;
        EmptyCard.Visibility = live ? Visibility.Collapsed : Visibility.Visible;

        ManualAddressEmptyBox.Text = _pairings.ManualAddress;
        CopyEmptyAddressButton.IsEnabled = _pairings.HasManualAddress;
        if (!live)
        {
            return;
        }

        ManualAddressBox.Text = _pairings.ManualAddress;
        CopyAddressButton.IsEnabled = _pairings.HasManualAddress;
        CodeText.Text = _pairings.CodeDisplay;
        CountdownText.Text = _pairings.IsExpired
            ? ResourceText.Get("PairExpired")
            : ResourceText.Format("PairExpiresIn", _pairings.SecondsRemaining);
        ShowQr(_pairings.Uri);
    }

    /// <summary>
    /// Rebuild the QR only when the URI changes. One filled path has no seams
    /// between modules; the Viewbox scales it as vectors at any size.
    /// </summary>
    private void ShowQr(string uri)
    {
        if (uri.Length == 0 || uri == _qrUri)
        {
            return;
        }

        var drawing = QrCodeDrawing.Build(uri);
        var geometry = new PathGeometry { FillRule = FillRule.EvenOdd };
        foreach (var shape in drawing.Shapes)
        {
            if (shape.Vertices.Count < 3)
            {
                continue;
            }

            var figure = new PathFigure
            {
                IsClosed = true,
                IsFilled = true,
                StartPoint = new Point(shape.Vertices[0].X, shape.Vertices[0].Y),
            };
            var segment = new PolyLineSegment();
            for (var index = 1; index < shape.Vertices.Count; index++)
            {
                segment.Points.Add(new Point(
                    shape.Vertices[index].X,
                    shape.Vertices[index].Y));
            }
            figure.Segments.Add(segment);
            geometry.Figures.Add(figure);
        }

        QrHost.Width = drawing.Size;
        QrHost.Height = drawing.Size;
        QrPath.Data = geometry;
        _qrUri = uri;
    }

    private async void NewCode_Click(object sender, RoutedEventArgs e) =>
        await _pairings.NewCodeAsync();

    private async void Cancel_Click(object sender, RoutedEventArgs e) =>
        await _pairings.CancelAsync();

    private void CopyAddress_Click(object sender, RoutedEventArgs e)
    {
        if (_pairings.ManualAddress is not { Length: > 0 } address)
        {
            return;
        }

        var package = new DataPackage();
        package.SetText(address);
        Clipboard.SetContent(package);

        CopiedText.Visibility = Visibility.Visible;
        CopiedEmptyText.Visibility = Visibility.Visible;
        _copiedTimer ??= DispatcherQueue.CreateTimer();
        _copiedTimer.Interval = CopiedMessageDuration;
        _copiedTimer.IsRepeating = false;
        _copiedTimer.Tick -= HideCopiedMessage;
        _copiedTimer.Tick += HideCopiedMessage;
        _copiedTimer.Stop();
        _copiedTimer.Start();
    }

    private void HideCopiedMessage(DispatcherQueueTimer sender, object args)
    {
        CopiedText.Visibility = Visibility.Collapsed;
        CopiedEmptyText.Visibility = Visibility.Collapsed;
    }
}
