//! The Wandpad Linux Host window.
//!
//! This is the only crate in the window project that imports GTK or
//! libadwaita. Argument parsing, and therefore `--version`/`--help`, lives in
//! the GTK-free `wandpad-window-core` crate and runs before any toolkit code.

mod backend;
mod banner;
mod clients_page;
mod dialogs;
mod i18n;
mod pair_page;
mod qr;
mod settings_page;
mod shell;
mod status_page;

use adw::prelude::*;
use gtk::glib;

use shell::APPLICATION_ID;

fn main() {
    i18n::init();

    // Parse before constructing the application: `--version` must work with no
    // display, and GApplication would reject the window's own arguments.
    let args = wandpad_window_core::cli::parse();

    // GTK derives the X11 WM_CLASS from the program name; use the application
    // id so the desktop entry's StartupWMClass matches on X11 as it does on
    // Wayland, where the app id is the surface's application id.
    glib::set_prgname(Some(APPLICATION_ID));

    let app = adw::Application::builder()
        .application_id(APPLICATION_ID)
        .build();

    app.connect_activate(move |app| {
        // The package installs the icon under the same name the desktop entry
        // uses. This is the X11 fallback window icon; the About dialog sets its
        // logo to the same name in `shell::show_about`.
        gtk::Window::set_default_icon_name(shell::ICON_NAME);

        if let Some(window) = app.active_window() {
            // A second launch and the tray's Open raise the existing window.
            // Focus is best effort: Wayland compositors decide whether a
            // client may activate itself. The no-focus path restores a
            // minimized window and maps a hidden one without presenting or
            // grabbing focus.
            if args.no_focus {
                window.unminimize();
                window.set_visible(true);
            } else {
                window.present();
            }
            return;
        }

        shell::build(app, &args);
    });

    // The toolkit owns no command line of its own; everything was parsed above.
    let _ = app.run_with_args::<&str>(&[]);
}
