//! The real `/dev/uinput` writer.
//!
//! Creates three virtual devices — a relative pointer, a full keyboard and a
//! consumer-control (media) device — and writes encoded event batches to the
//! matching one. No root daemon and no IPC: an ordinary user-session process
//! that can open `/dev/uinput` owns the devices for as long as the Host runs.
//! Dropping the backend closes the uinput file descriptors, which makes the
//! kernel remove the devices.

use std::fs::OpenOptions;
use std::io;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, BusType, InputEvent, InputId, KeyCode, PropType, RelativeAxisCode};

use super::UinputAccess;
use super::backend::{UinputBackend, device_error};
use super::encoding::{self, Device};

const UINPUT_PATH: &str = "/dev/uinput";
const VENDOR: u16 = 0x1209;
const PRODUCT_POINTER: u16 = 0x0001;
const PRODUCT_KEYBOARD: u16 = 0x0002;
const PRODUCT_MEDIA: u16 = 0x0003;

/// A backend over the real virtual devices.
pub type RealUinputBackend = UinputBackend<UinputSink>;

/// One virtual device per event category.
pub struct UinputSink {
    pointer: VirtualDevice,
    keyboard: VirtualDevice,
    media: VirtualDevice,
}

impl UinputSink {
    fn create() -> Result<Self, crate::input::InputError> {
        let pointer = build_pointer().map_err(|error| {
            device_error(
                &format!("cannot create the Wandpad pointer device ({UINPUT_PATH})"),
                &error,
            )
        })?;
        let keyboard = build_keyboard().map_err(|error| {
            device_error(
                &format!("cannot create the Wandpad keyboard device ({UINPUT_PATH})"),
                &error,
            )
        })?;
        let media = build_media().map_err(|error| {
            device_error(
                &format!("cannot create the Wandpad media device ({UINPUT_PATH})"),
                &error,
            )
        })?;
        Ok(Self {
            pointer,
            keyboard,
            media,
        })
    }
}

impl super::backend::EventSink for UinputSink {
    fn emit(&mut self, device: Device, events: &[encoding::EncodedEvent]) -> io::Result<()> {
        let target = match device {
            Device::Pointer => &mut self.pointer,
            Device::Keyboard => &mut self.keyboard,
            Device::Media => &mut self.media,
        };
        let native: Vec<InputEvent> = events
            .iter()
            .map(|event| InputEvent::new(event.event_type, event.code, event.value))
            .collect();
        target.emit(&native)
    }
}

/// Create the uinput pointer, keyboard and consumer-control devices.
///
/// The configured Host layout is used by the `text` Command.
pub fn connect(layout: &str) -> Result<RealUinputBackend, crate::input::InputError> {
    let sink = UinputSink::create()?;
    Ok(UinputBackend::with_sink(sink, layout))
}

/// Check whether `/dev/uinput` can be opened for writing without creating a
/// device. Used by Auto selection to choose uinput over XTest.
pub fn probe_uinput() -> UinputAccess {
    match OpenOptions::new().write(true).open(UINPUT_PATH) {
        Ok(_) => UinputAccess::Usable,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            UinputAccess::PermissionDenied
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => UinputAccess::Missing,
        Err(error) => UinputAccess::Unavailable(error.to_string()),
    }
}

fn device_id(product: u16) -> InputId {
    InputId::new(BusType::BUS_VIRTUAL, VENDOR, product, 1)
}

fn build_pointer() -> io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::new(encoding::BTN_LEFT));
    keys.insert(KeyCode::new(encoding::BTN_RIGHT));
    keys.insert(KeyCode::new(encoding::BTN_MIDDLE));

    let mut axes = AttributeSet::<RelativeAxisCode>::new();
    for code in [
        encoding::REL_X,
        encoding::REL_Y,
        encoding::REL_WHEEL,
        encoding::REL_HWHEEL,
    ] {
        axes.insert(RelativeAxisCode(code));
    }

    let mut properties = AttributeSet::<PropType>::new();
    properties.insert(PropType::POINTER);

    VirtualDevice::builder()?
        .name("Wandpad pointer")
        .input_id(device_id(PRODUCT_POINTER))
        .with_keys(&keys)?
        .with_relative_axes(&axes)?
        .with_properties(&properties)?
        .build()
}

fn keyboard_keys() -> AttributeSet<KeyCode> {
    let mut keys = AttributeSet::<KeyCode>::new();
    // Declare exactly the range the validator accepts: every keyboard key up
    // to KEY_MAX, except the BTN_* pointer/gamepad block. The wire protocol
    // sends evdev codes, so a Client's shortcuts need no per-key list here.
    for code in 1..=encoding::KEY_MAX {
        if encoding::is_keyboard_code(code) {
            keys.insert(KeyCode::new(code));
        }
    }
    keys
}

fn build_keyboard() -> io::Result<VirtualDevice> {
    let keys = keyboard_keys();
    VirtualDevice::builder()?
        .name("Wandpad keyboard")
        .input_id(device_id(PRODUCT_KEYBOARD))
        .with_keys(&keys)?
        .build()
}

fn build_media() -> io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<KeyCode>::new();
    for code in [
        encoding::KEY_MUTE,
        encoding::KEY_VOLUMEDOWN,
        encoding::KEY_VOLUMEUP,
        encoding::KEY_NEXTSONG,
        encoding::KEY_PLAYPAUSE,
        encoding::KEY_PREVIOUSSONG,
    ] {
        keys.insert(KeyCode::new(code));
    }
    VirtualDevice::builder()?
        .name("Wandpad media keys")
        .input_id(device_id(PRODUCT_MEDIA))
        .with_keys(&keys)?
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InputBackend;

    /// Names of Wandpad devices currently visible in the kernel's sysfs tree.
    fn sysfs_wandpad_devices() -> Vec<String> {
        let mut names = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/sys/devices/virtual/input") {
            for entry in entries.flatten() {
                let name = std::fs::read_to_string(entry.path().join("name"));
                if let Ok(name) = name {
                    let name = name.trim();
                    if name.starts_with("Wandpad ") {
                        names.push(name.to_owned());
                    }
                }
            }
        }
        names.sort();
        names
    }

    #[test]
    fn the_declared_keyboard_keys_are_exactly_the_validated_range() {
        let keys = keyboard_keys();
        assert!(keys.iter().any(|key| key == KeyCode::KEY_A));
        assert!(!keys.iter().any(|key| key == KeyCode::BTN_LEFT));
        assert!(
            keys.iter().all(|key| encoding::is_keyboard_code(key.0)),
            "declaration must match the wire validator"
        );
    }

    #[test]
    fn the_probe_reports_a_state_without_panicking() {
        // This machine may or may not allow /dev/uinput; either answer is a
        // valid detection result.
        let _ = probe_uinput();
    }

    #[test]
    fn the_remediation_names_the_setup_command_and_the_relogin() {
        let text = crate::input::wayland::REMEDIATION;
        assert!(text.contains("wandpad setup"));
        assert!(text.contains("log out"));
        assert!(text.contains("/dev/uinput"));
    }

    #[test]
    #[ignore = "creates and removes real virtual devices; run manually with --ignored"]
    fn creates_and_removes_the_virtual_devices_and_moves_the_pointer() {
        let before = sysfs_wandpad_devices();
        let backend = connect("us").expect("create the virtual uinput devices");
        assert!(backend.capabilities().mouse);
        assert!(backend.capabilities().keyboard);
        assert!(backend.capabilities().media);

        let during = sysfs_wandpad_devices();
        for expected in ["Wandpad pointer", "Wandpad keyboard", "Wandpad media keys"] {
            assert!(
                during.iter().any(|name| name == expected),
                "sysfs did not show {expected}: {during:?}"
            );
        }

        // The two relative moves cancel out, leaving the pointer where it was.
        backend.move_pointer(3.0, 0.0).expect("move right");
        backend.move_pointer(-3.0, 0.0).expect("move back");
        drop(backend);

        assert_eq!(
            sysfs_wandpad_devices(),
            before,
            "dropping the backend must remove its devices"
        );
    }
}
