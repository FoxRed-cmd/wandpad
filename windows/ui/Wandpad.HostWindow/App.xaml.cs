using Microsoft.UI.Xaml;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Consent;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.Lifecycle;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow;

/// <summary>
/// Application entry point. The window is a separate process from the Host core
/// (ADR-0006): it owns the startup state machine, projects core state into view
/// models and exits without stopping the core.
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

    /// <summary>The takeover consent projection, shared with the shell's dialog lane.</summary>
    public TakeoverViewModel Takeovers { get; } = new();

    /// <summary>The Clients page projection: saved Pairings and revoke confirmation.</summary>
    public ClientsViewModel Clients { get; } = new();

    /// <summary>The shell's one dialog lane, shared by pairing, takeover, revoke and About.</summary>
    public DialogCoordinator Dialogs { get; } = new();

    /// <summary>The startup state machine that connects or starts the core.</summary>
    public HostStartup? Startup { get; private set; }

    /// <summary>The bridge of the live connection, for pages that send commands.</summary>
    public HostBridge? Bridge => Startup?.Bridge;

    public Window? MainWindow { get; private set; }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var window = new MainWindow();
        MainWindow = window;

        // A launcher started this window for a reason: `--page pair` from
        // `wandpad pair`, `--page status` from the tray or a normal launch.
        window.NavigateTo(WindowPageArgument.Parse(Environment.GetCommandLineArgs()));

        var sink = new DispatcherSink(
            Status,
            Settings,
            Pairings,
            Takeovers,
            Clients,
            Dialogs,
            window.DispatcherQueue);
        Startup = new HostStartup(
            sink,
            stateSink =>
            {
                var bridge = new HostBridge(
                    new NamedPipeTransport(HostPipeName.ForCurrentUser()),
                    stateSink,
                    window,
                    sink);
                // Every reconnect gets a fresh bridge; commands must follow it
                // rather than keep a dead one.
                Pairings.Commands = bridge;
                Takeovers.Commands = bridge;
                Clients.Commands = bridge;
                return bridge;
            },
            CoreLauncher.ForWindow(),
            new SystemStartupClock());

        _lifetime = new CancellationTokenSource();
        _ = RunStartupAsync(Startup, _lifetime.Token);
        window.Closed += (_, _) => _lifetime.Cancel();

        var arguments = Environment.GetCommandLineArgs();
        if (WindowFocusArgument.ShouldFocus(arguments))
        {
            window.Activate();
        }
        else
        {
            // A takeover raise: show the window without taking focus.
            window.RaiseWithoutFocus();
        }
        window.ReportVisibility();
    }

    /// <summary>Start the core again after it stopped, from the Status page.</summary>
    public async Task StartHostAsync()
    {
        if (Startup is null || _lifetime is null)
        {
            return;
        }
        await RunStartupAsync(Startup, _lifetime.Token);
    }

    /// <summary>Tell the core whether this window is actually on screen.</summary>
    public Task ReportVisibilityAsync(bool visible) =>
        Startup?.ReportVisibilityAsync(visible, _lifetime?.Token ?? CancellationToken.None)
            ?? Task.CompletedTask;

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

    private static async Task RunStartupAsync(HostStartup startup, CancellationToken token)
    {
        try
        {
            await startup.StartAsync(token);
        }
        catch (Exception)
        {
            // A channel or process failure is a displayable state, never an app
            // crash. The state machine publishes StartFailed first.
        }
    }
}
