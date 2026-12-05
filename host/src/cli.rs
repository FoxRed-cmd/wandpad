use std::process::ExitCode;

use clap::Parser;

use crate::input::{BackendChoice, choose};
use crate::net::{DEFAULT_PORT, serve_forever};

/// Wireless pad, keyboard and media remote for a computer.
#[derive(Debug, Parser)]
#[command(name = "wandpad", version)]
pub struct Cli {
    /// TCP port to serve the WebSocket endpoint on.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    pub port: u16,

    /// Input backend: auto picks the platform backend or the fake one.
    #[arg(long, value_enum, default_value_t = BackendChoice::Auto)]
    pub input: BackendChoice,
}

/// Parse the command line and run the Host.
pub fn run() -> ExitCode {
    let cli = Cli::parse();

    let selection = match choose(cli.input) {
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

    match runtime.block_on(serve_forever(cli.port, selection.backend)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wandpad: {error}");
            ExitCode::FAILURE
        }
    }
}

fn describe(kind: crate::input::BackendKind) -> &'static str {
    use crate::input::BackendKind;

    match kind {
        BackendKind::Fake => "fake (Commands are recorded, not injected)",
        BackendKind::X11 => "X11 XTest",
        BackendKind::Windows => "Windows SendInput",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn no_arguments_is_valid() {
        let cli = Cli::try_parse_from(["wandpad"]).expect("the default invocation parses");
        assert_eq!(cli.port, DEFAULT_PORT);
        assert_eq!(cli.input, BackendChoice::Auto);
    }

    #[test]
    fn the_input_backend_can_be_overridden() {
        for (name, expected) in [
            ("fake", BackendChoice::Fake),
            ("x11", BackendChoice::X11),
            ("windows", BackendChoice::Windows),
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

    #[test]
    fn the_default_port_matches_the_spec() {
        assert_eq!(DEFAULT_PORT, 17321);
    }

    #[test]
    fn port_is_configurable() {
        let cli = Cli::try_parse_from(["wandpad", "--port", "18000"]).expect("port parses");
        assert_eq!(cli.port, 18000);
    }
}
