using Microsoft.UI.Xaml.Controls;

namespace Wandpad.HostWindow.Views;

/// <summary>
/// Honest placeholder for the Settings page. The core already owns settings and
/// echoes accepted values; this page will send field-level sets in a later
/// ticket and show the core's answer, never its own copy.
/// </summary>
public sealed partial class SettingsPage : Page
{
    public SettingsPage()
    {
        InitializeComponent();
    }
}
