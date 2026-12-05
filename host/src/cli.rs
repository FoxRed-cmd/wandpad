use std::process::ExitCode;

use clap::Parser;

/// Wireless pad, keyboard and media remote for a computer.
#[derive(Debug, Parser)]
#[command(name = "wandpad", version)]
pub struct Cli {}

/// Parse the command line and run the Host.
pub fn run() -> ExitCode {
    let _cli = Cli::parse();
    println!(
        "wandpad {} — the Host is not implemented yet",
        env!("CARGO_PKG_VERSION")
    );
    ExitCode::SUCCESS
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
        assert!(Cli::try_parse_from(["wandpad"]).is_ok());
    }
}
