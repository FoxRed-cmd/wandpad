//! Runtime **Input backend** selection.
//!
//! Auto mode is deliberately boring: Windows gets SendInput; Linux under X11
//! gets XTest; Linux under Wayland gets uinput when `/dev/uinput` is usable,
//! because XTest only reaches X11/XWayland clients there. If uinput is
//! unavailable under Wayland the Host falls back to XTest when a display
//! exists (or the fake backend otherwise) and warns with the exact fix.
//!
//! `--input fake|x11|windows|uinput` is the explicit debug override. An
//! explicit choice that the platform cannot provide is an error, never a
//! silent fallback: on-device checkpoints can trust it not to touch the
//! desktop.

use std::env;
use std::sync::Arc;

use clap::ValueEnum;

use super::wayland::UinputAccess;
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
    /// Wayland `/dev/uinput` (Linux only).
    Uinput,
}

/// The platform family that decides Auto mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Other,
}

/// The kind of desktop session the Host inherited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionType {
    Wayland,
    X11,
    Unknown,
}

/// The backend Auto mode or an explicit choice resolved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Fake,
    X11,
    Windows,
    Uinput,
}

/// What the Host can see about its runtime environment.
///
/// Kept as plain data so the whole selection matrix is tested without a
/// display, a device or a particular build target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub platform: Platform,
    pub session: SessionType,
    pub has_display: bool,
    pub uinput: UinputAccess,
}

impl Environment {
    /// Inspect this machine.
    pub fn current() -> Self {
        Self {
            platform: current_platform(),
            session: session_type(),
            has_display: display_present(),
            uinput: probe_uinput(),
        }
    }
}

/// A chosen backend kind plus anything the Host should tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub kind: BackendKind,
    pub warnings: Vec<String>,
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

/// Classify a session from the values this process inherited.
///
/// Kept pure so the detection matrix is testable without mutating the
/// process environment. `WAYLAND_DISPLAY` is the usual signal;
/// `XDG_SESSION_TYPE=wayland` covers sessions that start the Host without the
/// socket variable but still use a Wayland compositor.
pub(crate) fn session_from(
    wayland_display: Option<&str>,
    xdg_session_type: Option<&str>,
    display: Option<&str>,
) -> SessionType {
    if wayland_display.is_some_and(|value| !value.is_empty())
        || xdg_session_type.is_some_and(|value| value.eq_ignore_ascii_case("wayland"))
    {
        SessionType::Wayland
    } else if display.is_some_and(|value| !value.is_empty()) {
        SessionType::X11
    } else {
        SessionType::Unknown
    }
}

/// Whether this is a Wayland session.
pub fn wayland_present() -> bool {
    session_type() == SessionType::Wayland
}

/// The session type visible to this process.
pub fn session_type() -> SessionType {
    let wayland_display = env::var("WAYLAND_DISPLAY").ok();
    let xdg_session_type = env::var("XDG_SESSION_TYPE").ok();
    let display = env::var("DISPLAY").ok();
    session_from(
        wayland_display.as_deref(),
        xdg_session_type.as_deref(),
        display.as_deref(),
    )
}

/// Resolve a preference to a backend kind, without side effects.
pub fn resolve(
    choice: BackendChoice,
    environment: &Environment,
) -> Result<BackendKind, InputError> {
    decide(choice, environment).map(|decision| decision.kind)
}

/// Resolve a preference, including the warnings the Host should print.
pub fn decide(choice: BackendChoice, environment: &Environment) -> Result<Decision, InputError> {
    let mut warnings = Vec::new();
    let kind = match choice {
        BackendChoice::Auto => match environment.platform {
            Platform::Windows => BackendKind::Windows,
            Platform::Linux => match environment.session {
                SessionType::Wayland => match environment.uinput {
                    UinputAccess::Usable => BackendKind::Uinput,
                    _ => {
                        warnings.push(wayland_fallback_warning(
                            &environment.uinput,
                            environment.has_display,
                        ));
                        if environment.has_display {
                            BackendKind::X11
                        } else {
                            BackendKind::Fake
                        }
                    }
                },
                SessionType::X11 | SessionType::Unknown if environment.has_display => {
                    BackendKind::X11
                }
                SessionType::X11 | SessionType::Unknown => {
                    warnings.push(
                        "no $DISPLAY: input injection is disabled; using the fake backend"
                            .to_owned(),
                    );
                    BackendKind::Fake
                }
            },
            Platform::Other => {
                warnings.push(
                    "this platform has no Input backend yet; using the fake backend".to_owned(),
                );
                BackendKind::Fake
            }
        },
        BackendChoice::Fake => BackendKind::Fake,
        BackendChoice::X11 if environment.platform == Platform::Linux => {
            if environment.session == SessionType::Wayland {
                warnings.push(
                    "this is a Wayland session: XTest reaches X11/XWayland clients only; \
                     use `--input uinput` or `--input auto` for native Wayland input"
                        .to_owned(),
                );
            }
            BackendKind::X11
        }
        BackendChoice::X11 => {
            return Err(InputError::new(
                "--input x11 needs a Linux X11 display; this Host was built for another platform",
            ));
        }
        BackendChoice::Windows if environment.platform == Platform::Windows => BackendKind::Windows,
        BackendChoice::Windows => {
            return Err(InputError::new(
                "--input windows needs a Windows build of the Host",
            ));
        }
        BackendChoice::Uinput if environment.platform == Platform::Linux => BackendKind::Uinput,
        BackendChoice::Uinput => {
            return Err(InputError::new(
                "--input uinput needs a Linux build of the Host",
            ));
        }
    };

    Ok(Decision { kind, warnings })
}

fn wayland_fallback_warning(access: &UinputAccess, has_display: bool) -> String {
    let fallback = if has_display {
        "falling back to XTest, which only reaches X11/XWayland clients"
    } else {
        "using the fake backend"
    };
    format!(
        "Wayland uinput is unavailable ({}); {fallback}. {}",
        access.reason(),
        super::wayland::REMEDIATION
    )
}

/// Constructs the platform backends; split out so fallback order is testable.
trait BackendFactory {
    fn x11(&self) -> Result<Arc<dyn InputBackend>, InputError>;
    fn windows(&self) -> Result<Arc<dyn InputBackend>, InputError>;
    fn uinput(&self, layout: &str) -> Result<Arc<dyn InputBackend>, InputError>;
}

struct SystemFactory;

impl BackendFactory for SystemFactory {
    fn x11(&self) -> Result<Arc<dyn InputBackend>, InputError> {
        start_x11()
    }

    fn windows(&self) -> Result<Arc<dyn InputBackend>, InputError> {
        start_windows()
    }

    fn uinput(&self, layout: &str) -> Result<Arc<dyn InputBackend>, InputError> {
        start_uinput(layout)
    }
}

/// Resolve and construct the backend for this machine.
pub fn choose(choice: BackendChoice, layout: &str) -> Result<Selection, InputError> {
    choose_with(choice, layout, &Environment::current(), &SystemFactory)
}

fn choose_with(
    choice: BackendChoice,
    layout: &str,
    environment: &Environment,
    factory: &dyn BackendFactory,
) -> Result<Selection, InputError> {
    let decision = decide(choice, environment)?;
    let mut warnings = decision.warnings;
    let mut kind = decision.kind;

    let backend: Arc<dyn InputBackend> = match kind {
        BackendKind::Fake => Arc::new(FakeBackend::new()),
        BackendKind::X11 => match factory.x11() {
            Ok(backend) => backend,
            Err(error) if choice == BackendChoice::Auto => {
                warnings.push(format!(
                    "X11 is unavailable ({error}); using the fake backend"
                ));
                kind = BackendKind::Fake;
                Arc::new(FakeBackend::new())
            }
            Err(error) => return Err(error),
        },
        BackendKind::Windows => factory.windows()?,
        BackendKind::Uinput => match factory.uinput(layout) {
            Ok(backend) => backend,
            Err(error) if choice == BackendChoice::Auto => {
                // The probe only proves the node opens. Device creation can
                // still fail (SELinux, a policy change, an exhausted limit),
                // and the documented matrix still prefers XTest when a display
                // exists.
                if environment.has_display {
                    warnings.push(format!(
                        "uinput could not be started ({error}); falling back to XTest, \
                         which only reaches X11/XWayland clients"
                    ));
                    match factory.x11() {
                        Ok(backend) => {
                            kind = BackendKind::X11;
                            backend
                        }
                        Err(x11_error) => {
                            warnings.push(format!(
                                "X11 is unavailable too ({x11_error}); using the fake backend"
                            ));
                            kind = BackendKind::Fake;
                            Arc::new(FakeBackend::new())
                        }
                    }
                } else {
                    warnings.push(format!(
                        "uinput could not be started ({error}); no $DISPLAY, \
                         using the fake backend"
                    ));
                    kind = BackendKind::Fake;
                    Arc::new(FakeBackend::new())
                }
            }
            Err(error) => return Err(error),
        },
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

#[cfg(target_os = "linux")]
fn start_uinput(layout: &str) -> Result<Arc<dyn InputBackend>, InputError> {
    crate::input::wayland::connect_uinput(layout)
        .map(|backend| Arc::new(backend) as Arc<dyn InputBackend>)
}

#[cfg(not(target_os = "linux"))]
fn start_uinput(_layout: &str) -> Result<Arc<dyn InputBackend>, InputError> {
    Err(InputError::new(
        "uinput is only available in a Linux build of the Host",
    ))
}

#[cfg(target_os = "linux")]
fn probe_uinput() -> UinputAccess {
    crate::input::wayland::probe_uinput()
}

#[cfg(not(target_os = "linux"))]
fn probe_uinput() -> UinputAccess {
    UinputAccess::Missing
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct StubFactory {
        x11_ok: bool,
        uinput_ok: bool,
        windows_ok: bool,
        calls: Mutex<Vec<&'static str>>,
    }

    impl StubFactory {
        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl BackendFactory for StubFactory {
        fn x11(&self) -> Result<Arc<dyn InputBackend>, InputError> {
            self.calls.lock().unwrap().push("x11");
            if self.x11_ok {
                Ok(Arc::new(FakeBackend::new()))
            } else {
                Err(InputError::new("simulated X11 failure"))
            }
        }

        fn windows(&self) -> Result<Arc<dyn InputBackend>, InputError> {
            self.calls.lock().unwrap().push("windows");
            if self.windows_ok {
                Ok(Arc::new(FakeBackend::new()))
            } else {
                Err(InputError::new("simulated Windows failure"))
            }
        }

        fn uinput(&self, _layout: &str) -> Result<Arc<dyn InputBackend>, InputError> {
            self.calls.lock().unwrap().push("uinput");
            if self.uinput_ok {
                Ok(Arc::new(FakeBackend::new()))
            } else {
                Err(InputError::new("simulated uinput create failure"))
            }
        }
    }

    fn environment(session: SessionType, has_display: bool, uinput: UinputAccess) -> Environment {
        Environment {
            platform: Platform::Linux,
            session,
            has_display,
            uinput,
        }
    }

    fn windows_environment() -> Environment {
        Environment {
            platform: Platform::Windows,
            session: SessionType::Unknown,
            has_display: false,
            uinput: UinputAccess::Missing,
        }
    }

    #[test]
    fn wayland_detection_accepts_the_socket_or_the_session_type() {
        assert_eq!(
            session_from(Some("wayland-0"), None, Some(":0")),
            SessionType::Wayland
        );
        assert_eq!(
            session_from(None, Some("wayland"), Some(":0")),
            SessionType::Wayland
        );
        assert_eq!(
            session_from(None, Some("WAYLAND"), None),
            SessionType::Wayland
        );
    }

    #[test]
    fn empty_wayland_values_fall_through_to_x11_or_unknown() {
        assert_eq!(
            session_from(Some(""), Some("x11"), Some(":0")),
            SessionType::X11
        );
        assert_eq!(session_from(Some(""), None, Some(":0")), SessionType::X11);
        assert_eq!(session_from(None, None, None), SessionType::Unknown);
    }

    #[test]
    fn auto_uses_send_input_on_windows() {
        assert_eq!(
            resolve(BackendChoice::Auto, &windows_environment()).unwrap(),
            BackendKind::Windows
        );
    }

    #[test]
    fn auto_uses_xtest_on_linux_x11() {
        let env = environment(SessionType::X11, true, UinputAccess::Usable);
        assert_eq!(
            resolve(BackendChoice::Auto, &env).unwrap(),
            BackendKind::X11,
            "uinput must not take over an X11 session"
        );
    }

    #[test]
    fn auto_prefers_uinput_on_wayland_even_with_xwayland_present() {
        let env = environment(SessionType::Wayland, true, UinputAccess::Usable);
        let decision = decide(BackendChoice::Auto, &env).unwrap();
        assert_eq!(decision.kind, BackendKind::Uinput);
        assert!(decision.warnings.is_empty());
    }

    #[test]
    fn auto_falls_back_to_xtest_on_wayland_without_uinput_permission() {
        let env = environment(SessionType::Wayland, true, UinputAccess::PermissionDenied);
        let decision = decide(BackendChoice::Auto, &env).unwrap();
        assert_eq!(decision.kind, BackendKind::X11);
        let warning = decision.warnings.join(" ");
        assert!(warning.contains("permission denied"), "{warning}");
        assert!(warning.contains("wandpad setup"), "{warning}");
        assert!(warning.contains("X11/XWayland"), "{warning}");
    }

    #[test]
    fn a_usable_probe_whose_device_creation_fails_falls_back_to_x11() {
        let env = environment(SessionType::Wayland, true, UinputAccess::Usable);
        let factory = StubFactory {
            x11_ok: true,
            uinput_ok: false,
            ..StubFactory::default()
        };

        let selection =
            choose_with(BackendChoice::Auto, "us", &env, &factory).expect("choose a backend");

        assert_eq!(selection.kind, BackendKind::X11);
        assert_eq!(factory.calls(), vec!["uinput", "x11"]);
        let warning = selection.warnings.join(" ");
        assert!(warning.contains("could not be started"), "{warning}");
        assert!(warning.contains("X11/XWayland"), "{warning}");
    }

    #[test]
    fn a_usable_probe_whose_device_creation_fails_without_a_display_uses_fake() {
        let env = environment(SessionType::Wayland, false, UinputAccess::Usable);
        let factory = StubFactory {
            x11_ok: true,
            uinput_ok: false,
            ..StubFactory::default()
        };

        let selection =
            choose_with(BackendChoice::Auto, "us", &env, &factory).expect("choose a backend");

        assert_eq!(selection.kind, BackendKind::Fake);
        assert_eq!(factory.calls(), vec!["uinput"], "X11 needs a display");
        let warning = selection.warnings.join(" ");
        assert!(warning.contains("no $DISPLAY"), "{warning}");
    }

    #[test]
    fn a_create_failure_after_a_usable_probe_also_falls_back_when_x11_fails() {
        let env = environment(SessionType::Wayland, true, UinputAccess::Usable);
        let factory = StubFactory {
            x11_ok: false,
            uinput_ok: false,
            ..StubFactory::default()
        };

        let selection =
            choose_with(BackendChoice::Auto, "us", &env, &factory).expect("choose a backend");

        assert_eq!(selection.kind, BackendKind::Fake);
        let warning = selection.warnings.join(" ");
        assert!(warning.contains("X11 is unavailable too"), "{warning}");
        assert!(warning.contains("simulated X11 failure"), "{warning}");
    }

    #[test]
    fn explicit_uinput_still_refuses_to_fall_back_on_create_failure() {
        let env = environment(SessionType::Wayland, true, UinputAccess::Usable);
        let factory = StubFactory {
            x11_ok: true,
            uinput_ok: false,
            ..StubFactory::default()
        };

        let error = choose_with(BackendChoice::Uinput, "us", &env, &factory)
            .expect_err("an explicit choice never downgrades");
        assert!(
            error
                .to_string()
                .contains("simulated uinput create failure")
        );
        assert_eq!(factory.calls(), vec!["uinput"]);
    }

    #[test]
    fn auto_falls_back_to_fake_on_wayland_without_a_display() {
        let env = environment(SessionType::Wayland, false, UinputAccess::Missing);
        let decision = decide(BackendChoice::Auto, &env).unwrap();
        assert_eq!(decision.kind, BackendKind::Fake);
        let warning = decision.warnings.join(" ");
        assert!(warning.contains("missing /dev/uinput"), "{warning}");
        assert!(warning.contains("wandpad setup"), "{warning}");
    }

    #[test]
    fn auto_falls_back_to_fake_without_a_display() {
        let env = environment(SessionType::Unknown, false, UinputAccess::Missing);
        let decision = decide(BackendChoice::Auto, &env).unwrap();
        assert_eq!(decision.kind, BackendKind::Fake);
        assert!(decision.warnings.join(" ").contains("$DISPLAY"));
    }

    #[test]
    fn auto_on_other_platforms_is_fake() {
        let env = Environment {
            platform: Platform::Other,
            session: SessionType::Unknown,
            has_display: true,
            uinput: UinputAccess::Missing,
        };
        assert_eq!(
            resolve(BackendChoice::Auto, &env).unwrap(),
            BackendKind::Fake
        );
    }

    #[test]
    fn the_fake_override_works_everywhere() {
        for platform in [Platform::Windows, Platform::Linux, Platform::Other] {
            let env = Environment {
                platform,
                session: SessionType::Wayland,
                has_display: true,
                uinput: UinputAccess::Usable,
            };
            assert_eq!(
                resolve(BackendChoice::Fake, &env).unwrap(),
                BackendKind::Fake
            );
        }
    }

    #[test]
    fn explicit_x11_is_linux_only_and_warns_on_wayland() {
        let env = environment(SessionType::Unknown, false, UinputAccess::Missing);
        assert_eq!(
            resolve(BackendChoice::X11, &env).unwrap(),
            BackendKind::X11,
            "the explicit override still lets the constructor report a missing display"
        );

        let wayland = environment(SessionType::Wayland, true, UinputAccess::Usable);
        let decision = decide(BackendChoice::X11, &wayland).unwrap();
        assert_eq!(decision.kind, BackendKind::X11);
        assert!(decision.warnings.join(" ").contains("Wayland"));
        assert!(resolve(BackendChoice::X11, &windows_environment()).is_err());
    }

    #[test]
    fn explicit_windows_is_windows_only() {
        assert_eq!(
            resolve(BackendChoice::Windows, &windows_environment()).unwrap(),
            BackendKind::Windows
        );
        let env = environment(SessionType::X11, true, UinputAccess::Usable);
        assert!(resolve(BackendChoice::Windows, &env).is_err());
    }

    #[test]
    fn explicit_uinput_is_linux_only_and_never_falls_back() {
        let env = environment(SessionType::Wayland, true, UinputAccess::PermissionDenied);
        assert_eq!(
            resolve(BackendChoice::Uinput, &env).unwrap(),
            BackendKind::Uinput,
            "the constructor is responsible for the EACCES message"
        );
        assert!(resolve(BackendChoice::Uinput, &windows_environment()).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn the_non_windows_stub_returns_an_error_instead_of_panicking() {
        assert!(start_windows().is_err());
    }
}
