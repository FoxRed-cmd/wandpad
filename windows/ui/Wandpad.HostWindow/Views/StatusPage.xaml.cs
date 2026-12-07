using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// Static Status-shaped page. The values are placeholders until the Host
/// channel lands in #27; the copy action is real so the accent-coloured control
/// is exercised by the delivery spike.
/// </summary>
public sealed partial class StatusPage : Page
{
    private const string PlaceholderFingerprint =
        "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:" +
        "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF";

    public StatusPage()
    {
        InitializeComponent();
        FingerprintText.Text = PlaceholderFingerprint;
    }

    private void CopyFingerprint_Click(object sender, RoutedEventArgs e)
    {
        var package = new DataPackage();
        package.SetText(PlaceholderFingerprint);
        Clipboard.SetContent(package);
        CopyStatusText.Visibility = Visibility.Visible;
    }
}
