use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::config::Config;
use crate::input::{FakeBackend, InputBackend};
use crate::net::Server;
use crate::session::SessionConfig;
use crate::single_instance::{self, IpcServer, REQUEST_SHOW, REQUEST_STATUS, SOCKET_NAME, Wake};
use crate::status::StatusHandle;
use crate::ui;

/// Wireless pad, keyboard and media remote for a computer.
#[derive(Debug, Parser)]
#[command(name = "wandpad", version)]
pub struct Cli {
    /// TCP port to serve the WebSocket endpoint on.
    ///
    /// Overrides the saved Host config for this run.
    #[arg(long)]
    pub port: Option<u16>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print the running Host's state, or "not running".
    Status,
}

/// Parse the command line and run the Host.
pub fn run() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Some(Command::Status) => status(),
        None => host(cli.port),
    }
}

fn status() -> ExitCode {
    match single_instance::request(SOCKET_NAME, REQUEST_STATUS) {
        Ok(line) => println!("{line}"),
        Err(_) => println!("not running"),
    }
    ExitCode::SUCCESS
}

fn host(port_override: Option<u16>) -> ExitCode {
    // `wandpad` on an already running Host opens or focuses that window. The
    // request happens before binding a listener, so a second launch can never
    // start a second WebSocket endpoint.
    if single_instance::request(SOCKET_NAME, REQUEST_SHOW).is_ok() {
        println!("wandpad: already running; showing the window");
        return ExitCode::SUCCESS;
    }

    let (mut config, warning) = match Config::load() {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(error.to_string())),
    };
    if let Some(port) = port_override {
        config.port = port;
    }
    let port = config.port;

    let status = StatusHandle::new(port, false);
    let (control, control_requests) = std::sync::mpsc::channel();
    let wake_slot: Arc<Mutex<Option<eframe::egui::Context>>> = Arc::new(Mutex::new(None));
    let wake: Wake = {
        let slot = Arc::clone(&wake_slot);
        Arc::new(move || {
            if let Some(ctx) = slot.lock().expect("wake slot").as_ref() {
                ctx.request_repaint();
            }
        })
    };

    let ipc = match IpcServer::start(SOCKET_NAME, status.clone(), control, wake) {
        Ok(ipc) => ipc,
        Err(error) => {
            // Another launch may have won the race between the first request
            // and this bind; ask it to show the window instead.
            if single_instance::request(SOCKET_NAME, REQUEST_SHOW).is_ok() {
                println!("wandpad: already running; showing the window");
                return ExitCode::SUCCESS;
            }
            eprintln!("wandpad: could not start the single-instance channel: {error}");
            return ExitCode::FAILURE;
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("wandpad: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    let backend: Arc<dyn InputBackend> = Arc::new(FakeBackend::null());
    let session_config = SessionConfig::default();
    let server = match runtime.block_on(Server::bind_with_status(
        ("0.0.0.0", port),
        backend,
        session_config,
        status.clone(),
    )) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("wandpad: could not listen on port {port}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let address = match server.local_addr() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("wandpad: could not read the listener address: {error}");
            return ExitCode::FAILURE;
        }
    };
    let disconnects = server.disconnect_handle();

    println!(
        "wandpad {} listening on ws://{address}",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(warning) = &warning {
        eprintln!("wandpad: {warning}. Using defaults where needed.");
    }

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

    let window = ui::run(ui::Startup {
        config,
        config_path: Config::path(),
        config_warning: warning,
        status,
        disconnects,
        control: control_requests,
    });

    let _ = shutdown.send(());
    runtime.shutdown_timeout(Duration::from_millis(500));
    drop(ipc);

    match window {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wandpad: could not open the window: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_PORT;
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
        assert!(cli.command.is_none());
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
    fn status_is_a_subcommand() {
        let cli = Cli::try_parse_from(["wandpad", "status"]).expect("status parses");
        assert!(matches!(cli.command, Some(Command::Status)));
        assert_eq!(cli.port, None);
    }
}
