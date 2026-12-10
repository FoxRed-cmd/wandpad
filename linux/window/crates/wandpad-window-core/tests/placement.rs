//! Window size persistence: logical pixels, size only, never fatal.

use std::path::PathBuf;

use wandpad_window_core::placement::{
    DEFAULT_SIZE, MAX_HEIGHT, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH, PlacementStore, WindowSize,
    default_path_in,
};

fn temporary_directory(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "wandpad-window-placement-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

#[test]
fn no_saved_size_restores_the_default() {
    assert_eq!(WindowSize::restore(None), DEFAULT_SIZE);
    assert_eq!(
        DEFAULT_SIZE,
        WindowSize {
            width: 980,
            height: 720
        }
    );
}

#[test]
fn tiny_and_huge_sizes_are_clamped_to_sane_limits() {
    assert_eq!(
        WindowSize::restore(Some(WindowSize {
            width: 10,
            height: 10
        })),
        WindowSize {
            width: MIN_WIDTH,
            height: MIN_HEIGHT
        }
    );
    assert_eq!(
        WindowSize::restore(Some(WindowSize {
            width: 100_000,
            height: 100_000
        })),
        WindowSize {
            width: MAX_WIDTH,
            height: MAX_HEIGHT
        }
    );
}

#[test]
fn save_and_load_round_trip_a_logical_size() {
    let directory = temporary_directory("round-trip");
    let path = directory.join("window.toml");
    let store = PlacementStore::new(&path);

    assert_eq!(store.load(), None);
    store.save(WindowSize {
        width: 1100,
        height: 700,
    });

    assert_eq!(
        store.load(),
        Some(WindowSize {
            width: 1100,
            height: 700
        })
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("width = 1100"), "{text}");
    assert!(text.contains("height = 700"), "{text}");
    assert!(text.contains("version = 1"), "{text}");
    assert!(!text.contains("x ="), "size only: {text}");
    assert!(!text.contains("y ="), "size only: {text}");
    assert!(!path.with_extension("toml.tmp").exists(), "atomic write");

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_corrupt_or_unknown_file_is_ignored() {
    let directory = temporary_directory("corrupt");
    let path = directory.join("window.toml");

    for contents in [
        "not = [valid",
        "version = 99\nwidth = 1000\nheight = 700\n",
        "width = 1000\n",
        "width = nope\nheight = 700\n",
        "version = 1\nwidth = -1\nheight = 700\n",
        "",
    ] {
        std::fs::write(&path, contents).unwrap();
        assert_eq!(PlacementStore::new(&path).load(), None, "{contents:?}");
    }

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn unknown_keys_are_ignored_but_position_is_never_used() {
    let directory = temporary_directory("unknown");
    let path = directory.join("window.toml");
    std::fs::write(
        &path,
        "version = 1\nwidth = 1200\nheight = 800\nx = 300\ny = 200\nmaximized = true\n",
    )
    .unwrap();

    let loaded = PlacementStore::new(&path).load().unwrap();
    assert_eq!(
        loaded,
        WindowSize {
            width: 1200,
            height: 800
        }
    );
    assert_eq!(
        WindowSize::restore(Some(loaded)),
        WindowSize {
            width: 1200,
            height: 800
        }
    );

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn saving_into_a_missing_directory_creates_it() {
    let directory = temporary_directory("missing");
    let path = directory.join("nested").join("window.toml");
    let store = PlacementStore::new(&path);
    store.save(WindowSize {
        width: 900,
        height: 600,
    });
    assert!(path.is_file());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn the_default_path_follows_the_xdg_config_home_and_falls_back_to_home() {
    let config_home = PathBuf::from("/tmp/xdg-config");
    assert_eq!(
        default_path_in(Some(&config_home), Some(&PathBuf::from("/home/person"))),
        Some(config_home.join("wandpad").join("window.toml"))
    );
    assert_eq!(
        default_path_in(None, Some(&PathBuf::from("/home/person"))),
        Some(
            PathBuf::from("/home/person")
                .join(".config")
                .join("wandpad")
                .join("window.toml")
        )
    );
    assert_eq!(default_path_in(None, None), None);
    assert_eq!(
        default_path_in(Some(&PathBuf::from("relative")), None),
        None,
        "an XDG path must be absolute"
    );
}
