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
/// stray click; it asks for confirmation that the phone must pair again, then
/// sends the typed command and lets the next delta update the list.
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
        });
        text.Children.Add(new TextBlock
        {
            Text = ResourceText.Format(
                "ClientsCapabilities",
                CapabilitiesText(pairing.Capabilities)),
            Foreground = SecondaryTextBrush(),
        });
        text.Children.Add(new TextBlock
        {
            Text = ResourceText.Get(
                pairing.Connected ? "ClientsConnected" : "ClientsNotConnected"),
            Foreground = pairing.Connected
                ? ThemeBrush("SystemFillColorSuccessBrush")
                : SecondaryTextBrush(),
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

    private async void Revoke_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: string id } || !_clients.RequestRevoke(id))
        {
            return;
        }

        var pending = _clients.PendingRevoke!;
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(new TextBlock
        {
            Text = ResourceText.Format("ClientsRevokeBody", pending.Name),
            TextWrapping = TextWrapping.Wrap,
        });
        if (pending.Connected)
        {
            content.Children.Add(new TextBlock
            {
                Text = ResourceText.Get("ClientsRevokeConnected"),
                TextWrapping = TextWrapping.Wrap,
                Foreground = SecondaryTextBrush(),
            });
        }

        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = ResourceText.Format("ClientsRevokeTitle", pending.Name),
            Content = content,
            PrimaryButtonText = ResourceText.Get("ClientsRevokeConfirm"),
            CloseButtonText = ResourceText.Get("ClientsRevokeCancel"),
            DefaultButton = ContentDialogButton.Close,
        };

        var result = await dialog.ShowAsync();
        if (result == ContentDialogResult.Primary)
        {
            await _clients.ConfirmRevokeAsync();
        }
        else
        {
            _clients.CancelRevoke();
        }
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
