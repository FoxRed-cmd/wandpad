use clap::Parser;
use wandpad_window_core::cli::{WindowArgs, WindowPage};

#[test]
fn defaults_to_the_status_page_with_focus_and_no_self_test() {
    let args = WindowArgs::try_parse_from(["wandpad-window"]).unwrap();

    assert_eq!(args.page, WindowPage::Status);
    assert!(!args.no_focus);
    assert!(!args.self_test);
}

#[test]
fn accepts_every_page_name() {
    let cases = [
        ("status", WindowPage::Status),
        ("pair", WindowPage::Pair),
        ("clients", WindowPage::Clients),
        ("settings", WindowPage::Settings),
    ];

    for (name, expected) in cases {
        let args = WindowArgs::try_parse_from(["wandpad-window", "--page", name]).unwrap();
        assert_eq!(args.page, expected);
    }
}

#[test]
fn rejects_an_unknown_page() {
    let error = WindowArgs::try_parse_from(["wandpad-window", "--page", "about"]).unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::InvalidValue);
}

#[test]
fn parses_no_focus_and_self_test() {
    let args = WindowArgs::try_parse_from(["wandpad-window", "--no-focus", "--self-test"]).unwrap();

    assert!(args.no_focus);
    assert!(args.self_test);
}

#[test]
fn version_is_handled_before_any_window_exists() {
    let error = WindowArgs::try_parse_from(["wandpad-window", "--version"]).unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
    assert!(error.to_string().contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn self_test_stays_out_of_help() {
    let error = WindowArgs::try_parse_from(["wandpad-window", "--help"]).unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
    assert!(!error.to_string().contains("--self-test"));
}
