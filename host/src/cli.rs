use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::autostart::AutostartHandle;
use crate::config::{self, Config};
use crate::identity::HostIdentity;
use crate::input::{BackendChoice, BackendKind, Capabilities, InputBackend, TextInjector, choose};
use crate::live::HostHandles;
use crate::net::Server;
use crate::pairing::{self, HostAdvertisement, PAIRINGS_FILE, PairingManager};
use crate::session::SessionConfig;
use crate::settings::ConfigHandle;
use crate::setup;
use crate::single_instance::{
    self, Control, InstanceLock, IpcServer, REQUEST_DISCONNECT, REQUEST_PAIR, REQUEST_SHOW,
    REQUEST_STATUS, RequestOutcome,
};
use crate::status::StatusHandle;
use crate::text::{TextController, TokenStore};
#[cfg(any(windows, target_os = "linux"))]
use crate::window::ProcessLauncher;
use crate::window::WindowManager;

/// Wireless pad, keyboard and media remote for a computer.
#[derive(Debug, Parser)]
#[command(name = "wandpad", version)]
pub struct Cli {
    /// TCP port to serve the WebSocket endpoint on.
    ///
    /// Overrides the saved Host config for this run.
    #[arg(long)]
    pub port: Option<u16>,

    /// Address the QR and manual pairing hint advertise.
    ///
    /// Overrides the saved Host config for this run; quit and restart a
    /// running Host to apply it. Without it, the Host discovers the LAN
    /// address of the default route each time an offer starts, skipping VPN,
    /// container and loopback interfaces.
    #[arg(long, value_name = "ADDRESS")]
    pub advertise: Option<String>,

    /// Start hidden even when "Start minimized" is off.
    ///
    /// Used by the autostart entries; a normal `wandpad` launch shows the
    /// window.
    #[arg(long)]
    pub minimized: bool,

    /// Input backend: auto picks the platform backend or the fake one.
    #[arg(long, value_enum, default_value_t = BackendChoice::Auto)]
    pub input: BackendChoice,

    /// Internal: this core was started by a Host window that is already
    /// connecting, so an existing Host must not open another window.
    #[arg(long, hide = true)]
    pub from_window: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print the running Host's state, or "not running".
    Status,
    /// End the active Session immediately.
    ///
    /// Prints the Host's reply ("disconnected", "no active Session") and exits
    /// zero. With no running Host it prints "not running" and exits non-zero.
    Disconnect,
    /// Show the window on the Pair page.
    ///
    /// With no running Host it prints "not running" and exits non-zero; start
    /// Wandpad first and pair from its window.
    Pair,
    /// Grant this user access to /dev/uinput for Wayland input.
    Setup {
        /// Print the privileged steps without changing the system.
        #[arg(long)]
        dry_run: bool,
        /// Remove the rule and group memberships that setup created.
        #[arg(long)]
        remove: bool,
    },
}

/// Parse the command line and run the Host.
pub fn run() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Status) => status(),
        Some(Command::Disconnect) => disconnect(),
        Some(Command::Pair) => pair(),
        Some(Command::Setup { dry_run, remove }) => setup::run(dry_run, remove),
        None => host(
            cli.port,
            cli.advertise,
            cli.input,
            cli.minimized,
            cli.from_window,
        ),
    }
}

fn status() -> ExitCode {
    match single_instance::request(&single_instance::socket_name(), REQUEST_STATUS) {
        Ok(line) => println!("{line}"),
        Err(_) => println!("not running"),
    }
    ExitCode::SUCCESS
}

/// Print exactly what the running Host answered.
///
/// A typed protocol refusal (handshake mismatch, forbidden peer, bad request)
/// is a failed command, not a successful one with a chatty reply. An unknown
/// spelling is also a failure. Only a real reply exits zero; a missing Host
/// keeps the existing `not running` wording and non-zero exit.
fn report_reply(reply: std::io::Result<RequestOutcome>) -> ExitCode {
    let (line, code) = match reply {
        Ok(RequestOutcome::Reply(line)) => (line, ExitCode::SUCCESS),
        Ok(RequestOutcome::Refused { message, .. }) => (message, ExitCode::FAILURE),
        Ok(RequestOutcome::Unknown(line)) => (line, ExitCode::FAILURE),
        Err(_) => ("not running".to_owned(), ExitCode::FAILURE),
    };
    println!("{line}");
    code
}

fn disconnect() -> ExitCode {
    report_reply(single_instance::request_outcome(
        &single_instance::socket_name(),
        REQUEST_DISCONNECT,
    ))
}

fn pair() -> ExitCode {
    report_reply(single_instance::request_outcome(
        &single_instance::socket_name(),
        REQUEST_PAIR,
    ))
}

/// Whether this launch starts with the window hidden.
fn start_hidden(config: &Config, minimized_flag: bool) -> bool {
    minimized_flag || config.start_minimized
}

/// Start the Host, or ask the one that already owns this user's lock to show.
fn host(
    port_override: Option<u16>,
    advertise_override: Option<String>,
    input: BackendChoice,
    minimized: bool,
    from_window: bool,
) -> ExitCode {
    let config_dir = match config::config_dir() {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!("wandpad: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (config, warning) = load_config(&config_dir.join("config.toml"));
    let selection = match choose(input, &config.host_layout) {
        Ok(selection) => selection,
        Err(error) => {
            eprintln!("wandpad: {error}");
            return ExitCode::FAILURE;
        }
    };
    for warning in &selection.warnings {
        eprintln!("wandpad: warning: {warning}");
    }
    println!("wandpad: input backend: {}", describe(selection.kind));

    let control = Control::new();
    let _lock = match claim_instance(from_window) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            // `claim_instance` already sent the show request unless a window
            // started this core; in that case the window is already connecting
            // and another window would be a duplicate.
            if from_window {
                println!("wandpad: already running");
            } else {
                println!("wandpad: already running; showing the window");
            }
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("wandpad: could not lock the single-instance file: {error}");
            return ExitCode::FAILURE;
        }
    };

    let port = effective_port(&config, port_override);
    let identity = match HostIdentity::load_or_generate(&config_dir) {
        Ok(identity) => identity,
        Err(error) => {
            eprintln!("wandpad: {error}");
            return ExitCode::FAILURE;
        }
    };
    // A configured or command-line address is an explicit choice and must
    // survive later offer refreshes; otherwise start with the current guess and
    // resolve it again when the user asks for a code (a login autostart may
    // beat the network).
    let advertise_override = advertise_override
        .or_else(|| config.advertise.clone())
        .map(|host| host.trim().to_owned())
        .filter(|host| !host.is_empty());
    let advertisement = HostAdvertisement {
        host: advertise_override
            .clone()
            .unwrap_or_else(pairing::discover_lan_address),
        port,
        fingerprint: identity.fingerprint().colon_hex(),
        name: "wandpad".to_owned(),
    };
    let pairing = match PairingManager::load(config_dir.join(PAIRINGS_FILE), advertisement.clone())
    {
        Ok(pairing) => {
            if advertise_override.is_some() {
                pairing.pin_advertisement();
            }
            Arc::new(pairing)
        }
        Err(error) => {
            eprintln!("wandpad: {error}");
            return ExitCode::FAILURE;
        }
    };
    let status = StatusHandle::new(port);
    let hidden = start_hidden(&config, minimized);
    // The window process owns the visible flag: the core learns it from the
    // window's `window_visible` report and from the last lease ending, never
    // from the launch arguments. Until a window reports, the notifier must
    // assume the user is not looking.
    // The core owns both the settings file and the real autostart entry from
    // here on. The window only sends field-level `set` commands.
    let config_handle = ConfigHandle::new(
        config.clone(),
        Some(config_dir.join("config.toml")),
        warning.clone(),
        port_override,
    );
    let autostart_handle = AutostartHandle::system();
    autostart_handle.apply(config.autostart);

    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("wandpad: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    // The portal worker owns the grant and the restore token. Windows and a
    // usable X11 keyboard type Unicode themselves, so they publish
    // `text_full: true` through a native controller and no portal injector:
    // their `text` Commands go straight to the backend on the same ordered
    // path. A backend that cannot type must not claim full text.
    let backend_capabilities = selection.backend.capabilities();
    let backend = selection.backend;
    let (text, text_injector) = text_controller(
        &runtime,
        status.clone(),
        selection.kind,
        backend_capabilities,
        Arc::clone(&backend),
        TokenStore::at(config_dir.join(crate::text::TOKEN_FILE_NAME)),
    );
    let (server, address) = match bind_listener(
        &runtime,
        port,
        &status,
        backend,
        text_injector,
        identity,
        Arc::clone(&pairing),
    ) {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("wandpad: {error}");
            return ExitCode::FAILURE;
        }
    };
    let window = window_manager(status.clone(), Arc::clone(&control));
    let server = server.with_window(window.clone());
    // `--port 0` only learns its real port at bind; the QR and the manual path
    // must advertise the port a phone can actually reach, never 0.
    if address.port() != advertisement.port {
        pairing.configure(pairing::HostAdvertisement {
            port: address.port(),
            ..advertisement
        });
    }
    let disconnects = server.disconnect_handle();
    let arbiter = server.arbiter();
    let handles = HostHandles::with_core(
        status.clone(),
        Arc::clone(&control),
        disconnects.clone(),
        Arc::clone(&pairing),
        Arc::clone(&arbiter),
        config_handle.clone(),
        autostart_handle.clone(),
        Some(text.clone()),
        backend_capabilities,
    )
    .with_window(window.clone());
    let ipc = match start_ipc(&handles) {
        Ok(ipc) => ipc,
        Err(error) => {
            eprintln!("wandpad: could not start the single-instance channel: {error}");
            return ExitCode::FAILURE;
        }
    };
    // Subscribe before serving: a Client must never start in the gap before
    // the notifier has its receiver.
    crate::notify::spawn(runtime.handle(), &status);
    // The tray degrades to nothing on a desktop without a StatusNotifier host;
    // the window and CLI remain.
    crate::tray::spawn(
        Arc::clone(&control),
        disconnects.clone(),
        status.clone(),
        window.clone(),
    );
    // Only a normal user launch shows the window. `--minimized` (the login
    // autostart) and the start-minimized setting leave the core and tray with
    // no window process at all. The window is a separate process on every
    // platform (ADR-0006); a missing window executable is a warning and the
    // core, tray, CLI and Session keep working.
    if crate::window::opens_window_on_launch(hidden) {
        window.request_show(true);
    }
    let shutdown = serve_listener(&runtime, server);

    println!(
        "wandpad {} listening on wss://{address}",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(warning) = &warning {
        eprintln!("wandpad: {warning}. Using defaults where needed.");
    }

    // There is no in-process window on any platform: the Host window is a
    // separate process. The core, tray, listener, notifier and channel stay
    // alive until the tray or the window's Quit asks to stop. A condition
    // variable means this is a real sleep, not a poll.
    control.wait_for_quit();

    let _ = shutdown.send(());
    // Quit is the settle point for any drag still in the debounce window.
    config_handle.flush();
    runtime.shutdown_timeout(Duration::from_millis(500));
    drop(ipc);
    config_handle.shutdown();

    ExitCode::SUCCESS
}

/// How this run realizes full-Unicode `text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextPath {
    /// The backend types Unicode itself; no portal and no injector.
    Native,
    /// The Wayland portal worker types it and publishes the grant state.
    Portal,
    /// The clipboard injector types it and publishes `text_full`.
    Clipboard,
    /// No backend can type arbitrary Unicode right now.
    Unavailable,
}

/// The one place that decides whether a backend may claim `text_full`.
///
/// X11 and Windows type natively, but only when the backend's keyboard
/// capability is usable: an X11 keymap that cannot carry Wandpad's keys would
/// reject the `text` Command with `capability_denied`, so it must advertise
/// `text_full: false` instead.
///
/// The Wayland uinput backend uses the clipboard on wlroots with data-control
/// and on GNOME/KDE when `wl-clipboard` is installed; otherwise it keeps the
/// portal route.
fn text_path(
    kind: BackendKind,
    capabilities: Capabilities,
    wayland: crate::text::ClipboardRoute,
) -> TextPath {
    match kind {
        // The uinput backend always advertises `keyboard` (it creates a
        // virtual keyboard), so there is no mouse-only uinput case.
        BackendKind::Uinput => match wayland {
            crate::text::ClipboardRoute::Clipboard => TextPath::Clipboard,
            crate::text::ClipboardRoute::Portal => TextPath::Portal,
            crate::text::ClipboardRoute::LayoutOnly => TextPath::Unavailable,
        },
        BackendKind::X11 | BackendKind::Windows if capabilities.keyboard => TextPath::Native,
        BackendKind::X11 | BackendKind::Windows | BackendKind::Fake => TextPath::Unavailable,
    }
}

fn text_controller(
    runtime: &tokio::runtime::Runtime,
    status: StatusHandle,
    kind: BackendKind,
    capabilities: Capabilities,
    backend: Arc<dyn InputBackend>,
    token_store: TokenStore,
) -> (TextController, Option<Arc<dyn TextInjector>>) {
    // The Linux clipboard arm consumes the backend; no other non-Linux arm
    // needs it.
    #[cfg(not(target_os = "linux"))]
    let _ = &backend;
    let wayland = if kind == BackendKind::Uinput {
        crate::text::clipboard_route()
    } else {
        crate::text::ClipboardRoute::Portal
    };
    match text_path(kind, capabilities, wayland) {
        #[cfg(target_os = "linux")]
        TextPath::Clipboard => crate::text::start_clipboard(runtime.handle(), status, backend),
        #[cfg(not(target_os = "linux"))]
        TextPath::Clipboard => (
            TextController::without_portal(
                status,
                "the Wayland clipboard text path is only available on Linux",
            ),
            None,
        ),
        TextPath::Portal => {
            let controller = crate::text::start_wayland(runtime.handle(), status, token_store);
            let injector: Arc<dyn TextInjector> = Arc::new(controller.clone());
            (controller, Some(injector))
        }
        TextPath::Native => (TextController::native(status), None),
        TextPath::Unavailable => {
            let reason = match kind {
                BackendKind::Uinput => {
                    "the compositor has no usable clipboard protocol; \
                     only layout keycodes are available"
                }
                BackendKind::Fake => "the fake backend records Commands instead of typing",
                BackendKind::Windows => {
                    "the Windows keyboard backend is not usable; full text is unavailable"
                }
                _ => {
                    "the X11 keyboard mapping does not cover Wandpad's keys; \
                      full text is unavailable"
                }
            };
            (TextController::without_portal(status, reason), None)
        }
    }
}

fn describe(kind: BackendKind) -> &'static str {
    match kind {
        BackendKind::Fake => "fake (Commands are recorded, not injected)",
        BackendKind::X11 => "X11 XTest",
        BackendKind::Windows => "Windows SendInput",
        BackendKind::Uinput => "Wayland uinput (pointer, keyboard, media)",
    }
}

/// Take the one Host lock for this user, or ask the current owner to show.
///
/// A core started by a window passes `from_window`: the window is already the
/// one connecting, so the existing Host must not be asked to open another.
fn claim_instance(from_window: bool) -> std::io::Result<Option<InstanceLock>> {
    let Some(lock) = single_instance::acquire_instance_lock()? else {
        // The channel is best effort: another process may still be starting
        // its IPC server, but the lock already proves it owns the Host role.
        if shows_the_running_host(from_window) {
            let _ = single_instance::request(&single_instance::socket_name(), REQUEST_SHOW);
        }
        return Ok(None);
    };
    Ok(Some(lock))
}

/// Whether losing the single-instance race should ask the winner to show.
fn shows_the_running_host(from_window: bool) -> bool {
    !from_window
}

fn load_config(path: &Path) -> (Config, Option<String>) {
    match Config::load_from(path) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(error.to_string())),
    }
}

/// The port this run binds, without mutating the persisted config.
fn effective_port(config: &Config, port_override: Option<u16>) -> u16 {
    port_override.unwrap_or(config.port)
}

fn start_ipc(handles: &HostHandles) -> std::io::Result<IpcServer> {
    IpcServer::start(&single_instance::socket_name(), handles.clone())
}

/// The window manager for this platform.
///
/// Windows starts the sibling WinUI executable and Linux the sibling GTK
/// window (ADR-0008); both go through the same [`WindowManager`] and
/// [`ProcessLauncher`]. A window executable that cannot be located prints a
/// warning and falls back to the headless manager: a missing window binary is
/// not a core failure, so the tray, the CLI and the phone Session keep working.
/// Other platforms have no Host window yet and stay headless.
fn window_manager(status: StatusHandle, control: Arc<Control>) -> WindowManager {
    #[cfg(any(windows, target_os = "linux"))]
    {
        match ProcessLauncher::for_current_core() {
            Ok(launcher) => WindowManager::new(status, control, Some(Arc::new(launcher))),
            Err(error) => {
                eprintln!("wandpad: could not locate the Host window: {error}");
                WindowManager::headless(status, control)
            }
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        WindowManager::headless(status, control)
    }
}

fn build_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}

fn bind_listener(
    runtime: &tokio::runtime::Runtime,
    port: u16,
    status: &StatusHandle,
    backend: Arc<dyn InputBackend>,
    text: Option<Arc<dyn crate::input::TextInjector>>,
    identity: HostIdentity,
    pairing: Arc<PairingManager>,
) -> Result<(Server, std::net::SocketAddr), String> {
    let session_config = SessionConfig::default();
    let server = runtime
        .block_on(Server::bind_with_status(
            ("0.0.0.0", port),
            backend,
            text,
            session_config,
            status.clone(),
            identity,
            pairing,
        ))
        .map_err(|error| format!("could not listen on port {port}: {error}"))?;
    let address = server
        .local_addr()
        .map_err(|error| format!("could not read the listener address: {error}"))?;
    Ok((server, address))
}

/// Keep serving until the returned sender is used or dropped.
fn serve_listener(
    runtime: &tokio::runtime::Runtime,
    server: Server,
) -> tokio::sync::oneshot::Sender<()> {
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    let _listener = runtime.spawn(async move {
        if let Err(error) = server
            .serve(async move {
                let _ = stopped.await;
            })
            .await
        {
            eprintln!("wandpad: listener stopped: {error}");
        }
    });
    shutdown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_PORT;
    use crate::input::FakeBackend;
    use crate::text::ClipboardRoute;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    #[test]
    fn version_flag_reports_package_version() {
        let error = Cli::command()
            .try_get_matches_from(["wandpad", "--version"])
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::DisplayVersion);
        assert_eq!(
            error.to_string().trim(),
            format!("wandpad {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn no_arguments_is_valid_and_uses_the_saved_port() {
        let cli = Cli::try_parse_from(["wandpad"]).expect("the default invocation parses");
        assert_eq!(cli.port, None);
        assert_eq!(cli.input, BackendChoice::Auto);
        assert!(!cli.minimized);
        assert!(cli.command.is_none());
    }

    #[test]
    fn only_a_real_reply_exits_zero() {
        assert_eq!(
            report_reply(Ok(RequestOutcome::Reply("disconnected".to_owned()))),
            ExitCode::SUCCESS
        );
        assert_eq!(
            report_reply(Ok(RequestOutcome::Refused {
                code: crate::ipc_protocol::ErrorCode::ProtocolMismatch,
                message: "protocol version 9 is not supported".to_owned(),
            })),
            ExitCode::FAILURE,
            "a typed refusal must not look like success"
        );
        assert_eq!(
            report_reply(Ok(RequestOutcome::Refused {
                code: crate::ipc_protocol::ErrorCode::Forbidden,
                message: "the peer user is not available".to_owned(),
            })),
            ExitCode::FAILURE
        );
        assert_eq!(
            report_reply(Ok(RequestOutcome::Unknown(
                "unknown request: bogus".to_owned()
            ))),
            ExitCode::FAILURE
        );
        assert_eq!(
            report_reply(Err(std::io::Error::from(
                std::io::ErrorKind::ConnectionRefused
            ))),
            ExitCode::FAILURE
        );
    }

    #[test]
    fn disconnect_and_pair_are_subcommands() {
        let cli = Cli::try_parse_from(["wandpad", "disconnect"]).expect("disconnect parses");
        assert!(matches!(cli.command, Some(Command::Disconnect)));

        let cli = Cli::try_parse_from(["wandpad", "pair"]).expect("pair parses");
        assert!(matches!(cli.command, Some(Command::Pair)));
    }

    #[test]
    fn a_window_started_core_does_not_ask_for_a_second_window() {
        assert!(shows_the_running_host(false));
        assert!(!shows_the_running_host(true));

        let cli = Cli::try_parse_from(["wandpad", "--minimized", "--from-window"])
            .expect("the internal flag parses");
        assert!(cli.minimized && cli.from_window);
    }

    #[test]
    fn the_minimized_flag_forces_a_hidden_start() {
        let cli = Cli::try_parse_from(["wandpad", "--minimized"]).expect("the flag parses");
        assert!(cli.minimized);
        assert!(start_hidden(&Config::default(), cli.minimized));
    }

    #[test]
    fn a_normal_launch_shows_the_window() {
        let cli = Cli::try_parse_from(["wandpad"]).expect("the default invocation parses");
        assert!(!start_hidden(&Config::default(), cli.minimized));
    }

    #[test]
    fn the_saved_start_minimized_setting_hides_the_window() {
        let config = Config {
            start_minimized: true,
            ..Config::default()
        };

        assert!(start_hidden(&config, false));
    }

    #[test]
    fn the_default_port_matches_the_spec() {
        assert_eq!(DEFAULT_PORT, 17321);
        assert_eq!(Config::default().port, DEFAULT_PORT);
    }

    #[test]
    fn port_is_configurable() {
        let cli = Cli::try_parse_from(["wandpad", "--port", "18000"]).expect("port parses");
        assert_eq!(cli.port, Some(18000));
    }

    #[test]
    fn the_advertised_address_can_be_overridden() {
        let cli = Cli::try_parse_from(["wandpad", "--advertise", "192.168.1.10"])
            .expect("advertise parses");
        assert_eq!(cli.advertise.as_deref(), Some("192.168.1.10"));
    }

    #[test]
    fn status_is_a_subcommand() {
        let cli = Cli::try_parse_from(["wandpad", "status"]).expect("status parses");
        assert!(matches!(cli.command, Some(Command::Status)));
        assert_eq!(cli.port, None);
    }

    #[test]
    fn setup_is_a_subcommand_with_a_dry_run_flag() {
        let cli = Cli::try_parse_from(["wandpad", "setup"]).expect("setup parses");
        assert!(matches!(
            cli.command,
            Some(Command::Setup {
                dry_run: false,
                remove: false
            })
        ));

        let cli = Cli::try_parse_from(["wandpad", "setup", "--dry-run"]).expect("dry-run parses");
        assert!(matches!(
            cli.command,
            Some(Command::Setup {
                dry_run: true,
                remove: false
            })
        ));

        let cli = Cli::try_parse_from(["wandpad", "setup", "--remove"]).expect("remove parses");
        assert!(matches!(
            cli.command,
            Some(Command::Setup {
                dry_run: false,
                remove: true
            })
        ));
    }

    #[test]
    fn a_port_override_is_used_for_the_run_but_not_saved() {
        let config = Config::default();

        assert_eq!(effective_port(&config, Some(18000)), 18000);
        assert_eq!(
            config.port, DEFAULT_PORT,
            "the saved config keeps its own port"
        );
        assert_eq!(effective_port(&config, None), DEFAULT_PORT);
    }

    #[test]
    fn native_text_backends_bypass_the_portal_injector() {
        assert_eq!(
            text_path(BackendKind::X11, Capabilities::ALL, ClipboardRoute::Portal),
            TextPath::Native
        );
        assert_eq!(
            text_path(
                BackendKind::Windows,
                Capabilities::ALL,
                ClipboardRoute::Portal
            ),
            TextPath::Native
        );
        assert_eq!(
            text_path(
                BackendKind::Uinput,
                Capabilities::ALL,
                ClipboardRoute::Portal
            ),
            TextPath::Portal
        );
        assert_eq!(
            text_path(
                BackendKind::Uinput,
                Capabilities::ALL,
                ClipboardRoute::Clipboard
            ),
            TextPath::Clipboard
        );
        assert_eq!(
            text_path(
                BackendKind::Uinput,
                Capabilities::ALL,
                ClipboardRoute::LayoutOnly
            ),
            TextPath::Unavailable,
            "a compositor without a usable clipboard must fall back, not claim the portal"
        );
        assert_eq!(
            text_path(BackendKind::Fake, Capabilities::ALL, ClipboardRoute::Portal),
            TextPath::Unavailable
        );
    }

    #[test]
    fn an_unusable_keyboard_cannot_claim_native_text() {
        assert_eq!(
            text_path(
                BackendKind::X11,
                Capabilities::MOUSE_ONLY,
                ClipboardRoute::Portal
            ),
            TextPath::Unavailable
        );
        assert_eq!(
            text_path(
                BackendKind::Windows,
                Capabilities::MOUSE_ONLY,
                ClipboardRoute::Portal
            ),
            TextPath::Unavailable
        );
        // The uinput backend always reports `keyboard`, so a mouse-only
        // uinput case does not exist.
    }

    #[test]
    fn a_usable_x11_keyboard_advertises_full_text_with_no_injector() {
        let runtime = build_runtime().expect("build the async runtime");
        let status = StatusHandle::new(DEFAULT_PORT);
        let store = TokenStore::at(std::env::temp_dir().join("wandpad-x11-token"));

        let (controller, injector) = text_controller(
            &runtime,
            status.clone(),
            BackendKind::X11,
            Capabilities::ALL,
            Arc::new(FakeBackend::new()),
            store,
        );

        assert!(injector.is_none(), "native text has no portal injector");
        assert!(controller.is_full_text());
        assert!(status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, crate::text::TextState::Native);
    }

    #[test]
    fn an_unusable_x11_keymap_advertises_no_full_text() {
        let runtime = build_runtime().expect("build the async runtime");
        let status = StatusHandle::new(DEFAULT_PORT);
        let store = TokenStore::at(std::env::temp_dir().join("wandpad-x11-token-2"));

        let (controller, injector) = text_controller(
            &runtime,
            status.clone(),
            BackendKind::X11,
            Capabilities::MOUSE_ONLY,
            Arc::new(FakeBackend::new()),
            store,
        );

        assert!(injector.is_none());
        assert!(!controller.is_full_text(), "this keymap cannot type");
        assert!(!status.snapshot().text_full);
        assert_eq!(
            status.snapshot().text_state,
            crate::text::TextState::Unavailable,
            "an unusable keyboard has no grant that could fix it"
        );
        let notice = status.snapshot().text_notice.unwrap_or_default();
        assert!(notice.contains("keyboard mapping"), "{notice}");
    }

    #[test]
    fn the_input_backend_can_be_overridden() {
        for (name, expected) in [
            ("fake", BackendChoice::Fake),
            ("x11", BackendChoice::X11),
            ("windows", BackendChoice::Windows),
            ("uinput", BackendChoice::Uinput),
            ("auto", BackendChoice::Auto),
        ] {
            let cli =
                Cli::try_parse_from(["wandpad", "--input", name]).expect("the override parses");
            assert_eq!(cli.input, expected);
        }
    }

    #[test]
    fn an_unknown_input_backend_is_rejected() {
        assert!(Cli::try_parse_from(["wandpad", "--input", "wayland"]).is_err());
    }
}
