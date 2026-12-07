using Microsoft.UI.Xaml;

namespace Wandpad.HostWindow;

/// <summary>
/// Application entry point. The window is a separate process from the Host core
/// (ADR-0006); this spike only proves the shell, not the channel.
/// </summary>
public partial class App : Application
{
    private Window? _window;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _window = new MainWindow();
        _window.Activate();
    }
}
