//! X11 **Input backend** through the XTEST extension.
//!
//! Thin adapter: connection setup, capability reporting and the mechanical
//! conversion of fractional Commands into X11 requests. On a Wayland session
//! XTest only reaches X11/XWayland clients; native Wayland injection is the
//! uinput backend (#13).

use std::collections::HashMap;
use std::sync::Mutex;

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::proto::{MediaAction, MouseButton};
use crate::text::keysym::{XK_BACKSPACE, XK_RETURN, XK_TAB};

use super::keymap;
use super::unicode::{self, ControlKey, X11TextEvent};
use super::wheel::x11_scroll;
use super::{Capabilities, InputBackend, InputError, InputResult, MAX_NOTCHES, take_whole};

/// XTest motion `detail` value for relative coordinates.
const RELATIVE: u8 = 1;

/// The keymap view of one server, used for capability checks and media
/// keycode lookup.
#[derive(Debug)]
struct Keymap {
    keysyms: Vec<u32>,
    per_keycode: u8,
    first_keycode: u8,
    max_keycode: u8,
}

impl Keymap {
    /// Whether every key this backend can send is actually mapped.
    fn keyboard_usable(&self) -> bool {
        keymap::x11_keyboard_usable(
            &self.keysyms,
            self.per_keycode,
            self.first_keycode,
            self.max_keycode,
        )
    }

    fn keycode_for(&self, keysym: u32) -> Option<u8> {
        keymap::find_keysym_keycode(&self.keysyms, self.per_keycode, self.first_keycode, keysym)
    }
}

/// Capabilities are what the backend can really deliver, not what the trait
/// could in principle deliver. Mouse/scroll always work through XTest; the
/// keyboard needs a usable keymap, media needs at least one XF86 mapping.
fn capabilities_for(keymap: Option<&Keymap>, media_keys: usize) -> Capabilities {
    Capabilities {
        mouse: true,
        keyboard: keymap.is_some_and(Keymap::keyboard_usable),
        media: media_keys > 0,
    }
}

/// The XTest backend for one X11 display.
#[derive(Debug)]
pub struct X11Backend {
    connection: RustConnection,
    root: xproto::Window,
    motion: Mutex<[f64; 2]>,
    scroll: Mutex<[f64; 2]>,
    /// XF86 keysym → keycode for the media Commands the current keymap maps.
    media: HashMap<u32, u8>,
    /// The keymap read at startup, used to find the Return/Tab/Backspace
    /// keycodes that text and the key Commands already send.
    keymap: Option<Keymap>,
    /// Serializes remap/press/restore so a caller cannot see or rely on a
    /// half-restored mapping.
    text: Mutex<()>,
    capabilities: Capabilities,
}

impl X11Backend {
    /// Connect to `$DISPLAY` and check that XTEST is available.
    ///
    /// Mouse and scroll keep working when the keyboard mapping cannot be read
    /// or does not cover the keys Wandpad sends: the Session only loses the
    /// capabilities it cannot honour.
    pub fn new() -> Result<Self, InputError> {
        let (connection, screen_num) = x11rb::connect(None).map_err(|error| {
            InputError::new(format!("cannot connect to the X11 display: {error}"))
        })?;

        if connection
            .extension_information(xtest::X11_EXTENSION_NAME)
            .map_err(|error| InputError::new(format!("cannot query the XTEST extension: {error}")))?
            .is_none()
        {
            return Err(InputError::new(
                "the X server does not provide the XTEST extension",
            ));
        }
        let root = connection.setup().roots[screen_num].root;

        // Media keys are ordinary X keycodes, but the keymap decides which
        // one carries each XF86 keysym. Resolve them once; an action the
        // layout does not map fails with a clear error in `media`.
        let setup = connection.setup();
        let first_keycode = setup.min_keycode;
        let max_keycode = setup.max_keycode;
        let keycode_count = max_keycode.saturating_sub(first_keycode) + 1;
        let keymap = match connection.get_keyboard_mapping(first_keycode, keycode_count) {
            Ok(cookie) => match cookie.reply() {
                Ok(mapping) => Some(Keymap {
                    keysyms: mapping.keysyms,
                    per_keycode: mapping.keysyms_per_keycode,
                    first_keycode,
                    max_keycode,
                }),
                Err(error) => {
                    eprintln!(
                        "wandpad: cannot read the X11 keyboard mapping ({error}); \
                         keyboard and media injection are disabled, mouse and scroll remain"
                    );
                    None
                }
            },
            Err(error) => {
                eprintln!(
                    "wandpad: cannot request the X11 keyboard mapping ({error}); \
                     keyboard and media injection are disabled, mouse and scroll remain"
                );
                None
            }
        };

        let mut media = HashMap::new();
        if let Some(keymap) = &keymap {
            for action in [
                MediaAction::PlayPause,
                MediaAction::Next,
                MediaAction::Prev,
                MediaAction::VolumeUp,
                MediaAction::VolumeDown,
                MediaAction::Mute,
            ] {
                let keysym = keymap::x11_media_keysym(action);
                if let Some(keycode) = keymap.keycode_for(keysym) {
                    media.insert(keysym, keycode);
                }
            }
        }
        let capabilities = capabilities_for(keymap.as_ref(), media.len());

        Ok(Self {
            connection,
            root,
            motion: Mutex::new([0.0; 2]),
            scroll: Mutex::new([0.0; 2]),
            media,
            keymap,
            text: Mutex::new(()),
            capabilities,
        })
    }

    /// Read the server's full keyboard mapping as it is right now.
    fn current_mapping(&self) -> Result<(Vec<u32>, u8, u8, u8), InputError> {
        let setup = self.connection.setup();
        let first = setup.min_keycode;
        let max = setup.max_keycode;
        let count = max.saturating_sub(first).saturating_add(1);
        let reply = self
            .connection
            .get_keyboard_mapping(first, count)
            .map_err(|error| InputError::new(format!("cannot request the X11 keymap: {error}")))?
            .reply()
            .map_err(|error| InputError::new(format!("cannot read the X11 keymap: {error}")))?;
        Ok((reply.keysyms, reply.keysyms_per_keycode, first, max))
    }

    /// Replace one keycode's keysyms and wait until the server applied it.
    fn set_keycode_mapping(&self, keycode: u8, per_keycode: u8, keysyms: &[u32]) -> InputResult {
        self.connection
            .change_keyboard_mapping(1, keycode, per_keycode, keysyms)
            .map_err(|error| {
                InputError::new(format!("cannot change the X11 keyboard mapping: {error}"))
            })?
            .check()
            .map_err(|error| {
                InputError::new(format!(
                    "the X11 server rejected the keyboard remap: {error}"
                ))
            })
    }

    /// The already mapped keycode for a control key.
    fn control_keycode(&self, control: ControlKey) -> Result<u8, InputError> {
        let keysym = match control {
            ControlKey::Return => XK_RETURN,
            ControlKey::Tab => XK_TAB,
            ControlKey::Backspace => XK_BACKSPACE,
        };
        self.keymap
            .as_ref()
            .and_then(|keymap| keymap.keycode_for(keysym))
            .ok_or_else(|| {
                InputError::new(format!(
                    "the X11 keymap does not map a keycode for {control:?}; \
                     add it to the layout or type it with another backend"
                ))
            })
    }

    fn press_keycode(&self, keycode: u8) -> InputResult {
        self.fake(xproto::KEY_PRESS_EVENT, keycode, 0, 0)?;
        self.fake(xproto::KEY_RELEASE_EVENT, keycode, 0, 0)
    }

    /// Type through one spare keycode, restoring its mapping whatever happens.
    fn type_text(&self, text: &str) -> InputResult {
        if text.is_empty() {
            return Ok(());
        }
        let events = unicode::x11_events(text);
        if events.is_empty() {
            return Ok(());
        }

        let _serialized = self.text.lock().expect("x11 text lock");
        let (keysyms, per_keycode, first_keycode, max_keycode) = self.current_mapping()?;
        let keycode = keymap::find_spare_keycode(&keysyms, per_keycode, first_keycode, max_keycode)
            .ok_or_else(|| {
                InputError::new(
                    "the X11 server has no unused keycode left for Unicode text; \
                 free a keycode or use the uinput backend",
                )
            })?;
        let start = usize::from(keycode - first_keycode) * usize::from(per_keycode);
        let original = keysyms[start..start + usize::from(per_keycode)].to_vec();

        let typed = self.send_text_events(&events, keycode, per_keycode);
        let restored = self.set_keycode_mapping(keycode, per_keycode, &original);
        match (typed, restored) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) => Err(error),
            (Ok(()), Err(restore)) => Err(InputError::new(format!(
                "the X11 keymap could not be restored after typing: {restore}"
            ))),
            (Err(error), Err(restore)) => Err(InputError::new(format!(
                "{error}; the X11 keymap could not be restored afterwards: {restore}"
            ))),
        }
    }

    fn send_text_events(
        &self,
        events: &[X11TextEvent],
        keycode: u8,
        per_keycode: u8,
    ) -> InputResult {
        for event in events {
            match *event {
                X11TextEvent::Control(control) => {
                    self.press_keycode(self.control_keycode(control)?)?;
                }
                X11TextEvent::Keysym(keysym) => {
                    // Set every level to the same keysym: a held Shift or a
                    // latched CapsLock then still produces the character
                    // instead of a different level or NoSymbol.
                    let replacement = vec![keysym; usize::from(per_keycode)];
                    self.set_keycode_mapping(keycode, per_keycode, &replacement)?;
                    self.press_keycode(keycode)?;
                }
            }
        }
        Ok(())
    }

    fn fake(&self, type_: u8, detail: u8, x: i16, y: i16) -> InputResult {
        self.connection
            .xtest_fake_input(type_, detail, 0, self.root, x, y, 0)
            .map_err(|error| InputError::new(format!("XTEST request failed: {error}")))?;
        self.connection
            .flush()
            .map_err(|error| InputError::new(format!("cannot flush the X11 connection: {error}")))
    }

    fn wheel(&self, button: u8, notches: i32) -> InputResult {
        for _ in 0..notches {
            self.fake(xproto::BUTTON_PRESS_EVENT, button, 0, 0)?;
            self.fake(xproto::BUTTON_RELEASE_EVENT, button, 0, 0)?;
        }
        Ok(())
    }
}

impl InputBackend for X11Backend {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn move_pointer(&self, dx: f64, dy: f64) -> InputResult {
        let (x, y) = {
            let mut rest = self.motion.lock().expect("x11 motion accumulator");
            (
                take_whole(&mut rest[0], dx, i16::MAX.into()),
                take_whole(&mut rest[1], dy, i16::MAX.into()),
            )
        };
        if x == 0 && y == 0 {
            return Ok(());
        }
        self.fake(xproto::MOTION_NOTIFY_EVENT, RELATIVE, x as i16, y as i16)
    }

    fn button(&self, button: MouseButton, down: bool) -> InputResult {
        let detail = match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
        };
        let type_ = if down {
            xproto::BUTTON_PRESS_EVENT
        } else {
            xproto::BUTTON_RELEASE_EVENT
        };
        self.fake(type_, detail, 0, 0)
    }

    fn scroll(&self, dx: f64, dy: f64, _finish: bool) -> InputResult {
        let (vertical, horizontal) = {
            let mut rest = self.scroll.lock().expect("x11 scroll accumulator");
            (
                take_whole(&mut rest[1], dy, MAX_NOTCHES),
                take_whole(&mut rest[0], dx, MAX_NOTCHES),
            )
        };

        for event in x11_scroll(vertical, horizontal) {
            self.wheel(event.button, event.notches)?;
        }
        Ok(())
    }

    fn key(&self, code: u32, down: bool) -> InputResult {
        if !self.capabilities.keyboard {
            return Err(InputError::new(
                "the X11 keyboard mapping does not cover Wandpad's keys; \
                 keyboard injection is disabled on this Host",
            ));
        }
        let keycode = keymap::x11_keycode(code).map_err(InputError::new)?;
        let type_ = if down {
            xproto::KEY_PRESS_EVENT
        } else {
            xproto::KEY_RELEASE_EVENT
        };
        self.fake(type_, keycode, 0, 0)
    }

    fn text(&self, text: &str) -> InputResult {
        self.type_text(text)
    }

    fn media(&self, action: MediaAction) -> InputResult {
        let keysym = keymap::x11_media_keysym(action);
        let Some(&keycode) = self.media.get(&keysym) else {
            return Err(InputError::new(format!(
                "the X11 keymap maps no keycode to the {action:?} media keysym; \
                 add the XF86 keysym to the layout or use another backend"
            )));
        };
        self.fake(xproto::KEY_PRESS_EVENT, keycode, 0, 0)?;
        self.fake(xproto::KEY_RELEASE_EVENT, keycode, 0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Manual check against a live display: it moves the pointer, so it is
    /// ignored in CI. The two moves cancel out, leaving the cursor where it
    /// started.
    #[test]
    #[ignore = "needs a live X11 display and moves the pointer"]
    fn connects_and_realizes_relative_motion() {
        let backend = X11Backend::new().expect("connect to the X11 display");
        assert!(backend.capabilities().mouse);
        backend.move_pointer(4.0, 0.0).expect("move right");
        backend.move_pointer(-4.0, 0.0).expect("move back");
    }

    /// Manual smoke against a live display. Shift alone changes no window's
    /// content; it is pressed and released in order, so it cannot stay stuck.
    #[test]
    #[ignore = "needs a live X11 display and presses Shift"]
    fn presses_and_releases_a_harmless_modifier() {
        let backend = X11Backend::new().expect("connect to the X11 display");
        assert!(backend.capabilities().keyboard);
        backend.key(42, true).expect("press LeftShift");
        backend.key(42, false).expect("release LeftShift");
    }

    fn keymap(keysyms: Vec<u32>, per_keycode: u8) -> Keymap {
        Keymap {
            keysyms,
            per_keycode,
            first_keycode: 8,
            max_keycode: 255,
        }
    }

    #[test]
    fn an_unreadable_or_empty_keymap_advertises_mouse_only() {
        let empty = keymap(vec![0; 512], 2);
        let capabilities = capabilities_for(Some(&empty), 0);

        assert!(capabilities.mouse);
        assert!(!capabilities.keyboard, "an empty keymap injects no keys");
        assert!(!capabilities.media, "no XF86 keysym means no media keys");
    }

    #[test]
    fn media_is_advertised_only_when_an_xf86_keysym_is_mapped() {
        let empty = keymap(vec![0; 512], 2);

        assert!(!capabilities_for(Some(&empty), 0).media);
        assert!(capabilities_for(Some(&empty), 1).media);
    }

    /// Manual check of the real X11 text path against a display.
    ///
    /// It types into an override-redirect scratch window and grabs the spare
    /// keycode first, so no other application receives the probe. The mapping
    /// must be identical afterwards even when delivery fails. XWayland can
    /// accept XTEST yet route the synthetic key to the compositor instead of
    /// X clients; that is reported honestly rather than asserted away.
    #[test]
    #[ignore = "needs a live X11 display; creates a scratch window and types into it"]
    fn types_unicode_into_a_scratch_window_and_restores_the_mapping() {
        use std::thread::sleep;
        use std::time::{Duration, Instant};
        use x11rb::protocol::Event;
        use x11rb::wrapper::ConnectionExt as _;

        let backend = X11Backend::new().expect("connect to the X11 display");
        let connection = &backend.connection;
        let root = backend.root;
        let (before, per_keycode, first_keycode, max_keycode) =
            backend.current_mapping().expect("read the keymap");
        let keycode = keymap::find_spare_keycode(&before, per_keycode, first_keycode, max_keycode)
            .expect("a free keycode on the test display");

        let window = connection.generate_id().expect("allocate a window id");
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                16,
                16,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                0,
                &xproto::CreateWindowAux::new()
                    .background_pixel(connection.setup().roots[0].white_pixel)
                    .override_redirect(1)
                    .event_mask(xproto::EventMask::KEY_PRESS | xproto::EventMask::KEY_RELEASE),
            )
            .expect("create a scratch window");
        connection
            .map_window(window)
            .expect("map the scratch window");
        let grabbed = connection
            .grab_key(
                true,
                window,
                xproto::ModMask::ANY,
                keycode,
                xproto::GrabMode::ASYNC,
                xproto::GrabMode::ASYNC,
            )
            .expect("grab the spare keycode")
            .check()
            .is_ok();
        connection.sync().expect("sync the scratch window");
        if !grabbed {
            println!(
                "X11 text probe: could not grab keycode {keycode}; \
                 only the mapping restore can be checked here"
            );
        }

        let text = "Aп🎉";
        backend
            .text(text)
            .expect("type mixed-script text and an emoji");

        let deadline = Instant::now() + Duration::from_millis(500);
        let (mut presses, mut releases) = (0usize, 0usize);
        while Instant::now() < deadline && presses < text.chars().count() {
            while let Some(event) = connection.poll_for_event().expect("poll X events") {
                match event {
                    Event::KeyPress(_) => presses += 1,
                    Event::KeyRelease(_) => releases += 1,
                    _ => {}
                }
            }
            sleep(Duration::from_millis(2));
        }

        let after = backend.current_mapping().expect("read the keymap back").0;
        assert_eq!(
            before, after,
            "typing must restore every keysym it temporarily replaced"
        );
        println!(
            "X11 text probe: {presses} press(es) and {releases} release(es) \
             reached the scratch window for {} character(s)",
            text.chars().count()
        );
        if presses == 0 {
            println!(
                "X11 text probe: XTEST key events were not delivered to the X client \
                 on this display (XWayland routes them to the compositor); mapping \
                 restoration was still verified"
            );
        } else {
            assert_eq!(
                presses,
                text.chars().count(),
                "every character must be one press, in order"
            );
            assert_eq!(releases, presses);
        }

        if grabbed {
            connection
                .ungrab_key(keycode, window, xproto::ModMask::ANY)
                .expect("release the probe key grab");
        }
        connection
            .destroy_window(window)
            .expect("destroy the scratch window");
        connection.sync().expect("sync the cleanup");
    }

    /// Probe the server's auto-repeat against the Client's repeat ticks.
    ///
    /// A held `SendInput` key does not repeat on Windows; X11 may repeat a
    /// held XTest key on its own. This creates a scratch window, focuses it
    /// and injects only into that window, so no other application sees a key.
    #[test]
    #[ignore = "needs a live X11 display; creates and focuses a scratch window"]
    fn client_repeat_ticks_do_not_double_with_x11_auto_repeat() {
        use std::thread::sleep;
        use std::time::{Duration, Instant};
        use x11rb::protocol::Event;
        use x11rb::wrapper::ConnectionExt as _;

        fn drain(socket: &RustConnection, presses: &mut usize) {
            while let Some(event) = socket.poll_for_event().expect("poll X events") {
                if matches!(event, Event::KeyPress(_)) {
                    *presses += 1;
                }
            }
        }

        fn count_for(socket: &RustConnection, duration: Duration) -> usize {
            let deadline = Instant::now() + duration;
            let mut presses = 0;
            while Instant::now() < deadline {
                drain(socket, &mut presses);
                sleep(Duration::from_millis(2));
            }
            drain(socket, &mut presses);
            presses
        }

        let (connection, screen_num) = x11rb::connect(None).expect("connect to the display");
        let root = connection.setup().roots[screen_num].root;
        let window = connection.generate_id().expect("allocate a window id");
        // Override-redirect keeps this scratch window out of the window
        // manager, and a passive key grab routes the probe's key to us even
        // when the compositor owns the real focus. No other window sees it.
        let keycode = 38;
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                16,
                16,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                0,
                &xproto::CreateWindowAux::new()
                    .background_pixel(connection.setup().roots[screen_num].white_pixel)
                    .override_redirect(1)
                    .event_mask(xproto::EventMask::KEY_PRESS | xproto::EventMask::KEY_RELEASE),
            )
            .expect("create a scratch window");
        connection
            .map_window(window)
            .expect("map the scratch window");
        connection
            .grab_key(
                true,
                window,
                xproto::ModMask::ANY,
                keycode,
                xproto::GrabMode::ASYNC,
                xproto::GrabMode::ASYNC,
            )
            .expect("grab the probe key");
        connection.sync().expect("sync the scratch window");

        let control = connection
            .get_keyboard_control()
            .expect("query keyboard control")
            .reply()
            .expect("read keyboard control");
        let key_repeats =
            control.auto_repeats[usize::from(keycode - 8) / 8] & (1 << ((keycode - 8) % 8)) != 0;
        println!(
            "X11 repeat probe: global_auto_repeat={:?} keycode={keycode} repeats={key_repeats}",
            control.global_auto_repeat
        );

        // Keycode 38 is evdev 30 ('a') under the standard evdev+8 mapping.
        let press = |down: bool| {
            let type_ = if down {
                xproto::KEY_PRESS_EVENT
            } else {
                xproto::KEY_RELEASE_EVENT
            };
            connection
                .xtest_fake_input(type_, keycode, 0, root, 0, 0, 0)
                .expect("inject an XTest key");
            connection.flush().expect("flush XTest input");
        };

        // Baseline: how many presses does the server itself generate while
        // the key is held for one second?
        press(true);
        let keys = connection
            .query_keymap()
            .expect("query keymap")
            .reply()
            .expect("read keymap")
            .keys;
        let down_in_server = keys[usize::from(keycode) / 8] & (1 << (keycode % 8)) != 0;
        println!("X11 repeat probe: XTest press visible in XQueryKeymap={down_in_server}");
        let held = count_for(&connection, Duration::from_secs(1));
        press(false);
        let _ = count_for(&connection, Duration::from_millis(100));

        // The Client's pattern: one down, then after 400 ms five up/down
        // ticks 50 ms apart, then a final up. Only the presses matter.
        press(true);
        sleep(Duration::from_millis(400));
        for _ in 0..5 {
            press(false);
            sleep(Duration::from_millis(2));
            press(true);
            sleep(Duration::from_millis(50));
        }
        press(false);
        let client_ticks = count_for(&connection, Duration::from_millis(100));

        println!(
            "X11 repeat probe: {held} press(es) while held for 1 s, \
             {client_ticks} press(es) for the 6-tick client pattern"
        );
        if held == 0 {
            // XWayland can expose XTEST and still route synthetic keys to the
            // compositor instead of X clients. Record the limitation rather
            // than pretending the probe measured repeat.
            println!(
                "X11 repeat probe: XTEST key events were not delivered to the scratch \
                 window; auto-repeat could not be measured on this display"
            );
        } else {
            assert!(
                client_ticks <= 6,
                "the Client pattern produced {client_ticks} presses for 6 down ticks; \
                 the server auto-repeat is doubling them (held baseline was {held})"
            );
        }

        connection
            .ungrab_key(keycode, window, xproto::ModMask::ANY)
            .expect("release the probe key grab");
        connection
            .destroy_window(window)
            .expect("destroy the scratch window");
        connection.sync().expect("sync the cleanup");
    }
}
