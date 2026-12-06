// The Host is a tray application on Windows: Explorer must not open a console
// window. A terminal launch still gets output because `main` attaches to the
// parent console before the CLI prints anything.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(windows)]
    attach_parent_console();
    wandpad::cli::run()
}

/// Attach to the terminal that launched this process, if there is one.
///
/// `windows_subsystem = "windows"` starts with no console and no standard
/// handles. `AttachConsole` replaces those handles with the parent console's,
/// so `println!` reaches the terminal; Explorer has no console, the call fails,
/// and the Host stays windowless.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

    // SAFETY: no other thread uses the console yet, and a missing parent
    // console is an expected, harmless failure.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
