//! Full-Unicode text on Wayland through the clipboard.
//!
//! GNOME and KDE do not expose data-control. There the Host fills the
//! selections through the X11 (XWayland) bridge, which needs no focus; when
//! XWayland is not running it falls back to the regular `wl-copy`/`wl-paste`
//! tools, which own the selection through `wl_data_device` at the cost of a
//! brief focus-stealing popup per call. Sway, Hyprland and other wlroots-like
//! compositors use the in-process data-control path instead (`docs/spec.md`
//! §6, ADR-0002). The Host sets the text as both the regular clipboard and the
//! primary selection, injects Shift+Insert through the existing uinput
//! keyboard path, waits long enough for the focused application to fetch the
//! selection, and restores both previous selections best effort. Both are
//! filled because terminal emulators (GNOME Terminal/VTE, xterm) paste PRIMARY
//! on Shift+Insert while browsers and most other applications paste the
//! regular clipboard.
//!
//! The RemoteDesktop portal remains the fallback when `wl-clipboard` is not
//! installed: its `NotifyKeyboardKeysym` only finds keysyms that exist in the
//! current layout, so it cannot type mixed scripts on its own.
//!
//! Shift+Insert is used instead of Ctrl+V because keycode 47 is `м` on a
//! Russian layout, so Ctrl+V would not be the paste shortcut there. The
//! dedicated Insert key is the same key in every XKB layout.
//!
//! The decisions are pure and tested without a compositor:
//!
//! - [`Compositor`]/[`route`] choose between the clipboard, the portal and the
//!   layout-keycode fallback;
//! - [`restore_action`] decides what to do with each previous selection;
//! - [`paste_sequence`] is the exact Shift+Insert key order.
//!
//! [`ClipboardInjector`] realizes the same flow over a [`Clipboard`] seam, so
//! the fake clipboard test drives set → Shift+Insert → restore without Wayland.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "linux")]
use std::io::Write as _;
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::time::Instant;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection as _;
#[cfg(target_os = "linux")]
use x11rb::protocol::Event as X11Event;
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, EventMask, PropMode, SELECTION_NOTIFY_EVENT,
    SelectionNotifyEvent, WindowClass,
};
#[cfg(target_os = "linux")]
use x11rb::rust_connection::RustConnection;
#[cfg(target_os = "linux")]
use x11rb::wrapper::ConnectionExt as _;

use crate::input::keymap;
use crate::input::{BoxFuture, InputBackend, InputError, InputResult, TextInjector};
use crate::text::TextController;

/// The evdev code of the left Shift key (shared with the keymap table).
pub const KEY_LEFTSHIFT: u32 = keymap::KEY_LEFTSHIFT;
/// The evdev code of the dedicated Insert key (shared with the keymap table).
pub const KEY_INSERT: u32 = keymap::KEY_INSERT;

/// How long the clipboard stays ours after Shift+Insert before the previous
/// selection is restored. The focused application fetches the selection while
/// handling the paste; restoring earlier can race and paste the *old*
/// clipboard. Clipboard managers may still win the race, which is documented.
pub const PASTE_RESTORE_DELAY: Duration = Duration::from_millis(150);

/// A desktop family that matters for selecting the text mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compositor {
    /// Sway, Hyprland and other wlroots-like compositors: data-control is the
    /// native clipboard route.
    Wlroots,
    /// GNOME, KDE and anything unrecognised: use `wl-clipboard` when it is
    /// installed, otherwise keep the portal policy.
    Other,
}

impl Compositor {
    /// Classify this process's desktop from the environment.
    pub fn current() -> Self {
        if !cfg!(target_os = "linux") {
            return Self::Other;
        }
        compositor_from(
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            std::env::var("DESKTOP_SESSION").ok().as_deref(),
            std::env::var("SWAYSOCK").ok().as_deref(),
            std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().as_deref(),
        )
    }
}

/// The pure compositor classifier.
///
/// Kept separate from [`Compositor::current`] so the matrix is testable
/// without mutating the process environment. Only names that are actually
/// wlroots-like select the data-control clipboard; everything else can still
/// use the regular `wl-clipboard` path when it is installed.
pub fn compositor_from(
    current_desktop: Option<&str>,
    desktop_session: Option<&str>,
    sway_socket: Option<&str>,
    hyprland_signature: Option<&str>,
) -> Compositor {
    if sway_socket.is_some_and(|value| !value.is_empty())
        || hyprland_signature.is_some_and(|value| !value.is_empty())
    {
        return Compositor::Wlroots;
    }
    let names = [current_desktop, desktop_session];
    let wlroots = names.into_iter().flatten().any(|name| {
        name.split([':', ';', ','])
            .any(|part| is_wlroots_name(part.trim()))
    });
    if wlroots {
        Compositor::Wlroots
    } else {
        Compositor::Other
    }
}

fn is_wlroots_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sway" | "hyprland" | "wlroots" | "river" | "wayfire" | "labwc" | "dwl"
    )
}

/// Where `text` Commands go on a Wayland Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRoute {
    /// A usable Wayland clipboard: set it and inject Shift+Insert.
    Clipboard,
    /// GNOME/KDE without `wl-clipboard`: the RemoteDesktop portal fallback.
    Portal,
    /// wlroots without data-control: layout keycodes only, with a warning.
    LayoutOnly,
}

/// The pure text-route policy.
///
/// A wlroots compositor gets the clipboard only when data-control is usable;
/// without it there is no portal to fall back to on that desktop, so the
/// layout keycode path stays and `text_full` is false. A non-wlroots desktop
/// (GNOME/KDE) uses the regular `wl-clipboard` tools when they are installed,
/// because the portal's `NotifyKeyboardKeysym` only finds keysyms that are in
/// the current layout. Without those tools it keeps the portal route.
pub fn route(
    compositor: Compositor,
    data_control: bool,
    regular_clipboard: bool,
) -> ClipboardRoute {
    match compositor {
        Compositor::Wlroots if data_control => ClipboardRoute::Clipboard,
        Compositor::Wlroots => ClipboardRoute::LayoutOnly,
        Compositor::Other if regular_clipboard => ClipboardRoute::Clipboard,
        Compositor::Other => ClipboardRoute::Portal,
    }
}

/// What to do with the clipboard after the paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreAction {
    /// Put this text back.
    Write(String),
    /// The previous selection had no text; clear ours instead of restoring
    /// the wrong thing.
    Clear,
    /// The previous selection could not be read; leave our text in place
    /// rather than destroy data we never captured.
    Leave,
}

/// Decide the restore from one previous selection read.
///
/// Best effort is deliberate: a clipboard manager can overwrite a selection
/// between our set and restore, and non-text selections cannot be captured
/// through the text API. Only data that was actually read is restored:
///
/// - a text selection (even an empty string) is written back;
/// - an empty clipboard is cleared;
/// - a selection with *no text MIME* (an image, a file list) and any read
///   failure leave the pasted text in place instead of clearing a clipboard we
///   never captured.
pub fn restore_action(previous: &Result<Option<String>, ClipboardError>) -> RestoreAction {
    match previous {
        Ok(Some(text)) => RestoreAction::Write(text.clone()),
        Ok(None) => RestoreAction::Clear,
        Err(error) if error.kind() == ClipboardErrorKind::NoText => RestoreAction::Leave,
        Err(_) => RestoreAction::Leave,
    }
}

/// One key transition of the paste shortcut.
pub type PasteKey = (u32, bool);

/// Shift down, Insert down, Insert up, Shift up — evdev positions.
///
/// Insert is a dedicated key whose keycode is `Insert` in every XKB layout,
/// unlike the letter V (keycode 47 is `м` in a Russian layout). This makes the
/// paste work without detecting or switching the Host layout.
pub fn paste_sequence() -> [PasteKey; 4] {
    [
        (KEY_LEFTSHIFT, true),
        (KEY_INSERT, true),
        (KEY_INSERT, false),
        (KEY_LEFTSHIFT, false),
    ]
}

/// Why a clipboard read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardErrorKind {
    /// The selection has no text representation (an image, say). Nothing was
    /// read, so the restore must not clear or overwrite it with a guess.
    NoText,
    /// The selection could not be read for any other reason.
    Other,
}

/// A clipboard error with a message suitable for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardError {
    kind: ClipboardErrorKind,
    message: String,
}

impl ClipboardError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: ClipboardErrorKind::Other,
            message: message.into(),
        }
    }

    /// The selection carried no text MIME; there is nothing to restore.
    pub fn no_text(message: impl Into<String>) -> Self {
        Self {
            kind: ClipboardErrorKind::NoText,
            message: message.into(),
        }
    }

    pub fn kind(&self) -> ClipboardErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ClipboardError {}

/// One of the two text selections the Host fills while pasting.
///
/// Terminal emulators paste the primary selection on Shift+Insert; browsers
/// and most other applications paste the regular clipboard. Filling both makes
/// the same keystroke work everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// The regular clipboard (Ctrl+C/Ctrl+V, middle of the desktop's menu).
    Regular,
    /// The primary selection (mouse selection, Shift+Insert in a terminal).
    Primary,
}

impl Selection {
    /// How the selection is called in logs and notices.
    pub fn label(self) -> &'static str {
        match self {
            Self::Regular => "clipboard",
            Self::Primary => "primary selection",
        }
    }

    /// The X11 selection atom name.
    #[cfg(target_os = "linux")]
    fn x11_name(self) -> &'static str {
        match self {
            Self::Regular => "CLIPBOARD",
            Self::Primary => "PRIMARY",
        }
    }
}

/// The clipboard operations the injector needs.
///
/// `get_text` returns:
///
/// - `Ok(Some(text))` for a text selection (including an empty string);
/// - `Ok(None)` for an empty clipboard with no selection owner;
/// - `Err(ClipboardError::no_text(...))` when the selection has no text MIME;
/// - any other `Err` when the selection could not be read.
///
/// The distinction matters: [`restore_action`] clears only after an empty
/// clipboard and leaves the pasted text in place when nothing was read.
///
/// Every method comes in a regular and a `primary` form. The primary methods
/// may fail on a compositor that does not support the primary selection; the
/// injector treats such a failure as best effort and still pastes through the
/// regular clipboard.
pub trait Clipboard: Send {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError>;
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError>;
    fn clear(&mut self) -> Result<(), ClipboardError>;

    /// Read the primary selection; the same result values as [`get_text`].
    ///
    /// [`get_text`]: Clipboard::get_text
    fn get_primary_text(&mut self) -> Result<Option<String>, ClipboardError>;

    /// Replace the primary selection with `text`.
    fn set_primary_text(&mut self, text: &str) -> Result<(), ClipboardError>;

    /// Clear the primary selection.
    fn clear_primary(&mut self) -> Result<(), ClipboardError>;
}

/// The injector that owns the clipboard and the paste keystrokes.
///
/// Cloning is cheap and shares the same clipboard, backend and controller.
#[derive(Clone)]
pub struct ClipboardInjector {
    controller: TextController,
    clipboard: Arc<Mutex<Box<dyn Clipboard>>>,
    backend: Arc<dyn InputBackend>,
    restore_delay: Duration,
}

impl ClipboardInjector {
    /// Build an injector. `restore_delay` is a parameter so tests can drive
    /// the whole flow without waiting for the real paste settle time.
    pub fn new(
        controller: TextController,
        clipboard: Box<dyn Clipboard>,
        backend: Arc<dyn InputBackend>,
        restore_delay: Duration,
    ) -> Self {
        Self {
            controller,
            clipboard: Arc::new(Mutex::new(clipboard)),
            backend,
            restore_delay,
        }
    }

    /// The clipboard route itself failed: it is no longer usable, so tell the
    /// policy and fall back to layout keycodes.
    fn clipboard_failed(&self, message: impl Into<String>) -> InputError {
        let message = message.into();
        self.controller.clipboard_lost(message.clone());
        InputError::new(message)
    }

    /// The clipboard still works, but a keystroke failed. This is a generic
    /// injection failure, not a reason to declare the clipboard lost.
    fn key_failed(message: impl Into<String>) -> InputError {
        InputError::new(message)
    }

    /// Read one selection before the paste. Failures are logged; the restore
    /// decision for the regular clipboard then becomes `Leave`.
    fn read_selection(&self, selection: Selection) -> Result<Option<String>, ClipboardError> {
        let mut clipboard = self.clipboard.lock().expect("clipboard lock");
        match selection {
            Selection::Regular => clipboard.get_text(),
            Selection::Primary => clipboard.get_primary_text(),
        }
    }

    /// Replace one selection with the pasted text.
    fn write_selection(&self, selection: Selection, text: &str) -> Result<(), ClipboardError> {
        let mut clipboard = self.clipboard.lock().expect("clipboard lock");
        match selection {
            Selection::Regular => clipboard.set_text(text),
            Selection::Primary => clipboard.set_primary_text(text),
        }
    }

    /// Put one previous selection back.
    fn restore_selection(
        &self,
        selection: Selection,
        action: RestoreAction,
    ) -> Result<(), ClipboardError> {
        let mut clipboard = self.clipboard.lock().expect("clipboard lock");
        match (selection, action) {
            (Selection::Regular, RestoreAction::Write(text)) => clipboard.set_text(&text),
            (Selection::Regular, RestoreAction::Clear) => clipboard.clear(),
            (Selection::Regular, RestoreAction::Leave) => Ok(()),
            (Selection::Primary, RestoreAction::Write(text)) => clipboard.set_primary_text(&text),
            (Selection::Primary, RestoreAction::Clear) => clipboard.clear_primary(),
            (Selection::Primary, RestoreAction::Leave) => Ok(()),
        }
    }

    /// The blocking body: read, set both selections, Shift+Insert, wait,
    /// restore both.
    fn inject_blocking(&self, text: &str) -> InputResult {
        if !self.controller.is_full_text() {
            return Err(InputError::new(
                "the clipboard is not usable; using layout keycodes",
            ));
        }

        let previous = match self.read_selection(Selection::Regular) {
            Ok(previous) => Ok(previous),
            Err(error) => {
                // Best effort: if the previous selection cannot be read (or
                // has no text MIME), do not clear it after the paste;
                // restore_action(Leave) keeps our text instead of guessing.
                eprintln!(
                    "wandpad: could not read the {} before pasting: {error}",
                    Selection::Regular.label()
                );
                Err(error)
            }
        };
        let previous_primary = match self.read_selection(Selection::Primary) {
            Ok(previous) => Ok(previous),
            Err(error) => {
                eprintln!(
                    "wandpad: could not read the {} before pasting: {error}",
                    Selection::Primary.label()
                );
                Err(error)
            }
        };
        let restore = restore_action(&previous);
        let restore_primary = restore_action(&previous_primary);

        if let Err(error) = self.write_selection(Selection::Regular, text) {
            return Err(self.clipboard_failed(format!("could not set the clipboard: {error}")));
        }

        // The primary selection is a best-effort mirror: terminal emulators
        // paste it on Shift+Insert, but a compositor without primary support
        // cannot serve it and browsers still paste the regular clipboard.
        let primary_set = match self.write_selection(Selection::Primary, text) {
            Ok(()) => true,
            Err(error) => {
                eprintln!(
                    "wandpad: could not set the primary selection: {error}; \
                     terminals that paste it keep their previous selection"
                );
                false
            }
        };

        if let Err(error) = self.send_paste() {
            // Best effort cleanup; the restore below still runs. The failure
            // is in the keyboard path, so keep reporting full text: the
            // clipboard is still usable for the next Command.
            let _ = self.backend.key(KEY_INSERT, false);
            let _ = self.backend.key(KEY_LEFTSHIFT, false);
            let _ = self.restore_selection(Selection::Regular, restore);
            if primary_set {
                let _ = self.restore_selection(Selection::Primary, restore_primary);
            }
            return Err(Self::key_failed(format!(
                "could not inject Shift+Insert: {error}"
            )));
        }

        if !self.restore_delay.is_zero() {
            std::thread::sleep(self.restore_delay);
        }

        if let Err(error) = self.restore_selection(Selection::Regular, restore) {
            // A failed restore is not a failed paste: the text arrived and
            // the replacement clipboard stays. Say so, but keep text_full.
            eprintln!("wandpad: could not restore the previous clipboard: {error}");
        }
        if primary_set
            && let Err(error) = self.restore_selection(Selection::Primary, restore_primary)
        {
            eprintln!("wandpad: could not restore the previous primary selection: {error}");
        }
        Ok(())
    }

    fn send_paste(&self) -> InputResult {
        for (code, down) in paste_sequence() {
            self.backend.key(code, down)?;
        }
        Ok(())
    }
}

impl TextInjector for ClipboardInjector {
    fn is_full_text(&self) -> bool {
        self.controller.is_full_text()
    }

    fn type_text<'a>(&'a self, text: &'a str) -> BoxFuture<'a, InputResult> {
        let injector = self.clone();
        let text = text.to_owned();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || injector.inject_blocking(&text))
                .await
                .map_err(|error| {
                    InputError::new(format!("the clipboard worker stopped: {error}"))
                })?
        })
    }
}

/// The regular Wayland clipboard through the `wl-clipboard` command line tools.
///
/// This is the fallback when the session has no XWayland bridge. `wl-copy`
/// and `wl-paste` use the core `wl_data_device` protocol and work from a
/// background process, but on Mutter every call briefly maps a focus-stealing
/// popup, so the focused window blinks. [`X11Clipboard`] is preferred there.
#[cfg(target_os = "linux")]
pub struct WlCopyClipboard {
    copy: PathBuf,
    paste: PathBuf,
}

#[cfg(target_os = "linux")]
impl WlCopyClipboard {
    pub fn new(copy: PathBuf, paste: PathBuf) -> Self {
        Self { copy, paste }
    }

    /// Read one selection through `wl-paste`.
    fn read(&self, selection: Selection) -> Result<Option<String>, ClipboardError> {
        let mut list = Command::new(&self.paste);
        list.arg("--list-types");
        if selection == Selection::Primary {
            list.arg("--primary");
        }
        let list = list
            .output()
            .map_err(|error| ClipboardError::new(format!("could not run wl-paste: {error}")))?;
        if !list.status.success() {
            let stderr = String::from_utf8_lossy(&list.stderr);
            if stderr.contains("Nothing is copied") {
                return Ok(None);
            }
            return Err(ClipboardError::new(format!(
                "could not list the {} types: {}",
                selection.label(),
                stderr.trim()
            )));
        }
        let types = String::from_utf8_lossy(&list.stdout);
        let Some(mime) = text_mime(&types) else {
            return Err(ClipboardError::no_text(format!(
                "the {} holds no text selection",
                selection.label()
            )));
        };
        let mut paste = Command::new(&self.paste);
        paste.args(["--no-newline", "--type", mime]);
        if selection == Selection::Primary {
            paste.arg("--primary");
        }
        let output = paste
            .output()
            .map_err(|error| ClipboardError::new(format!("could not run wl-paste: {error}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ClipboardError::new(format!(
                "could not read the {}: {}",
                selection.label(),
                stderr.trim()
            )));
        }
        text_from_utf8(&output.stdout)
    }

    /// Replace one selection through `wl-copy`.
    fn write(&self, selection: Selection, text: &str) -> Result<(), ClipboardError> {
        // `wl-copy` forks a daemon that keeps serving the selection. Any
        // pipe inherited by that daemon (stdout/stderr) would stay open, so
        // neither stream may be piped here.
        let mut command = Command::new(&self.copy);
        if selection == Selection::Primary {
            command.arg("--primary");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| ClipboardError::new(format!("could not run wl-copy: {error}")))?;
        child
            .stdin
            .take()
            .expect("the wl-copy stdin pipe was requested")
            .write_all(text.as_bytes())
            .map_err(|error| ClipboardError::new(format!("could not write to wl-copy: {error}")))?;
        let status = child
            .wait()
            .map_err(|error| ClipboardError::new(format!("could not wait for wl-copy: {error}")))?;
        if !status.success() {
            return Err(ClipboardError::new(format!(
                "could not set the {}: wl-copy exited with {status}",
                selection.label()
            )));
        }
        Ok(())
    }

    /// Clear one selection through `wl-copy --clear`.
    fn clear_selection(&self, selection: Selection) -> Result<(), ClipboardError> {
        let mut command = Command::new(&self.copy);
        command.arg("--clear");
        if selection == Selection::Primary {
            command.arg("--primary");
        }
        let output = command
            .output()
            .map_err(|error| ClipboardError::new(format!("could not run wl-copy: {error}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ClipboardError::new(format!(
                "could not clear the {}: {}",
                selection.label(),
                stderr.trim()
            )));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Clipboard for WlCopyClipboard {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Regular)
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.write(Selection::Regular, text)
    }

    fn clear(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Regular)
    }

    fn get_primary_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Primary)
    }

    fn set_primary_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.write(Selection::Primary, text)
    }

    fn clear_primary(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Primary)
    }
}

/// Pick the best text MIME type from `wl-paste --list-types` output.
#[cfg(target_os = "linux")]
fn text_mime(types: &str) -> Option<&str> {
    const PREFERRED: [&str; 5] = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        "STRING",
        "TEXT",
    ];
    for preferred in PREFERRED {
        if types.lines().any(|line| line.trim() == preferred) {
            return Some(preferred);
        }
    }
    types
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("text/"))
}

#[cfg(target_os = "linux")]
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Find an executable on `PATH`, with the system directories as a fallback.
#[cfg(target_os = "linux")]
fn find_program(name: &str) -> Option<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    directories.push(PathBuf::from("/usr/bin"));
    directories.push(PathBuf::from("/usr/local/bin"));
    directories
        .into_iter()
        .map(|directory| directory.join(name))
        .find(|path| is_executable(path))
}

/// Both `wl-clipboard` tools, when the session is a Wayland one and they exist.
#[cfg(target_os = "linux")]
pub fn regular_clipboard_paths() -> Option<(PathBuf, PathBuf)> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("WAYLAND_SOCKET").is_some();
    if !wayland {
        return None;
    }
    let copy = find_program("wl-copy")?;
    let paste = find_program("wl-paste")?;
    Some((copy, paste))
}

/// Whether the regular `wl-clipboard` path can be used.
#[cfg(target_os = "linux")]
pub fn regular_clipboard_available() -> bool {
    regular_clipboard_paths().is_some()
}

/// Probe the regular clipboard without changing it.
///
/// `wl-paste --list-types` only asks the compositor for the offered types; it
/// does not read the selection. An empty clipboard is still a working route,
/// so `Nothing is copied` counts as success.
#[cfg(target_os = "linux")]
pub fn regular_clipboard_works() -> bool {
    let Some((_, paste)) = regular_clipboard_paths() else {
        return false;
    };
    match Command::new(paste).arg("--list-types").output() {
        Ok(output) if output.status.success() => true,
        Ok(output) => String::from_utf8_lossy(&output.stderr).contains("Nothing is copied"),
        Err(error) => {
            eprintln!("wandpad: wl-clipboard is unavailable: {error}");
            false
        }
    }
}

/// Whether this desktop should use the regular clipboard instead of the portal.
///
/// wlroots keeps its in-process data-control path; GNOME/KDE use `wl-clipboard`
/// when it is installed, and fall back to the portal otherwise.
#[cfg(target_os = "linux")]
pub fn regular_clipboard_selected() -> bool {
    Compositor::current() == Compositor::Other && regular_clipboard_available()
}

#[cfg(not(target_os = "linux"))]
pub fn regular_clipboard_available() -> bool {
    false
}

/// The real wl-clipboard-rs adapter (Linux only).
#[cfg(target_os = "linux")]
pub struct WlClipboard;

#[cfg(target_os = "linux")]
impl WlClipboard {
    pub fn new() -> Self {
        Self
    }

    /// Read one selection through data-control.
    fn read(&self, selection: Selection) -> Result<Option<String>, ClipboardError> {
        use std::io::Read as _;
        use wl_clipboard_rs::paste::{ClipboardType, Error, MimeType, Seat, get_contents};

        let clipboard = match selection {
            Selection::Regular => ClipboardType::Regular,
            Selection::Primary => ClipboardType::Primary,
        };
        match get_contents(clipboard, Seat::Unspecified, MimeType::Text) {
            Ok((mut pipe, _mime)) => {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes).map_err(|error| {
                    ClipboardError::new(format!("could not read the clipboard: {error}"))
                })?;
                text_from_utf8(&bytes)
            }
            // No selection at all: clear our text after the paste.
            Err(Error::ClipboardEmpty) => Ok(None),
            // An image or other non-text selection: we never captured it, so
            // the restore must leave the pasted text rather than clear it.
            Err(Error::NoMimeType) => Err(ClipboardError::no_text(
                "the clipboard holds no text selection",
            )),
            Err(error) => Err(ClipboardError::new(format!(
                "could not read the clipboard: {error}"
            ))),
        }
    }

    /// Replace one selection through data-control.
    fn write(&self, selection: Selection, text: &str) -> Result<(), ClipboardError> {
        use wl_clipboard_rs::copy::{ClipboardType, MimeType, Options, Source};

        let clipboard = match selection {
            Selection::Regular => ClipboardType::Regular,
            Selection::Primary => ClipboardType::Primary,
        };
        let mut options = Options::new();
        options.clipboard(clipboard);
        options
            .copy(
                Source::Bytes(text.as_bytes().to_vec().into()),
                MimeType::Text,
            )
            .map_err(|error| ClipboardError::new(format!("could not set the clipboard: {error}")))
    }

    /// Clear one selection through data-control.
    fn clear_selection(&self, selection: Selection) -> Result<(), ClipboardError> {
        use wl_clipboard_rs::copy::{ClipboardType, Seat, clear};

        let clipboard = match selection {
            Selection::Regular => ClipboardType::Regular,
            Selection::Primary => ClipboardType::Primary,
        };
        clear(clipboard, Seat::All)
            .map_err(|error| ClipboardError::new(format!("could not clear the clipboard: {error}")))
    }
}

#[cfg(target_os = "linux")]
impl Clipboard for WlClipboard {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Regular)
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.write(Selection::Regular, text)
    }

    fn clear(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Regular)
    }

    fn get_primary_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Primary)
    }

    fn set_primary_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.write(Selection::Primary, text)
    }

    fn clear_primary(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Primary)
    }
}

#[cfg(target_os = "linux")]
impl Default for WlClipboard {
    fn default() -> Self {
        Self::new()
    }
}

/// How long the X11 adapter waits after taking a selection so Mutter's
/// XWayland bridge has published the new Wayland selection before the paste
/// keys arrive.
#[cfg(target_os = "linux")]
pub const X11_SELECTION_SETTLE: Duration = Duration::from_millis(40);

/// How long an X11 selection read waits for the owner to answer.
#[cfg(target_os = "linux")]
pub const X11_READ_TIMEOUT: Duration = Duration::from_millis(500);

/// The X11 (XWayland) selection adapter.
///
/// Mutter implements neither data-control nor a way for an unfocused client
/// to set the core `wl_data_device` selection: `wl-copy` works around that by
/// briefly mapping a 1x1 popup that steals keyboard focus, so the focused
/// window blinks on every call. The X11 selection protocol has no focus rule,
/// and Mutter mirrors X11 `CLIPBOARD`/`PRIMARY` to Wayland through its
/// XWayland bridge, so the Host can fill both selections with no visible
/// focus change.
///
/// The adapter connects per operation, so it also survives an XWayland
/// restart. It is only used on Wayland desktops without data-control; wlroots
/// keeps the in-process data-control path.
#[cfg(target_os = "linux")]
pub struct X11Clipboard {
    read_timeout: Duration,
}

#[cfg(target_os = "linux")]
impl X11Clipboard {
    /// Connect to the session's X server; fails when XWayland is not running.
    pub fn connect() -> Result<Self, ClipboardError> {
        if std::env::var_os("DISPLAY").is_none() {
            return Err(ClipboardError::new("DISPLAY is not set"));
        }
        x11rb::connect(None).map_err(|error| {
            ClipboardError::new(format!("could not connect to the X server: {error}"))
        })?;
        Ok(Self {
            read_timeout: X11_READ_TIMEOUT,
        })
    }

    fn read(&self, selection: Selection) -> Result<Option<String>, ClipboardError> {
        let (connection, screen_num) = x11rb::connect(None).map_err(|error| {
            ClipboardError::new(format!("could not connect to the X server: {error}"))
        })?;
        let root = connection
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| ClipboardError::new("the X server has no screen"))?
            .root;
        let window = connection.generate_id().map_err(|error| {
            ClipboardError::new(format!("could not make an X11 window: {error}"))
        })?;
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &Default::default(),
            )
            .map_err(|error| ClipboardError::new(format!("could not make an X11 window: {error}")))?
            .check()
            .map_err(|error| {
                ClipboardError::new(format!("could not make an X11 window: {error}"))
            })?;

        let selection_atom = x11_atom(&connection, selection.x11_name())?;
        let owner = connection
            .get_selection_owner(selection_atom)
            .map_err(|error| {
                ClipboardError::new(format!(
                    "could not read the {} owner: {error}",
                    selection.label()
                ))
            })?
            .reply()
            .map_err(|error| {
                ClipboardError::new(format!(
                    "could not read the {} owner: {error}",
                    selection.label()
                ))
            })?
            .owner;
        if owner == u32::from(AtomEnum::NONE) {
            return Ok(None);
        }

        let property = x11_atom(&connection, "WANDPAD_SELECTION")?;
        for target in ["UTF8_STRING", "TEXT"] {
            let target = x11_atom(&connection, target)?;
            match convert_x11_selection(
                &connection,
                window,
                selection_atom,
                target,
                property,
                self.read_timeout,
            )? {
                Some(bytes) => return text_from_utf8(&bytes),
                None => continue,
            }
        }
        Err(ClipboardError::no_text(format!(
            "the {} holds no text selection",
            selection.label()
        )))
    }

    fn own(&self, selection: Selection, text: &str) -> Result<(), ClipboardError> {
        let (connection, screen_num) = x11rb::connect(None).map_err(|error| {
            ClipboardError::new(format!("could not connect to the X server: {error}"))
        })?;
        let root = connection
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| ClipboardError::new("the X server has no screen"))?
            .root;
        let window = connection.generate_id().map_err(|error| {
            ClipboardError::new(format!("could not make an X11 window: {error}"))
        })?;
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                x11rb::COPY_FROM_PARENT,
                &Default::default(),
            )
            .map_err(|error| ClipboardError::new(format!("could not make an X11 window: {error}")))?
            .check()
            .map_err(|error| {
                ClipboardError::new(format!("could not make an X11 window: {error}"))
            })?;

        let selection_atom = x11_atom(&connection, selection.x11_name())?;
        let targets = x11_atom(&connection, "TARGETS")?;
        let utf8 = x11_atom(&connection, "UTF8_STRING")?;
        let text_atom = x11_atom(&connection, "TEXT")?;
        let string_atom = x11_atom(&connection, "STRING")?;

        connection
            .set_selection_owner(window, selection_atom, x11rb::CURRENT_TIME)
            .map_err(|error| {
                ClipboardError::new(format!("could not set the {}: {error}", selection.label()))
            })?
            .check()
            .map_err(|error| {
                ClipboardError::new(format!("could not set the {}: {error}", selection.label()))
            })?;
        connection.flush().map_err(|error| {
            ClipboardError::new(format!("could not set the {}: {error}", selection.label()))
        })?;

        let text = text.to_owned();
        std::thread::spawn(move || {
            serve_x11_selection(
                connection,
                selection_atom,
                targets,
                utf8,
                text_atom,
                string_atom,
                text,
            );
        });
        // Mutter needs to see the owner change and publish the new Wayland
        // selection before Shift+Insert makes the target read it.
        std::thread::sleep(X11_SELECTION_SETTLE);
        Ok(())
    }

    fn clear_selection(&self, selection: Selection) -> Result<(), ClipboardError> {
        let (connection, _) = x11rb::connect(None).map_err(|error| {
            ClipboardError::new(format!("could not connect to the X server: {error}"))
        })?;
        let selection_atom = x11_atom(&connection, selection.x11_name())?;
        connection
            .set_selection_owner(x11rb::NONE, selection_atom, x11rb::CURRENT_TIME)
            .map_err(|error| {
                ClipboardError::new(format!(
                    "could not clear the {}: {error}",
                    selection.label()
                ))
            })?
            .check()
            .map_err(|error| {
                ClipboardError::new(format!(
                    "could not clear the {}: {error}",
                    selection.label()
                ))
            })?;
        connection.flush().map_err(|error| {
            ClipboardError::new(format!(
                "could not clear the {}: {error}",
                selection.label()
            ))
        })?;
        std::thread::sleep(X11_SELECTION_SETTLE);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Clipboard for X11Clipboard {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Regular)
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.own(Selection::Regular, text)
    }

    fn clear(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Regular)
    }

    fn get_primary_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.read(Selection::Primary)
    }

    fn set_primary_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.own(Selection::Primary, text)
    }

    fn clear_primary(&mut self) -> Result<(), ClipboardError> {
        self.clear_selection(Selection::Primary)
    }
}

/// Intern one X11 atom.
#[cfg(target_os = "linux")]
fn x11_atom(connection: &RustConnection, name: &str) -> Result<Atom, ClipboardError> {
    connection
        .intern_atom(false, name.as_bytes())
        .map_err(|error| ClipboardError::new(format!("could not intern {name}: {error}")))?
        .reply()
        .map(|reply| reply.atom)
        .map_err(|error| ClipboardError::new(format!("could not intern {name}: {error}")))
}

/// Ask the selection owner for one target and read the answer.
///
/// `Ok(None)` means the owner exists but does not offer this target; the
/// caller can try the next text target.
#[cfg(target_os = "linux")]
fn convert_x11_selection(
    connection: &RustConnection,
    window: u32,
    selection: Atom,
    target: Atom,
    property: Atom,
    timeout: Duration,
) -> Result<Option<Vec<u8>>, ClipboardError> {
    connection
        .convert_selection(window, selection, target, property, x11rb::CURRENT_TIME)
        .map_err(|error| ClipboardError::new(format!("could not request the selection: {error}")))?
        .check()
        .map_err(|error| {
            ClipboardError::new(format!("could not request the selection: {error}"))
        })?;

    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            return Err(ClipboardError::new(
                "the selection owner did not answer in time",
            ));
        }
        match connection.poll_for_event() {
            Ok(Some(X11Event::SelectionNotify(event)))
                if event.requestor == window && event.selection == selection =>
            {
                if event.property == u32::from(AtomEnum::NONE) {
                    return Ok(None);
                }
                let reply = connection
                    .get_property(true, window, event.property, AtomEnum::ANY, 0, u32::MAX)
                    .map_err(|error| {
                        ClipboardError::new(format!("could not read the selection: {error}"))
                    })?
                    .reply()
                    .map_err(|error| {
                        ClipboardError::new(format!("could not read the selection: {error}"))
                    })?;
                return Ok(Some(reply.value));
            }
            Ok(Some(_)) => {}
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Err(error) => {
                return Err(ClipboardError::new(format!(
                    "could not read the selection: {error}"
                )));
            }
        }
    }
}

/// Serve selection requests until another client takes the selection.
///
/// The thread keeps the window and connection alive; when the selection is
/// lost (`SelectionClear`), it returns and the connection is dropped.
#[cfg(target_os = "linux")]
fn serve_x11_selection(
    connection: RustConnection,
    selection: Atom,
    targets: Atom,
    utf8: Atom,
    text_atom: Atom,
    string_atom: Atom,
    text: String,
) {
    loop {
        let Ok(event) = connection.wait_for_event() else {
            return;
        };
        match event {
            X11Event::SelectionRequest(request) if request.selection == selection => {
                let property = if request.property == u32::from(AtomEnum::NONE) {
                    request.target
                } else {
                    request.property
                };
                let ok = if request.target == targets {
                    connection
                        .change_property32(
                            PropMode::REPLACE,
                            request.requestor,
                            property,
                            AtomEnum::ATOM,
                            &[utf8, text_atom, string_atom],
                        )
                        .map(|cookie| cookie.check().is_ok())
                        .unwrap_or(false)
                } else if request.target == utf8
                    || request.target == text_atom
                    || request.target == string_atom
                {
                    connection
                        .change_property8(
                            PropMode::REPLACE,
                            request.requestor,
                            property,
                            request.target,
                            text.as_bytes(),
                        )
                        .map(|cookie| cookie.check().is_ok())
                        .unwrap_or(false)
                } else {
                    false
                };
                let notify = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: request.time,
                    requestor: request.requestor,
                    selection: request.selection,
                    target: request.target,
                    property: if ok {
                        property
                    } else {
                        u32::from(AtomEnum::NONE)
                    },
                };
                if connection
                    .send_event(false, request.requestor, EventMask::NO_EVENT, notify)
                    .is_err()
                {
                    return;
                }
                if connection.flush().is_err() {
                    return;
                }
            }
            X11Event::SelectionClear(clear) if clear.selection == selection => return,
            _ => {}
        }
    }
}

/// Whether the XWayland bridge is available in this session.
#[cfg(target_os = "linux")]
pub fn x11_clipboard_available() -> bool {
    X11Clipboard::connect().is_ok()
}

/// Whether GNOME/KDE should use the XWayland bridge instead of `wl-clipboard`.
#[cfg(target_os = "linux")]
pub fn x11_clipboard_selected() -> bool {
    Compositor::current() == Compositor::Other && x11_clipboard_available()
}

/// Decode a selection as UTF-8, refusing to restore mojibake.
///
/// `from_utf8_lossy` would replace invalid bytes with U+FFFD and later write
/// the corrupted string back over the user's clipboard. A selection that is
/// not valid UTF-8 is treated as unreadable instead, so the restore leaves the
/// pasted text in place.
#[cfg(any(target_os = "linux", test))]
fn text_from_utf8(bytes: &[u8]) -> Result<Option<String>, ClipboardError> {
    String::from_utf8(bytes.to_vec())
        .map(Some)
        .map_err(|_| ClipboardError::new("the clipboard text is not valid UTF-8"))
}

/// Whether data-control is usable right now, without reading the bytes.
///
/// `get_contents` establishes the protocol and asks the selection owner for
/// the text MIME, then returns a pipe. Dropping that pipe without reading it
/// proves the compositor supports data-control and avoids transferring a
/// potentially large selection. Empty and non-text clipboards are still
/// usable.
///
/// This runs synchronously at Host startup, before the listener is bound; it
/// is not one of the blocking-pool clipboard calls. The recovery watcher also
/// calls it from a maintenance task while the route is lost.
#[cfg(target_os = "linux")]
pub fn data_control_available() -> bool {
    use wl_clipboard_rs::paste::{ClipboardType, Error, MimeType, Seat, get_contents};

    match get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Text) {
        Ok((pipe, _mime)) => {
            drop(pipe);
            true
        }
        Err(Error::ClipboardEmpty | Error::NoMimeType | Error::NoSeats) => true,
        Err(error) => {
            eprintln!("wandpad: wlroots data-control is unavailable: {error}");
            false
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn data_control_available() -> bool {
    false
}

/// The platform clipboard used by the Host.
///
/// On GNOME/KDE the XWayland bridge is preferred because it can fill both
/// selections without stealing focus; `wl-clipboard` is the fallback for a
/// session without XWayland. wlroots keeps the in-process data-control path.
#[cfg(target_os = "linux")]
pub fn system_clipboard() -> Box<dyn Clipboard> {
    if Compositor::current() == Compositor::Other {
        match X11Clipboard::connect() {
            Ok(clipboard) => {
                eprintln!("wandpad: full text through the XWayland clipboard");
                return Box::new(clipboard);
            }
            Err(error) => {
                eprintln!(
                    "wandpad: the XWayland clipboard is unavailable ({error}); \
                     falling back to wl-clipboard"
                );
            }
        }
        if let Some((copy, paste)) = regular_clipboard_paths() {
            return Box::new(WlCopyClipboard::new(copy, paste));
        }
        return Box::new(WlClipboard::new());
    }
    Box::new(WlClipboard::new())
}

#[cfg(test)]
pub(crate) struct FakeClipboard {
    text: Mutex<Result<Option<String>, ClipboardError>>,
    primary: Mutex<Result<Option<String>, ClipboardError>>,
    log: Arc<Mutex<Vec<String>>>,
    fail_set: bool,
    fail_primary_set: bool,
}

#[cfg(test)]
impl FakeClipboard {
    pub(crate) fn new(
        text: Result<Option<String>, ClipboardError>,
        log: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        Self {
            text: Mutex::new(text),
            primary: Mutex::new(Ok(None)),
            log,
            fail_set: false,
            fail_primary_set: false,
        }
    }

    /// Start with a known primary selection, as after a mouse selection.
    pub(crate) fn with_primary(mut self, primary: Result<Option<String>, ClipboardError>) -> Self {
        self.primary = Mutex::new(primary);
        self
    }

    /// Make the primary write fail the way a compositor without primary
    /// support does; the regular clipboard keeps working.
    pub(crate) fn with_failing_primary_set(mut self) -> Self {
        self.fail_primary_set = true;
        self
    }

    pub(crate) fn failing_set(log: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            text: Mutex::new(Ok(Some("previous".to_owned()))),
            primary: Mutex::new(Ok(None)),
            log,
            fail_set: true,
            fail_primary_set: false,
        }
    }
}

#[cfg(test)]
impl Clipboard for FakeClipboard {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.text.lock().unwrap().clone()
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        if self.fail_set {
            self.log.lock().unwrap().push("set:failed".to_owned());
            return Err(ClipboardError::new("the compositor refused the selection"));
        }
        self.log.lock().unwrap().push(format!("set:{text}"));
        *self.text.lock().unwrap() = Ok(Some(text.to_owned()));
        Ok(())
    }

    fn clear(&mut self) -> Result<(), ClipboardError> {
        self.log.lock().unwrap().push("clear".to_owned());
        *self.text.lock().unwrap() = Ok(None);
        Ok(())
    }

    fn get_primary_text(&mut self) -> Result<Option<String>, ClipboardError> {
        self.primary.lock().unwrap().clone()
    }

    fn set_primary_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        if self.fail_primary_set {
            self.log
                .lock()
                .unwrap()
                .push("set-primary:failed".to_owned());
            return Err(ClipboardError::new(
                "the compositor has no primary selection",
            ));
        }
        self.log.lock().unwrap().push(format!("set-primary:{text}"));
        *self.primary.lock().unwrap() = Ok(Some(text.to_owned()));
        Ok(())
    }

    fn clear_primary(&mut self) -> Result<(), ClipboardError> {
        self.log.lock().unwrap().push("clear-primary".to_owned());
        *self.primary.lock().unwrap() = Ok(None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::input::{Capabilities, InputBackend};
    use crate::proto::MediaAction;
    use crate::status::StatusHandle;
    use crate::text::TextState;

    #[cfg(target_os = "linux")]
    mod copy_tools {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        use super::*;
        use crate::text::test_support::TempDir;

        struct FakeTools {
            _dir: TempDir,
            copy: PathBuf,
            paste: PathBuf,
            text: PathBuf,
            types: PathBuf,
        }

        impl FakeTools {
            fn new() -> Self {
                let dir = TempDir::new();
                let copy = dir.path().join("wl-copy");
                let paste = dir.path().join("wl-paste");
                let text = dir.path().join("text");
                let types = dir.path().join("types");
                write_script(
                    &copy,
                    &format!(
                        "#!/bin/sh\n\
                         suffix=''\n\
                         case \" $* \" in *--primary*) suffix='-suffix';; esac\n\
                         if [ \"$1\" = \"--clear\" ]; then rm -f '{}'$suffix '{}'$suffix; exit 0; fi\n\
                         printf 'text/plain;charset=utf-8\\n' > '{}'$suffix\n\
                         cat > '{}'$suffix\n\
                         exit 0\n",
                        text.display(),
                        types.display(),
                        types.display(),
                        text.display(),
                    ),
                );
                write_script(
                    &paste,
                    &format!(
                        "#!/bin/sh\n\
                         suffix=''\n\
                         case \" $* \" in *--primary*) suffix='-suffix';; esac\n\
                         if [ \"$1\" = \"--list-types\" ]; then\n\
                           if [ -s '{}'$suffix ]; then cat '{}'$suffix; exit 0; else echo 'Nothing is copied' >&2; exit 1; fi\n\
                         fi\n\
                         cat '{}'$suffix\n\
                         exit 0\n",
                        types.display(),
                        types.display(),
                        text.display(),
                    ),
                );
                Self {
                    _dir: dir,
                    copy,
                    paste,
                    text,
                    types,
                }
            }

            fn clipboard(&self) -> WlCopyClipboard {
                WlCopyClipboard::new(self.copy.clone(), self.paste.clone())
            }

            fn set_types(&self, types: &str) {
                fs::write(&self.types, types).expect("write the offered types");
            }

            fn set_raw_text(&self, bytes: &[u8]) {
                fs::write(&self.text, bytes).expect("write the raw selection");
            }
        }

        fn write_script(path: &std::path::Path, body: &str) {
            fs::write(path, body).expect("write the fake tool");
            let mut permissions = fs::metadata(path)
                .expect("stat the fake tool")
                .permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(path, permissions).expect("make the fake tool executable");
        }

        #[test]
        fn the_regular_clipboard_adapter_reads_writes_and_clears() {
            let tools = FakeTools::new();
            let mut clipboard = tools.clipboard();

            assert_eq!(clipboard.get_text().expect("an empty clipboard"), None);

            clipboard
                .set_text("Привет, hello 🎉")
                .expect("set the clipboard");
            assert_eq!(
                clipboard.get_text().expect("read the clipboard"),
                Some("Привет, hello 🎉".to_owned())
            );

            clipboard.clear().expect("clear the clipboard");
            assert_eq!(
                clipboard.get_text().expect("read the cleared clipboard"),
                None
            );
        }

        #[test]
        fn both_selections_round_trip_independently() {
            let tools = FakeTools::new();
            let mut clipboard = tools.clipboard();

            clipboard
                .set_text("clipboard text")
                .expect("set the clipboard");
            clipboard
                .set_primary_text("selected text")
                .expect("set the primary selection");

            assert_eq!(
                clipboard.get_text().expect("read the clipboard"),
                Some("clipboard text".to_owned())
            );
            assert_eq!(
                clipboard
                    .get_primary_text()
                    .expect("read the primary selection"),
                Some("selected text".to_owned())
            );

            clipboard
                .clear_primary()
                .expect("clear the primary selection");
            assert_eq!(
                clipboard
                    .get_primary_text()
                    .expect("read the cleared primary selection"),
                None
            );
            assert_eq!(
                clipboard.get_text().expect("read the untouched clipboard"),
                Some("clipboard text".to_owned()),
                "clearing the primary selection must not touch the clipboard"
            );
        }

        #[test]
        fn a_selection_without_a_text_mime_is_not_restored() {
            let tools = FakeTools::new();
            tools.set_types("application/octet-stream\n");
            let mut clipboard = tools.clipboard();

            let error = clipboard.get_text().expect_err("no text MIME");
            assert_eq!(error.kind(), ClipboardErrorKind::NoText);
        }

        #[test]
        fn invalid_utf8_is_not_restored() {
            let tools = FakeTools::new();
            tools.set_types("text/plain;charset=utf-8\n");
            tools.set_raw_text(&[0xff, 0xfe]);
            let mut clipboard = tools.clipboard();

            let error = clipboard.get_text().expect_err("invalid UTF-8");
            assert!(error.message().contains("UTF-8"), "{error}");
        }

        #[test]
        fn text_mime_prefers_utf8_and_ignores_binary_types() {
            let types = "application/octet-stream\ntext/plain\ntext/plain;charset=utf-8\n";
            assert_eq!(text_mime(types), Some("text/plain;charset=utf-8"));
            assert_eq!(text_mime("application/octet-stream\n"), None);
        }
    }

    #[test]
    fn sway_and_hyprland_select_wlroots() {
        assert_eq!(
            compositor_from(Some("sway"), None, None, None),
            Compositor::Wlroots
        );
        assert_eq!(
            compositor_from(Some("Hyprland"), None, None, None),
            Compositor::Wlroots
        );
        assert_eq!(
            compositor_from(None, Some("sway"), None, None),
            Compositor::Wlroots
        );
        assert_eq!(
            compositor_from(None, None, Some("/run/user/1000/sway-ipc.sock"), None),
            Compositor::Wlroots
        );
        assert_eq!(
            compositor_from(None, None, None, Some("instance")),
            Compositor::Wlroots
        );
    }

    #[test]
    fn gnome_kde_and_unknown_are_other() {
        for name in [Some("GNOME"), Some("KDE"), Some("ubuntu:GNOME"), None] {
            assert_eq!(
                compositor_from(name, None, None, None),
                Compositor::Other,
                "{name:?}"
            );
        }
    }

    #[test]
    fn the_clipboard_is_preferred_when_the_desktop_has_a_working_mechanism() {
        assert_eq!(
            route(Compositor::Wlroots, true, false),
            ClipboardRoute::Clipboard
        );
        assert_eq!(
            route(Compositor::Wlroots, false, false),
            ClipboardRoute::LayoutOnly,
            "a wlroots compositor without data-control must not fall into the portal"
        );
        assert_eq!(
            route(Compositor::Other, false, true),
            ClipboardRoute::Clipboard,
            "GNOME/KDE with wl-clipboard must not use the layout-bound portal keysyms"
        );
        assert_eq!(
            route(Compositor::Other, false, false),
            ClipboardRoute::Portal,
            "without wl-clipboard the portal is still the best available route"
        );
    }

    #[test]
    fn a_readable_selection_is_restored_even_when_empty() {
        assert_eq!(
            restore_action(&Ok(Some("привет".to_owned()))),
            RestoreAction::Write("привет".to_owned())
        );
        assert_eq!(
            restore_action(&Ok(Some(String::new()))),
            RestoreAction::Write(String::new()),
            "an empty text selection is restored as empty text"
        );
    }

    #[test]
    fn an_empty_selection_is_cleared() {
        assert_eq!(restore_action(&Ok(None)), RestoreAction::Clear);
    }

    #[test]
    fn a_non_text_selection_is_not_cleared() {
        assert_eq!(
            restore_action(&Err(ClipboardError::no_text(
                "the clipboard holds no text selection"
            ))),
            RestoreAction::Leave,
            "an image the Host never captured must not be replaced with nothing"
        );
    }

    #[test]
    fn an_unreadable_selection_is_left_alone() {
        assert_eq!(
            restore_action(&Err(ClipboardError::new("no protocol"))),
            RestoreAction::Leave
        );
    }

    #[test]
    fn only_valid_utf8_is_restored() {
        assert_eq!(
            text_from_utf8("Привет 🎉".as_bytes()).expect("valid UTF-8"),
            Some("Привет 🎉".to_owned())
        );
        assert_eq!(
            text_from_utf8(b"").expect("an empty text selection"),
            Some(String::new())
        );
        let error = text_from_utf8(&[0xFF, 0xFE]).expect_err("invalid UTF-8 is not restored");
        assert!(error.message().contains("UTF-8"), "{error}");
    }

    #[test]
    fn shift_insert_is_shift_down_insert_down_insert_up_shift_up() {
        assert_eq!(
            paste_sequence(),
            [
                (KEY_LEFTSHIFT, true),
                (KEY_INSERT, true),
                (KEY_INSERT, false),
                (KEY_LEFTSHIFT, false),
            ]
        );
    }

    #[test]
    fn the_keyboard_capability_does_not_grow_a_clipboard_flag() {
        // Clipboard is a future Capability (spec §4). Destructuring without
        // `..` makes a new field a compile error, so the wire surface cannot
        // silently gain one.
        let Capabilities {
            mouse,
            keyboard,
            media,
        } = Capabilities::ALL;
        assert!(mouse && keyboard && media);
    }

    #[tokio::test]
    async fn a_lost_clipboard_updates_the_live_text_full_value() {
        let status = StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        let live = status.text_full();
        let mut updates = live.subscribe();
        assert!(*updates.borrow_and_update());

        controller.clipboard_lost("the compositor restarted");

        assert!(!*updates.borrow_and_update());
        assert!(!live.get());
        assert!(!status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        let notice = status.snapshot().text_notice.unwrap_or_default();
        assert!(notice.contains("compositor restarted"), "{notice}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a wlroots compositor with data-control; expected to fail on GNOME/KDE"]
    fn the_real_clipboard_round_trips_text_and_restores_it() {
        assert!(
            data_control_available(),
            "data-control is missing; this is expected on GNOME/KDE"
        );
        let mut clipboard = WlClipboard::new();
        let previous = clipboard.get_text().expect("read the previous selection");
        clipboard
            .set_text("wandpad probe 🎉")
            .expect("set the clipboard");
        assert_eq!(
            clipboard.get_text().expect("read back").as_deref(),
            Some("wandpad probe 🎉")
        );
        match previous {
            Some(text) => clipboard.set_text(&text).expect("restore the selection"),
            None => clipboard.clear().expect("clear the probe selection"),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_two_selections_use_the_standard_x11_atoms() {
        assert_eq!(Selection::Regular.x11_name(), "CLIPBOARD");
        assert_eq!(Selection::Primary.x11_name(), "PRIMARY");
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a running XWayland session"]
    fn the_real_x11_clipboard_round_trips_and_restores() {
        let mut clipboard = X11Clipboard::connect().expect("connect to XWayland");
        let previous = clipboard.get_text().expect("read the previous clipboard");
        let previous_primary = clipboard
            .get_primary_text()
            .expect("read the previous primary selection");

        clipboard
            .set_text("wandpad probe 🎉")
            .expect("set the clipboard");
        clipboard
            .set_primary_text("wandpad primary 🎉")
            .expect("set the primary selection");

        assert_eq!(
            clipboard.get_text().expect("read back").as_deref(),
            Some("wandpad probe 🎉")
        );
        assert_eq!(
            clipboard
                .get_primary_text()
                .expect("read the primary back")
                .as_deref(),
            Some("wandpad primary 🎉")
        );

        match previous {
            Some(text) => clipboard.set_text(&text).expect("restore the clipboard"),
            None => clipboard.clear().expect("clear the probe clipboard"),
        }
        match previous_primary {
            Some(text) => clipboard
                .set_primary_text(&text)
                .expect("restore the primary selection"),
            None => clipboard
                .clear_primary()
                .expect("clear the probe primary selection"),
        }
    }

    #[derive(Clone, Default)]
    struct RecordingBackend {
        log: Arc<Mutex<Vec<String>>>,
        fail_key: bool,
    }

    impl InputBackend for RecordingBackend {
        fn capabilities(&self) -> Capabilities {
            Capabilities::ALL
        }

        fn move_pointer(&self, _dx: f64, _dy: f64) -> InputResult {
            Ok(())
        }

        fn button(&self, _button: crate::proto::MouseButton, _down: bool) -> InputResult {
            Ok(())
        }

        fn scroll(&self, _dx: f64, _dy: f64, _finish: bool) -> InputResult {
            Ok(())
        }

        fn key(&self, code: u32, down: bool) -> InputResult {
            if self.fail_key {
                return Err(InputError::new("the virtual keyboard rejected the key"));
            }
            self.log.lock().unwrap().push(format!("key:{code}:{down}"));
            Ok(())
        }

        fn text(&self, text: &str) -> InputResult {
            self.log.lock().unwrap().push(format!("layout:{text}"));
            Ok(())
        }

        fn media(&self, _action: MediaAction) -> InputResult {
            Ok(())
        }
    }

    fn fake_flow(
        previous: Result<Option<String>, ClipboardError>,
        fail_set: bool,
        fail_key: bool,
    ) -> (
        StatusHandle,
        TextController,
        Arc<Mutex<Vec<String>>>,
        ClipboardInjector,
    ) {
        fake_flow_with_primary(previous, Ok(None), fail_set, fail_key, false)
    }

    fn fake_flow_with_primary(
        previous: Result<Option<String>, ClipboardError>,
        primary: Result<Option<String>, ClipboardError>,
        fail_set: bool,
        fail_key: bool,
        fail_primary_set: bool,
    ) -> (
        StatusHandle,
        TextController,
        Arc<Mutex<Vec<String>>>,
        ClipboardInjector,
    ) {
        let status = StatusHandle::new(17321);
        let controller = TextController::clipboard(status.clone());
        let log = Arc::new(Mutex::new(Vec::new()));
        let clipboard = if fail_set {
            FakeClipboard::failing_set(log.clone())
        } else {
            FakeClipboard::new(previous, log.clone()).with_primary(primary)
        };
        let clipboard = if fail_primary_set {
            clipboard.with_failing_primary_set()
        } else {
            clipboard
        };
        let backend = Arc::new(RecordingBackend {
            log: log.clone(),
            fail_key,
        });
        let injector = ClipboardInjector::new(
            controller.clone(),
            Box::new(clipboard),
            backend,
            Duration::ZERO,
        );
        (status, controller, log, injector)
    }

    #[tokio::test]
    async fn the_fake_flow_sets_pastes_and_restores_in_order() {
        let (status, _controller, log, injector) =
            fake_flow(Ok(Some("previous".to_owned())), false, false);

        injector
            .type_text("Привет, hello 🎉")
            .await
            .expect("the fake flow succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:Привет, hello 🎉".to_owned(),
                "set-primary:Привет, hello 🎉".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "set:previous".to_owned(),
                "clear-primary".to_owned(),
            ]
        );
        assert!(status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);
    }

    #[tokio::test]
    async fn an_empty_previous_selection_is_cleared_after_the_paste() {
        let (_status, _controller, log, injector) = fake_flow(Ok(None), false, false);

        injector
            .type_text("hi")
            .await
            .expect("the fake flow succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:hi".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "clear".to_owned(),
                "clear-primary".to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn an_unreadable_previous_selection_is_not_overwritten() {
        let (_status, _controller, log, injector) = fake_flow(
            Err(ClipboardError::new("selection owner did not answer")),
            false,
            false,
        );

        injector
            .type_text("hi")
            .await
            .expect("the fake flow succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:hi".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "clear-primary".to_owned(),
            ],
            "a selection that cannot be read must be left as our text"
        );
    }

    #[tokio::test]
    async fn a_non_text_previous_selection_is_not_cleared() {
        let (_status, _controller, log, injector) = fake_flow(
            Err(ClipboardError::no_text(
                "the clipboard holds no text selection",
            )),
            false,
            false,
        );

        injector
            .type_text("hi")
            .await
            .expect("the fake flow succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:hi".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "clear-primary".to_owned(),
            ],
            "an image is not text; never clear a clipboard we did not capture"
        );
    }

    #[tokio::test]
    async fn a_failed_clipboard_set_degrades_to_layout_keycodes() {
        let (status, controller, log, injector) = fake_flow(Ok(None), true, false);

        let error = injector
            .type_text("Привет")
            .await
            .expect_err("the set fails");

        assert!(error.to_string().contains("clipboard"), "{error}");
        assert!(!controller.is_full_text());
        assert!(!status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::Unavailable);
        let notice = status.snapshot().text_notice.unwrap_or_default();
        assert!(notice.contains("clipboard"), "{notice}");
        assert_eq!(*log.lock().unwrap(), vec!["set:failed".to_owned()]);
    }

    #[tokio::test]
    async fn a_failed_shift_insert_releases_the_modifiers_and_restores() {
        let (status, controller, log, injector) =
            fake_flow(Ok(Some("previous".to_owned())), false, true);

        let error = injector.type_text("hi").await.expect_err("the key fails");

        assert!(
            error.to_string().contains("Shift+Insert"),
            "the failure is reported as a keyboard problem: {error}"
        );
        assert!(
            controller.is_full_text(),
            "a keyboard failure must not declare the clipboard lost"
        );
        assert!(status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:hi".to_owned(),
                "set:previous".to_owned(),
                "clear-primary".to_owned(),
            ],
            "the flow must not leave Shift or Insert pressed"
        );
    }

    #[tokio::test]
    async fn the_previous_primary_selection_is_restored_after_the_paste() {
        let (_status, _controller, log, injector) = fake_flow_with_primary(
            Ok(None),
            Ok(Some("selected".to_owned())),
            false,
            false,
            false,
        );

        injector
            .type_text("hi")
            .await
            .expect("the fake flow succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:hi".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "clear".to_owned(),
                "set-primary:selected".to_owned(),
            ],
            "the terminal's previous primary selection must come back"
        );
    }

    #[tokio::test]
    async fn a_failed_primary_set_still_pastes_through_the_clipboard() {
        let (status, _controller, log, injector) =
            fake_flow_with_primary(Ok(None), Ok(None), false, false, true);

        injector
            .type_text("hi")
            .await
            .expect("the clipboard paste still succeeds");

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "set:hi".to_owned(),
                "set-primary:failed".to_owned(),
                format!("key:{KEY_LEFTSHIFT}:true"),
                format!("key:{KEY_INSERT}:true"),
                format!("key:{KEY_INSERT}:false"),
                format!("key:{KEY_LEFTSHIFT}:false"),
                "clear".to_owned(),
            ],
            "a compositor without primary support must not fail the paste"
        );
        assert!(status.snapshot().text_full);
        assert_eq!(status.snapshot().text_state, TextState::Clipboard);
    }
}
