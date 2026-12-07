using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// The Clients page lists every saved Pairing from the core's snapshot and
/// deltas: name, capabilities and live connected state. Revoke never acts on a
/// stray click; it queues a confirmation in the shell's one dialog lane (so a
/// pairing or takeover consent cannot stack on it), and only an accepted
/// confirmation sends the typed command.
/// </summary>
public sealed partial class ClientsPage : Page
{
    private readonly ClientsViewModel _clients = ((App)Application.Current).Clients;
    private bool _renderQueued;

    public ClientsPage()
    {
        InitializeComponent();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _clients.PropertyChanged += OnClientsChanged;
        Render();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        _clients.PropertyChanged -= OnClientsChanged;
    }

    private void OnClientsChanged(object? sender, PropertyChangedEventArgs e) => QueueRender();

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
        RenderPairings();
    }

    private void RenderError()
    {
        if (_clients.Failure is not { } failure)
        {
            ClientsErrorBar.IsOpen = false;
            return;
        }

        ClientsErrorBar.Title = ResourceText.Get("ClientsProblemTitle");
        ClientsErrorBar.Message = ResourceText.Notice(
            failure,
            ResourceKeys.PairingError(failure.Code));
        ClientsErrorBar.IsOpen = true;
    }

    private void RenderPairings()
    {
        EmptyText.Visibility = _clients.HasPairings ? Visibility.Collapsed : Visibility.Visible;
        ClientsList.Visibility = _clients.HasPairings ? Visibility.Visible : Visibility.Collapsed;

        ClientsList.Items.Clear();
        foreach (var pairing in _clients.Pairings)
        {
            ClientsList.Items.Add(BuildRow(pairing));
        }
    }

    private ListViewItem BuildRow(PairingView pairing)
    {
        var text = new StackPanel { Spacing = 4 };
        text.Children.Add(new TextBlock
        {
            Text = pairing.Name,
            Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"],
            TextWrapping = TextWrapping.Wrap,
        });
        text.Children.Add(new TextBlock
        {
            Text = ResourceText.Format(
                "ClientsCapabilities",
                CapabilitiesText(pairing.Capabilities)),
            Foreground = SecondaryTextBrush(),
            TextWrapping = TextWrapping.Wrap,
        });
        text.Children.Add(new TextBlock
        {
            Text = ResourceText.Get(
                pairing.Connected ? "ClientsConnected" : "ClientsNotConnected"),
            Foreground = pairing.Connected
                ? ThemeBrush("SystemFillColorSuccessBrush")
                : SecondaryTextBrush(),
            TextWrapping = TextWrapping.Wrap,
        });

        var revoke = new Button
        {
            Content = ResourceText.Get("ClientsRevoke"),
            Tag = pairing.Id,
            VerticalAlignment = VerticalAlignment.Center,
        };
        revoke.Click += Revoke_Click;

        var row = new Grid { ColumnSpacing = 16, Padding = new Thickness(12, 8, 12, 8) };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(text, 0);
        Grid.SetColumn(revoke, 1);
        row.Children.Add(text);
        row.Children.Add(revoke);

        return new ListViewItem { Content = row, HorizontalContentAlignment = HorizontalAlignment.Stretch };
    }

    private static string CapabilitiesText(IEnumerable<string> capabilities)
    {
        var labels = capabilities
            .Select(capability =>
                ResourceKeys.Capability(capability) is { } key
                    ? ResourceText.Get(key)
                    : capability)
            .ToList();
        return labels.Count == 0
            ? ResourceText.Get("ClientsNoCapabilities")
            : string.Join(ResourceText.Get("ClientsCapabilitySeparator"), labels);
    }

    private void Revoke_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: string id })
        {
            return;
        }

        var pairing = _clients.Pairings.FirstOrDefault(entry => entry.Id == id);
        if (pairing is null)
        {
            return;
        }

        // MainWindow owns the one dialog lane; opening the ContentDialog here
        // would let a consent stack on it in the same XamlRoot.
        ((App)Application.Current).Dialogs.RequestRevoke(pairing);
    }

    private static Brush SecondaryTextBrush() =>
        Application.Current.Resources.TryGetValue("TextFillColorSecondaryBrush", out var value)
            && value is Brush brush
            ? brush
            : new SolidColorBrush(Microsoft.UI.Colors.Gray);

    private static Brush ThemeBrush(string key) =>
        Application.Current.Resources.TryGetValue(key, out var value) && value is Brush brush
            ? brush
            : new SolidColorBrush(Microsoft.UI.Colors.Gray);
}
