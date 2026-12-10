//! The Wandpad Linux Host window.
//!
//! This is the only crate in the window project that imports GTK or
//! libadwaita. Argument parsing, and therefore `--version`/`--help`, lives in
//! the GTK-free `wandpad-window-core` crate and runs before any toolkit code.

mod i18n;

use adw::prelude::*;
use gtk::glib;
use std::time::Duration;
use wandpad_window_core::cli::{self, WindowPage};

const APPLICATION_ID: &str = "dev.wandpad.Host";
const SELF_TEST_DELAY: Duration = Duration::from_millis(500);

fn main() {
    i18n::init();

    // Parse before constructing the application: `--version` must work with no
    // display, and GApplication would reject the window's own arguments.
    let args = cli::parse();

    // GTK derives the X11 WM_CLASS from the program name; use the application
    // id so the desktop entry's StartupWMClass matches on X11 as it does on
    // Wayland, where the app id is the surface's application id.
    glib::set_prgname(Some(APPLICATION_ID));

    let app = adw::Application::builder()
        .application_id(APPLICATION_ID)
        .build();

    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            show_window(&window, !args.no_focus);
            return;
        }

        let window = build_window(app, args.page);
        show_window(window.upcast_ref(), !args.no_focus);

        if args.self_test {
            let app = app.clone();
            glib::timeout_add_local_once(SELF_TEST_DELAY, move || app.quit());
        }
    });

    // The toolkit owns no command line of its own; everything was parsed above.
    let _ = app.run_with_args::<&str>(&[]);
}

/// Present the window. GTK 4.6 has no `set_focus_on_map`, so `--no-focus` is a
/// best-effort request: show the window without activating it.
fn show_window(window: &gtk::Window, focus: bool) {
    if focus {
        window.present();
    } else {
        window.set_visible(true);
    }
}

/// Build the minimal Adwaita shell. Pages, the view switcher and the dialogs
/// arrive in the later tickets; this proves native chrome, theme following and
/// application identity on the oldest supported toolkit.
fn build_window(app: &adw::Application, page: WindowPage) -> adw::ApplicationWindow {
    let title = adw::WindowTitle::new(&i18n::tr("Wandpad"), &i18n::tr(page_label(page)));
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&title));

    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_halign(gtk::Align::Center);
    body.set_valign(gtk::Align::Center);
    body.set_vexpand(true);
    body.set_margin_top(24);
    body.set_margin_bottom(24);
    body.set_margin_start(24);
    body.set_margin_end(24);

    let heading = gtk::Label::new(Some(&i18n::tr("Wandpad Host")));
    heading.add_css_class("title-1");

    let placeholder = gtk::Label::new(Some(&i18n::tr("The Host window is not connected yet.")));
    placeholder.add_css_class("dim-label");
    placeholder.set_wrap(true);
    placeholder.set_justify(gtk::Justification::Center);

    body.append(&heading);
    body.append(&placeholder);

    // AdwApplicationWindow has no titlebar slot; the header bar is the first
    // child of the content box.
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header);
    content.append(&body);

    adw::ApplicationWindow::builder()
        .application(app)
        .title(i18n::tr("Wandpad"))
        .default_width(980)
        .default_height(720)
        .content(&content)
        .build()
}

/// English msgids for the page names; gettext translates them at runtime.
fn page_label(page: WindowPage) -> &'static str {
    match page {
        WindowPage::Status => "Status",
        WindowPage::Pair => "Pair",
        WindowPage::Clients => "Clients",
        WindowPage::Settings => "Settings",
    }
}
