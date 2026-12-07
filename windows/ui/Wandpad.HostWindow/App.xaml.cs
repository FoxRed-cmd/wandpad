using Microsoft.UI.Xaml;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Consent;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow;

/// <summary>
/// Application entry point. The window is a separate process from the Host core
/// (ADR-0006): it owns one bridge, projects core state into view models and
/// exits without stopping the core.
/// </summary>
public partial class App : Application
{
    private CancellationTokenSource? _lifetime;

    public App()
    {
        InitializeComponent();
        UnhandledException += OnUnhandledException;
        AppDomain.CurrentDomain.UnhandledException += (_, args) =>
            WriteCrashLog(args.ExceptionObject as Exception);
    }

    /// <summary>The live Status projection every page shares.</summary>
    public StatusViewModel Status { get; } = new();

    /// <summary>The settings projection, ready for the Settings page's next step.</summary>
    public SettingsViewModel Settings { get; } = new();

    /// <summary>The Pair page projection: offer, countdown, pending request and decisions.</summary>
    public PairingViewModel Pairings { get; } = new();

    /// <summary>The shell's one dialog lane, shared with Takeover in the next ticket.</summary>
    public DialogCoordinator Dialogs { get; } = new();

    /// <summary>The one channel connection for this window process.</summary>
    public HostBridge? Bridge { get; private set; }

    public Window? MainWindow { get; private set; }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var window = new MainWindow();
        MainWindow = window;

        Bridge = new HostBridge(
            new NamedPipeTransport(HostPipeName.ForCurrentUser()),
            new DispatcherSink(Status, Pairings, Dialogs, window.DispatcherQueue));
        Pairings.Commands = Bridge;

        _lifetime = new CancellationTokenSource();
        _ = RunBridgeAsync(Bridge, _lifetime.Token);
        window.Closed += (_, _) => _lifetime.Cancel();

        window.Activate();
    }

    private static void OnUnhandledException(
        object sender,
        Microsoft.UI.Xaml.UnhandledExceptionEventArgs args) =>
        WriteCrashLog(args.Exception);

    /// <summary>
    /// Writes the exception when WANDPAD_HOSTWINDOW_CRASHLOG names a file. This
    /// is a support aid for an unpackaged app, where an unhandled XAML error
    /// otherwise only becomes a silent 0xC000027B exit.
    /// </summary>
    private static void WriteCrashLog(Exception? exception)
    {
        var path = Environment.GetEnvironmentVariable("WANDPAD_HOSTWINDOW_CRASHLOG");
        if (string.IsNullOrEmpty(path) || exception is null)
        {
            return;
        }
        try
        {
            File.WriteAllText(path, exception.ToString());
        }
        catch (Exception writeError) when (writeError is IOException or UnauthorizedAccessException)
        {
            // Never let the diagnostic path throw.
        }
    }

    private static async Task RunBridgeAsync(HostBridge bridge, CancellationToken token)
    {
        try
        {
            await bridge.RunAsync(token);
        }
        catch (Exception)
        {
            // A channel failure is a displayable state, never an app crash.
        }
    }
}
