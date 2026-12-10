//! The Host window's remembered size.
//!
//! Wayland does not let a client place itself, so the window remembers only its
//! logical size. The file is a window-owned preference, never the core's
//! `config.toml`, and every failure (missing file, corrupt data, read-only home)
//! falls back to the default window instead of stopping the window from
//! opening. The write is atomic and best effort: closing must never block on it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The window's logical width and height in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
}

/// The size a window opens at when nothing usable was saved.
pub const DEFAULT_SIZE: WindowSize = WindowSize {
    width: 980,
    height: 720,
};

/// The smallest size the window will restore or save.
pub const MIN_WIDTH: i32 = 640;
/// The smallest size the window will restore or save.
pub const MIN_HEIGHT: i32 = 480;

/// The largest size treated as plausible; anything above is corrupt data.
pub const MAX_WIDTH: i32 = 8192;
/// The largest size treated as plausible; anything above is corrupt data.
pub const MAX_HEIGHT: i32 = 8192;

/// The file's schema version.
pub const SCHEMA_VERSION: i32 = 1;

impl WindowSize {
    /// Restore a saved size, clamping corrupt extremes and falling back to
    /// [`DEFAULT_SIZE`] when nothing was saved.
    pub fn restore(saved: Option<Self>) -> Self {
        saved.unwrap_or(DEFAULT_SIZE).clamped()
    }

    /// Clamp both dimensions into the sane range.
    pub fn clamped(self) -> Self {
        Self {
            width: self.width.clamp(MIN_WIDTH, MAX_WIDTH),
            height: self.height.clamp(MIN_HEIGHT, MAX_HEIGHT),
        }
    }
}

/// Reads and writes the window size at one path.
#[derive(Debug, Clone)]
pub struct PlacementStore {
    path: Option<PathBuf>,
}

impl PlacementStore {
    /// A store for an explicit path.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
        }
    }

    /// The store for this user, or a no-op store when no config directory can
    /// be resolved.
    pub fn for_current_user() -> Self {
        Self {
            path: default_path(),
        }
    }

    /// The file this store reads and writes, when it has one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The saved logical size, or `None` when the file is missing, torn,
    /// corrupt or from an unknown schema.
    pub fn load(&self) -> Option<WindowSize> {
        let path = self.path.as_ref()?;
        let text = std::fs::read_to_string(path).ok()?;
        parse(&text)
    }

    /// Save a logical size, atomically and best effort. A read-only config
    /// directory leaves the window working and closing on time.
    pub fn save(&self, size: WindowSize) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        let _ = write_atomically(path, size.clamped());
    }
}

/// The size file beside the core config: `$XDG_CONFIG_HOME/wandpad/window.toml`
/// or `~/.config/wandpad/window.toml`.
pub fn default_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    default_path_in(config_home.as_deref(), home.as_deref())
}

/// The pure path rule, testable without touching the environment.
pub fn default_path_in(config_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let base = match config_home.filter(|path| path.is_absolute()) {
        Some(config_home) => config_home.to_path_buf(),
        None => home?.join(".config"),
    };
    Some(base.join("wandpad").join("window.toml"))
}

/// Parse the small TOML-shaped file. Only `version`, `width` and `height` are
/// meaningful; any position or maximized key is ignored on purpose.
pub fn parse(text: &str) -> Option<WindowSize> {
    let mut version = None;
    let mut width = None;
    let mut height = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        let value = value.trim();
        match key {
            "version" => version = Some(value.parse::<i32>().ok()?),
            "width" => width = Some(value.parse::<i32>().ok()?),
            "height" => height = Some(value.parse::<i32>().ok()?),
            _ => {}
        }
    }

    if version != Some(SCHEMA_VERSION) {
        return None;
    }
    let size = WindowSize {
        width: width?,
        height: height?,
    };
    // A non-positive dimension is corrupt, not a tiny window.
    (size.width > 0 && size.height > 0).then_some(size)
}

/// The exact bytes written to the file.
pub fn render(size: WindowSize) -> String {
    let size = size.clamped();
    format!(
        "# Wandpad Host window size in logical pixels.\nversion = {SCHEMA_VERSION}\nwidth = {}\nheight = {}\n",
        size.width, size.height
    )
}

fn write_atomically(path: &Path, size: WindowSize) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let mut temporary = OsString::from(path.as_os_str());
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);

    std::fs::write(&temporary, render(size))?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rendered_file_is_size_only_and_clamped() {
        let text = render(WindowSize {
            width: 10,
            height: 9000,
        });
        assert!(text.contains(&format!("width = {MIN_WIDTH}")));
        assert!(text.contains(&format!("height = {MAX_HEIGHT}")));
        assert!(!text.contains(" x =") && !text.contains(" y ="));
        assert_eq!(
            parse(&text),
            Some(WindowSize {
                width: MIN_WIDTH,
                height: MAX_HEIGHT
            })
        );
    }

    #[test]
    fn zero_and_negative_dimensions_are_corrupt() {
        assert!(parse("version = 1\nwidth = 0\nheight = 720\n").is_none());
        assert!(parse("version = 1\nwidth = 980\nheight = -1\n").is_none());
    }

    #[test]
    fn a_resized_size_is_saved_and_reloaded_instead_of_the_default() {
        let directory =
            std::env::temp_dir().join(format!("wandpad-placement-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let store = PlacementStore::new(directory.join("window.toml"));

        store.save(WindowSize {
            width: 1234,
            height: 777,
        });
        assert_eq!(
            store.load(),
            Some(WindowSize {
                width: 1234,
                height: 777
            }),
            "the resized window, not DEFAULT_SIZE, is what a close writes"
        );

        store.save(WindowSize {
            width: 10,
            height: 9000,
        });
        assert_eq!(
            store.load(),
            Some(WindowSize {
                width: MIN_WIDTH,
                height: MAX_HEIGHT
            }),
            "a corrupt size is clamped on save"
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
