use std::process::ExitCode;

use clap::Parser;

use crate::net::{DEFAULT_PORT, serve_forever};

/// Wireless pad, keyboard and media remote for a computer.
#[derive(Debug, Parser)]
#[command(name = "wandpad", version)]
pub struct Cli {
    /// TCP port to serve the WebSocket endpoint on.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    pub port: u16,
}

/// Parse the command line and run the Host.
pub fn run() -> ExitCode {
    let cli = Cli::parse();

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

    match runtime.block_on(serve_forever(cli.port)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wandpad: {error}");
            ExitCode::FAILURE
        }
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
