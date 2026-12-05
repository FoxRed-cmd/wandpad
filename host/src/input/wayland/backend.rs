//! The platform-independent part of the Wayland **Input backend**.
//!
//! [`UinputBackend`] accumulates fractional deltas, validates text and turns
//! each **Command** into encoded evdev batches. An [`EventSink`] writes those
//! batches to real virtual devices (see [`super::uinput`]) or records them in
//! tests. Keeping the sink behind a trait is what lets send failures and the
//! exact emitted event stream be tested without `/dev/uinput`.

use std::io;
use std::sync::Mutex;

use crate::proto::{MediaAction, MouseButton};

use super::encoding::{self, Device, Encoded};
use crate::input::{Capabilities, InputBackend, InputError, InputResult, MAX_NOTCHES, take_whole};

/// A writer for encoded events, one virtual device at a time.
pub trait EventSink: Send {
    fn emit(&mut self, device: Device, events: &[encoding::EncodedEvent]) -> io::Result<()>;
}

struct State<S> {
    sink: S,
    motion: [f64; 2],
    scroll: [f64; 2],
}

/// uinput **Input backend** logic over an [`EventSink`].
pub struct UinputBackend<S> {
    state: Mutex<State<S>>,
    layout: String,
}

impl<S: EventSink> UinputBackend<S> {
    /// Build the backend around a sink. `layout` is the configured Host layout
    /// used by the `text` Command.
    pub fn with_sink(sink: S, layout: &str) -> Self {
        Self {
            state: Mutex::new(State {
                sink,
                motion: [0.0; 2],
                scroll: [0.0; 2],
            }),
            layout: layout.to_owned(),
        }
    }

    fn send(&self, encoded: Encoded) -> InputResult {
        if encoded.events.is_empty() {
            return Ok(());
        }
        let mut state = self.state.lock().expect("uinput backend lock");
        state
            .sink
            .emit(encoded.device, &encoded.events)
            .map_err(write_error)
    }
}

fn write_error(error: io::Error) -> InputError {
    if error.kind() == io::ErrorKind::PermissionDenied {
        // The device existed when the backend started, so this means access
        // was revoked or changed while the Host was running.
        return InputError::new(format!(
            "the virtual input device rejected an event: {error}. \
             Permissions changed while Wandpad was running; {}",
            super::REMEDIATION
        ));
    }
    InputError::new(format!(
        "the virtual input device rejected an event: {error}"
    ))
}

impl<S: EventSink + 'static> InputBackend for UinputBackend<S> {
    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
    }

    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult {
        let (x, y) = {
            let mut state = self.state.lock().expect("uinput backend lock");
            (
                take_whole(&mut state.motion[0], dx, i32::MAX),
                take_whole(&mut state.motion[1], dy, i32::MAX),
            )
        };
        self.send(encoding::motion(x, y))
    }

    fn button(&self, button: MouseButton, down: bool) -> InputResult {
        self.send(encoding::button(button, down))
    }

    fn scroll(&self, dx: f64, dy: f64, _finish: bool) -> InputResult {
        let (vertical, horizontal) = {
            let mut state = self.state.lock().expect("uinput backend lock");
            (
                take_whole(&mut state.scroll[1], dy, MAX_NOTCHES),
                take_whole(&mut state.scroll[0], dx, MAX_NOTCHES),
            )
        };
        self.send(encoding::wheel(vertical, horizontal))
    }

    fn key(&self, code: u32, down: bool) -> InputResult {
        let encoded = encoding::key_event(code, down).map_err(InputError::new)?;
        self.send(encoded)
    }

    fn text(&self, text: &str) -> InputResult {
        // The portal is chosen by the injection worker, which serializes it
        // with every other Command. This path is always the configured layout:
        // it is the fallback and the no-grant route.
        let layout = encoding::layout(&self.layout).map_err(InputError::new)?;
        let encoded =
            encoding::text(text, layout).map_err(|error| InputError::new(error.to_string()))?;
        let pressed_shift = encoded.events.iter().any(|event| {
            event.event_type == encoding::EV_KEY
                && event.code == encoding::KEY_LEFTSHIFT
                && event.value == 1
        });
        match self.send(encoded) {
            Ok(()) => Ok(()),
            Err(error) => {
                // A write can fail after the Shift-down event reached the
                // device. Release it explicitly so the user's desktop does not
                // keep Shift held. The original error is what matters; a
                // failed release is already part of that failure.
                if pressed_shift {
                    let _ = self.send(encoding::modifier_release());
                }
                Err(error)
            }
        }
    }

    fn media(&self, action: MediaAction) -> InputResult {
        self.send(encoding::media(action))
    }
}

/// Map an error from opening or building the virtual devices to the exact
/// user-facing remediation.
///
/// Only the Linux device writer calls this; the function and its tests stay
/// available on other targets so the mapping is checked everywhere.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn device_error(context: &str, error: &io::Error) -> InputError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => InputError::new(format!(
            "{context}: permission denied. {}",
            super::REMEDIATION
        )),
        io::ErrorKind::NotFound => InputError::new(format!(
            "{context}: the device does not exist. Load the module with \
             `sudo modprobe uinput` or run `wandpad setup`, then try again. {}",
            super::REMEDIATION
        )),
        _ => InputError::new(format!("{context}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex};

    use crate::proto::{MediaAction, MouseButton};

    use super::super::encoding::{self, Device};
    use super::*;
    use crate::input::Command;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Batch {
        device: Device,
        events: Vec<encoding::EncodedEvent>,
    }

    #[derive(Clone, Default)]
    struct RecordingSink {
        batches: Arc<Mutex<Vec<Batch>>>,
        fail: Arc<Mutex<Option<io::ErrorKind>>>,
    }

    impl RecordingSink {
        fn batches(&self) -> Vec<Batch> {
            self.batches.lock().unwrap().clone()
        }

        fn fail_next_with(&self, kind: io::ErrorKind) {
            *self.fail.lock().unwrap() = Some(kind);
        }
    }

    impl EventSink for RecordingSink {
        fn emit(&mut self, device: Device, events: &[encoding::EncodedEvent]) -> io::Result<()> {
            if let Some(kind) = self.fail.lock().unwrap().take() {
                return Err(io::Error::from(kind));
            }
            self.batches.lock().unwrap().push(Batch {
                device,
                events: events.to_vec(),
            });
            Ok(())
        }
    }

    fn backend() -> UinputBackend<RecordingSink> {
        UinputBackend::with_sink(RecordingSink::default(), "us")
    }

    #[test]
    fn reports_every_capability_truthfully() {
        let capabilities = backend().capabilities();
        assert!(capabilities.mouse);
        assert!(capabilities.keyboard);
        // Media keys are real uinput consumer-control events, not a stub.
        assert!(capabilities.media);
    }

    #[test]
    fn fractional_motion_keeps_its_remainder_across_calls() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };

        backend.move_pointer(0.4, 0.0).unwrap();
        assert!(sink.batches().is_empty());
        backend.move_pointer(0.4, 0.0).unwrap();
        assert!(sink.batches().is_empty());
        backend.move_pointer(0.4, 0.0).unwrap();
        assert_eq!(
            sink.batches(),
            vec![Batch {
                device: Device::Pointer,
                events: vec![encoding::EncodedEvent {
                    event_type: encoding::EV_REL,
                    code: encoding::REL_X,
                    value: 1
                }]
            }]
        );
    }

    #[test]
    fn each_command_reaches_the_matching_virtual_device() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };

        backend.move_pointer(2.0, -1.0).unwrap();
        backend.button(MouseButton::Left, true).unwrap();
        backend.scroll(0.0, 1.0, false).unwrap();
        backend.key(30, true).unwrap();
        backend.media(MediaAction::PlayPause).unwrap();

        let batches = sink.batches();
        assert_eq!(batches.len(), 5);
        assert!(batches.iter().all(|batch| !batch.events.is_empty()));
        assert_eq!(batches[0].device, Device::Pointer);
        assert_eq!(batches[1].device, Device::Pointer);
        assert_eq!(batches[2].device, Device::Pointer);
        assert_eq!(batches[3].device, Device::Keyboard);
        assert_eq!(batches[4].device, Device::Media);
    }

    #[test]
    fn a_zero_move_or_scroll_emits_no_event() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };

        backend.move_pointer(0.0, 0.0).unwrap();
        backend.scroll(0.0, 0.0, false).unwrap();
        assert!(sink.batches().is_empty());
    }

    #[test]
    fn an_unsupported_key_is_an_error_and_emits_nothing() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };

        for code in [
            0,
            u32::from(encoding::KEY_MAX) + 1,
            u32::from(u16::MAX),
            u32::from(encoding::BTN_LEFT),
        ] {
            let error = backend.key(code, true).expect_err("unsupported key");
            assert!(error.to_string().contains("not a keyboard key"), "{code}");
        }
        assert!(sink.batches().is_empty());
    }

    #[test]
    fn a_failed_shifted_text_batch_releases_shift() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };
        sink.fail_next_with(io::ErrorKind::BrokenPipe);

        assert!(backend.text("A").is_err());

        let batches = sink.batches();
        assert_eq!(batches.len(), 1, "the release is the only accepted batch");
        assert_eq!(batches[0].device, Device::Keyboard);
        assert_eq!(
            batches[0].events,
            vec![encoding::EncodedEvent {
                event_type: encoding::EV_KEY,
                code: encoding::KEY_LEFTSHIFT,
                value: 0,
            }]
        );
    }

    #[test]
    fn an_unshifted_text_failure_has_no_modifier_to_release() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };
        sink.fail_next_with(io::ErrorKind::BrokenPipe);

        assert!(backend.text("a").is_err());
        assert!(sink.batches().is_empty(), "nothing was pressed");
    }

    #[test]
    fn a_runtime_permission_denial_surfaces_the_setup_remediation() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };
        sink.fail_next_with(io::ErrorKind::PermissionDenied);

        let error = backend.move_pointer(1.0, 0.0).unwrap_err().to_string();
        assert!(error.contains("permission denied"), "{error}");
        assert!(error.contains("wandpad setup"), "{error}");
        assert!(error.contains("log out"), "{error}");
    }

    #[test]
    fn a_send_failure_is_reported_instead_of_panicking() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };
        sink.fail_next_with(io::ErrorKind::BrokenPipe);

        let error = backend.move_pointer(1.0, 1.0).unwrap_err();
        assert!(error.to_string().contains("virtual input device"));
        assert!(error.to_string().contains("broken pipe"));
    }

    #[test]
    fn text_uses_the_configured_layout_and_reports_its_limit() {
        let backend = UinputBackend::with_sink(RecordingSink::default(), "ru");
        let error = backend.text("hello").unwrap_err();
        assert!(error.to_string().contains("only the `us` layout"));
        assert!(error.to_string().contains("#14/#15"));
    }

    #[test]
    fn unsupported_unicode_is_a_visible_error() {
        let backend = backend();
        let sink = {
            let state = backend.state.lock().unwrap();
            state.sink.clone()
        };

        let error = backend.text("ok 🎉").unwrap_err();
        assert!(error.to_string().contains("full Unicode"));
        assert!(
            sink.batches().is_empty(),
            "nothing is typed when validation fails"
        );
    }

    #[test]
    fn every_command_variant_is_claimed_by_the_backend() {
        // The Session hands these to `apply`; the uinput backend must not
        // return an "unsupported capability" error for any of them.
        let backend = backend();
        for command in [
            Command::Move { dx: 1.0, dy: 0.0 },
            Command::Button {
                button: MouseButton::Left,
                down: true,
            },
            Command::Scroll {
                dx: 0.0,
                dy: 1.0,
                finish: false,
            },
            Command::Key {
                code: 30,
                down: true,
            },
            Command::Text {
                text: "ok".to_owned(),
            },
            Command::Media {
                action: MediaAction::Mute,
            },
        ] {
            assert!(
                crate::input::apply(&backend, &command).is_ok(),
                "{command:?} must be realized"
            );
        }
    }

    #[test]
    fn permission_errors_carry_the_setup_remediation() {
        let error = device_error(
            "cannot open /dev/uinput",
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        let text = error.to_string();
        assert!(text.contains("permission denied"), "{text}");
        assert!(text.contains("wandpad setup"), "{text}");
        assert!(text.contains("log out"), "{text}");
    }

    #[test]
    fn a_missing_device_points_at_the_module_and_setup() {
        let error = device_error(
            "cannot create a virtual device",
            &io::Error::from(io::ErrorKind::NotFound),
        );
        let text = error.to_string();
        assert!(text.contains("modprobe uinput"), "{text}");
        assert!(text.contains("wandpad setup"), "{text}");
    }
}
