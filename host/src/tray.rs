//! The tray menu: Open, Disconnect, Quit, with an icon that shows a live
//! Session.
//!
//! Linux uses `ksni` (StatusNotifierItem over D-Bus), which is pure Rust and
//! needs no `libappindicator` or GTK packages. On a GNOME session without the
//! AppIndicator extension no host ever registers, so [`spawn`] quietly returns
//! and the window plus `wandpad` remain the whole interface. Windows uses
//! `tray-icon` over `Shell_NotifyIconW` on a dedicated thread with a Win32
//! message pump.
//!
//! Every item drives the same handles as the CLI and the footer: Open wakes
//! the window through [`Control`], Disconnect ends the Session through
//! [`DisconnectHandle`], and Quit asks the process to stop. The menu/icon
//! decisions are pure and tested; the platform shells are thin.

use std::sync::Arc;

use crate::net::DisconnectHandle;
use crate::single_instance::Control;
use crate::status::StatusHandle;
use crate::window::WindowManager;

/// One tray action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Show and focus the Host window.
    Open,
    /// End the active Session immediately.
    Disconnect,
    /// Stop the Host process.
    Quit,
}

/// One menu entry in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuEntry {
    /// The visible label.
    pub label: &'static str,
    /// What clicking it does.
    pub action: TrayAction,
}

/// The tray menu, in order.
pub const MENU: [MenuEntry; 3] = [
    MenuEntry {
        label: "Open",
        action: TrayAction::Open,
    },
    MenuEntry {
        label: "Disconnect",
        action: TrayAction::Disconnect,
    },
    MenuEntry {
        label: "Quit",
        action: TrayAction::Quit,
    },
];

/// The tooltip/title that reflects whether a Session owns the Host.
pub fn tooltip(active: bool) -> &'static str {
    if active {
        "Wandpad - Session active"
    } else {
        "Wandpad - idle"
    }
}

/// A 16×16 RGBA icon: green while a Session is active, muted grey otherwise.
pub fn icon_rgba(active: bool) -> (u32, u32, Vec<u8>) {
    const SIDE: u32 = 16;
    let color = if active {
        [63, 185, 80, 255]
    } else {
        [139, 148, 158, 255]
    };
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            // A filled round-ish square, transparent at the corners.
            let inside = (2..14).contains(&x) && (2..14).contains(&y);
            if inside {
                pixels.extend_from_slice(&color);
            } else {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    (SIDE, SIDE, pixels)
}

/// Start the platform tray, or silently do nothing when the desktop has none.
///
/// Open goes through the window manager so the tray starts a window that is
/// absent and focuses one that is present (ADR-0006).
pub fn spawn(
    control: Arc<Control>,
    disconnects: DisconnectHandle,
    status: StatusHandle,
    window: WindowManager,
) {
    platform::spawn(control, disconnects, status, window);
}

/// Polls the one Session state and reports only changes.
///
/// Both platform shells need the same "did the active Session flip?" check;
/// keeping it here means the icon, tooltip and Disconnect enabled state cannot
/// drift or repeat the `active_sessions > 0` test.
struct ActiveWatcher {
    status: StatusHandle,
    active: bool,
}

impl ActiveWatcher {
    fn new(status: &StatusHandle) -> Self {
        Self {
            status: status.clone(),
            active: status.is_active(),
        }
    }

    fn active(&self) -> bool {
        self.active
    }

    /// The new state when it changed since the last call.
    fn changed(&mut self) -> Option<bool> {
        let next = self.status.is_active();
        if next == self.active {
            return None;
        }
        self.active = next;
        Some(next)
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::sync::Arc;
    use std::time::Duration;

    use super::{
        ActiveWatcher, Control, DisconnectHandle, MENU, StatusHandle, TrayAction, WindowManager,
        icon_rgba, tooltip,
    };

    pub fn spawn(
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        status: StatusHandle,
        window: WindowManager,
    ) {
        let _ = std::thread::Builder::new()
            .name("wandpad-tray".to_owned())
            .spawn(move || run(control, disconnects, status, window));
    }

    fn run(
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        status: StatusHandle,
        window: WindowManager,
    ) {
        use ksni::blocking::TrayMethods;

        let mut watcher = ActiveWatcher::new(&status);
        let tray = KsniTray {
            control,
            disconnects,
            active: watcher.active(),
            window,
        };
        // `assume_sni_available` turns a missing org.kde.StatusNotifierWatcher
        // (plain GNOME) into `watcher_offline` instead of an error, and the
        // default callback keeps waiting quietly. No crash, no log spam.
        let Ok(handle) = tray.assume_sni_available(true).spawn() else {
            return;
        };

        loop {
            std::thread::sleep(Duration::from_millis(750));
            let Some(next) = watcher.changed() else {
                continue;
            };
            if handle
                .update(|tray: &mut KsniTray| tray.active = next)
                .is_none()
            {
                return;
            }
        }
    }

    struct KsniTray {
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        active: bool,
        window: WindowManager,
    }

    impl ksni::Tray for KsniTray {
        fn id(&self) -> String {
            "wandpad".to_owned()
        }

        fn title(&self) -> String {
            "Wandpad".to_owned()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let (width, height, mut data) = icon_rgba(self.active);
            // ksni wants ARGB32 in network byte order; our pixels are RGBA.
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            vec![ksni::Icon {
                width: width as i32,
                height: height as i32,
                data,
            }]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                icon_pixmap: self.icon_pixmap(),
                title: "Wandpad".to_owned(),
                description: tooltip(self.active).to_owned(),
                ..Default::default()
            }
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;

            MENU.iter()
                .map(|entry| match entry.action {
                    TrayAction::Open => {
                        let window = self.window.clone();
                        StandardItem {
                            label: entry.label.to_owned(),
                            activate: Box::new(move |_| window.request_show(true)),
                            ..Default::default()
                        }
                        .into()
                    }
                    TrayAction::Disconnect => {
                        let disconnects = self.disconnects.clone();
                        StandardItem {
                            label: entry.label.to_owned(),
                            enabled: self.active,
                            activate: Box::new(move |_| disconnects.disconnect_all()),
                            ..Default::default()
                        }
                        .into()
                    }
                    TrayAction::Quit => {
                        let control = Arc::clone(&self.control);
                        StandardItem {
                            label: entry.label.to_owned(),
                            activate: Box::new(move |_| control.request_quit()),
                            ..Default::default()
                        }
                        .into()
                    }
                })
                // A separator between the actions reads better than a run of
                // three items, but the menu order is what the model owns.
                .collect()
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::Arc;
    use std::time::Duration;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};

    use super::{
        ActiveWatcher, Control, DisconnectHandle, MENU, StatusHandle, WindowManager, icon_rgba,
        tooltip,
    };

    pub fn spawn(
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        status: StatusHandle,
        window: WindowManager,
    ) {
        let _ = std::thread::Builder::new()
            .name("wandpad-tray".to_owned())
            .spawn(move || run(control, disconnects, status, window));
    }

    fn run(
        control: Arc<Control>,
        disconnects: DisconnectHandle,
        status: StatusHandle,
        window: WindowManager,
    ) {
        let menu = Menu::new();
        let open = MenuItem::new(MENU[0].label, true, None);
        let disconnect = MenuItem::new(MENU[1].label, true, None);
        let quit = MenuItem::new(MENU[2].label, true, None);
        let separator = PredefinedMenuItem::separator();
        if menu
            .append_items(&[&open, &separator, &disconnect, &separator, &quit])
            .is_err()
        {
            return;
        }

        let mut watcher = ActiveWatcher::new(&status);
        let Some(initial_icon) = build_icon(watcher.active()) else {
            return;
        };
        let Ok(tray) = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(initial_icon)
            .with_tooltip(tooltip(watcher.active()))
            .build()
        else {
            return;
        };

        let open_id = open.id().clone();
        let disconnect_id = disconnect.id().clone();
        let quit_id = quit.id().clone();
        let mut last_check = std::time::Instant::now();

        // `tray-icon` needs a Win32 message pump on the thread that created the
        // icon. Poll the menu channel between pumps; the icon is refreshed on
        // the same thread when the Session state flips.
        loop {
            pump_messages();
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == open_id {
                    window.request_show(true);
                } else if event.id == disconnect_id {
                    disconnects.disconnect_all();
                } else if event.id == quit_id {
                    control.request_quit();
                }
            }

            if last_check.elapsed() >= Duration::from_millis(500) {
                last_check = std::time::Instant::now();
                if let Some(next) = watcher.changed() {
                    if let Some(icon) = build_icon(next) {
                        let _ = tray.set_icon(Some(icon));
                    }
                    let _ = tray.set_tooltip(Some(tooltip(next)));
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn build_icon(active: bool) -> Option<Icon> {
        let (width, height, rgba) = icon_rgba(active);
        Icon::from_rgba(rgba, width, height).ok()
    }

    fn pump_messages() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
        };

        // SAFETY: `message` is a valid, zeroed MSG for the duration of the
        // call; passing a null window filter asks for this thread's messages,
        // which is exactly what `tray-icon`/muda post.
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use std::sync::Arc;

    use super::{Control, DisconnectHandle, StatusHandle, WindowManager};

    pub fn spawn(
        _control: Arc<Control>,
        _disconnects: DisconnectHandle,
        _status: StatusHandle,
        _window: WindowManager,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_open_disconnect_and_quit() {
        assert_eq!(
            MENU.map(|entry| entry.label),
            ["Open", "Disconnect", "Quit"]
        );
        assert_eq!(
            MENU.map(|entry| entry.action),
            [TrayAction::Open, TrayAction::Disconnect, TrayAction::Quit]
        );
    }

    #[test]
    fn the_icon_and_tooltip_show_an_active_session() {
        let (_, _, idle) = icon_rgba(false);
        let (_, _, active) = icon_rgba(true);

        assert_ne!(idle, active, "the session state is visible on the icon");
        assert!(tooltip(false).contains("idle"));
        assert!(tooltip(true).contains("active"));
    }

    #[test]
    fn the_icon_is_a_transparent_cornered_square() {
        let (width, height, pixels) = icon_rgba(true);

        assert_eq!((width, height), (16, 16));
        assert_eq!(pixels.len(), 16 * 16 * 4);
        assert_eq!(&pixels[0..4], &[0, 0, 0, 0], "the corner is transparent");
        let center = ((8 * 16) + 8) * 4;
        assert_eq!(pixels[center + 3], 255, "the center is opaque");
    }

    #[test]
    fn the_active_watcher_reports_only_changes() {
        let status = StatusHandle::new(17321);
        let mut watcher = ActiveWatcher::new(&status);

        assert!(!watcher.active());
        assert_eq!(watcher.changed(), None, "no change without a Session");

        status.session_started();
        assert_eq!(watcher.changed(), Some(true));
        assert!(watcher.active());
        assert_eq!(watcher.changed(), None);

        status.session_ended();
        assert_eq!(watcher.changed(), Some(false));
        assert!(!watcher.active());
    }
}
