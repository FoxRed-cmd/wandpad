//! Runtime **Input backend** selection.
//!
//! Auto mode is deliberately boring: Windows gets SendInput, Linux gets XTest
//! when `$DISPLAY` is set, and everything else falls back to the recording
//! fake backend with a warning. Wayland uinput is a later slice (#13), so an
//! X11 choice on a Wayland desktop only reaches X11/XWayland clients.
//!
//! `--input fake|x11|windows` is the explicit debug override. An explicit
//! choice that the platform cannot provide is an error, never a silent
//! fallback: on-device checkpoints can trust it not to touch the desktop.

use std::env;
use std::sync::Arc;

use clap::ValueEnum;

use super::{FakeBackend, InputBackend, InputError};

/// The `--input` override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BackendChoice {
    /// Pick the platform backend, or the fake backend with a warning.
    Auto,
    /// Record Commands instead of injecting them.
    Fake,
    /// X11 XTest (Linux only).
    X11,
    /// Windows SendInput (Windows only).
    Windows,
}

/// The platform family that decides Auto mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Other,
}

/// The backend Auto mode or an explicit choice resolved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Fake,
    X11,
    Windows,
}

/// A chosen backend plus anything the Host should tell the user about it.
pub struct Selection {
    pub backend: Arc<dyn InputBackend>,
    pub kind: BackendKind,
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for Selection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Selection")
            .field("kind", &self.kind)
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}

/// The platform this build is running on.
pub fn current_platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Other
    }
}

/// Whether an X11 display is advertised in the environment.
pub fn display_present() -> bool {
    env::var_os("DISPLAY").is_some_and(|display| !display.is_empty())
}

/// Resolve a preference to a backend kind, without side effects.
pub fn resolve(
    choice: BackendChoice,
    platform: Platform,
    has_display: bool,
) -> Result<BackendKind, InputError> {
    match choice {
        BackendChoice::Auto => Ok(match platform {
            Platform::Windows => BackendKind::Windows,
            Platform::Linux if has_display => BackendKind::X11,
            Platform::Linux | Platform::Other => BackendKind::Fake,
        }),
        BackendChoice::Fake => Ok(BackendKind::Fake),
        BackendChoice::X11 if platform == Platform::Linux => Ok(BackendKind::X11),
        BackendChoice::X11 => Err(InputError::new(
            "--input x11 needs a Linux X11 display; this Host was built for another platform",
        )),
        BackendChoice::Windows if platform == Platform::Windows => Ok(BackendKind::Windows),
        BackendChoice::Windows => Err(InputError::new(
            "--input windows needs a Windows build of the Host",
        )),
    }
}

/// Resolve and construct the backend for this machine.
pub fn choose(choice: BackendChoice) -> Result<Selection, InputError> {
    let platform = current_platform();
    let has_display = display_present();
    let kind = resolve(choice, platform, has_display)?;
    let mut warnings = Vec::new();

    let backend: Arc<dyn InputBackend> = match kind {
        BackendKind::Fake => {
            if choice == BackendChoice::Auto {
                warnings.push(match platform {
                    Platform::Linux => {
                        "no $DISPLAY: input injection is disabled; using the fake backend \
                         (Wayland uinput arrives in #13)"
                            .to_owned()
                    }
                    Platform::Windows => {
                        "could not select SendInput; using the fake backend".to_owned()
                    }
                    Platform::Other => {
                        "this platform has no Input backend yet; using the fake backend".to_owned()
                    }
                });
            }
            Arc::new(FakeBackend::new())
        }
        BackendKind::X11 => match start_x11() {
            Ok(backend) => {
                if env::var_os("WAYLAND_DISPLAY").is_some() {
                    warnings.push(
                        "this is a Wayland session: XTest reaches X11/XWayland clients only; \
                         native Wayland input arrives in #13"
                            .to_owned(),
                    );
                }
                backend
            }
            Err(error) if choice == BackendChoice::Auto => {
                warnings.push(format!(
                    "X11 is unavailable ({error}); using the fake backend"
                ));
                Arc::new(FakeBackend::new())
            }
            Err(error) => return Err(error),
        },
        BackendKind::Windows => start_windows()?,
    };

    Ok(Selection {
        backend,
        kind,
        warnings,
    })
}

#[cfg(target_os = "linux")]
fn start_x11() -> Result<Arc<dyn InputBackend>, InputError> {
    crate::input::x11::X11Backend::new().map(|backend| Arc::new(backend) as Arc<dyn InputBackend>)
}

#[cfg(not(target_os = "linux"))]
fn start_x11() -> Result<Arc<dyn InputBackend>, InputError> {
    Err(InputError::new("X11 is only available on Linux"))
}

#[cfg(windows)]
fn start_windows() -> Result<Arc<dyn InputBackend>, InputError> {
    Ok(Arc::new(crate::input::windows::WindowsBackend::new()))
}

#[cfg(not(windows))]
fn start_windows() -> Result<Arc<dyn InputBackend>, InputError> {
    Err(InputError::new(
        "Windows SendInput is only available in a Windows build",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_uses_send_input_on_windows() {
        assert_eq!(
            resolve(BackendChoice::Auto, Platform::Windows, true).unwrap(),
            BackendKind::Windows
        );
    }

    #[test]
    fn auto_uses_xtest_on_linux_when_display_is_set() {
        assert_eq!(
            resolve(BackendChoice::Auto, Platform::Linux, true).unwrap(),
            BackendKind::X11
        );
    }

    #[test]
    fn auto_falls_back_to_fake_without_a_display() {
        assert_eq!(
            resolve(BackendChoice::Auto, Platform::Linux, false).unwrap(),
            BackendKind::Fake
        );
        assert_eq!(
            resolve(BackendChoice::Auto, Platform::Other, true).unwrap(),
            BackendKind::Fake
        );
    }

    #[test]
    fn the_fake_override_works_everywhere() {
        for platform in [Platform::Windows, Platform::Linux, Platform::Other] {
            assert_eq!(
                resolve(BackendChoice::Fake, platform, true).unwrap(),
                BackendKind::Fake
            );
        }
    }

    #[test]
    fn explicit_x11_is_linux_only() {
        assert_eq!(
            resolve(BackendChoice::X11, Platform::Linux, false).unwrap(),
            BackendKind::X11,
            "the explicit override still lets the constructor report a missing display"
        );
        assert!(resolve(BackendChoice::X11, Platform::Windows, true).is_err());
        assert!(resolve(BackendChoice::X11, Platform::Other, true).is_err());
    }

    #[test]
    fn explicit_windows_is_windows_only() {
        assert_eq!(
            resolve(BackendChoice::Windows, Platform::Windows, false).unwrap(),
            BackendKind::Windows
        );
        assert!(resolve(BackendChoice::Windows, Platform::Linux, true).is_err());
        assert!(resolve(BackendChoice::Windows, Platform::Other, true).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn the_non_windows_stub_returns_an_error_instead_of_panicking() {
        assert!(start_windows().is_err());
    }
}
