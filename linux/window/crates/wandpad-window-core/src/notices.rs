//! Formatting for the core's machine-readable notices.
//!
//! The core sends a stable `code`, named `params` and an English `message` the
//! window may fall back to. The window formats codes it knows from its own
//! templates (the same wording as the Windows resources) and uses the core's
//! `message` verbatim for anything else. Prose is never parsed: the code, not
//! the sentence, is the contract.

use std::collections::BTreeMap;

use crate::protocol::Notice;

/// The template for a notice or typed-error code.
pub fn notice_template(code: &str) -> Option<&'static str> {
    Some(match code {
        "text_unavailable" => "Full-text input is not available on this Host.",
        "text_needs_grant" => "Full-text input needs permission from the desktop.",
        "text_granted" => "Full-text input is available.",
        "text_restore_failed" => {
            "Restore failed; full text is back to layout keycodes until access is granted again."
        }
        "text_native" => "Full-text input is available.",
        "text_clipboard" => "Full-text input uses the clipboard path on this desktop.",
        "config_invalid" => {
            "The Host configuration file is not valid. The Host is using defaults where needed."
        }
        "config_write_failed" => {
            "The Host could not save the settings change. The new value applies for this run only."
        }
        "protocol_mismatch" => {
            "The Host window and the Host speak different protocol versions. Update both together."
        }
        "handshake_required" => "The Host did not accept the window handshake.",
        "unknown_command" => "The Host does not understand a command from this window.",
        "unknown_field" => "The Host does not know that setting.",
        "invalid_value" => "The Host rejected that value.",
        "bad_request" => "The Host did not understand a message from this window.",
        "forbidden" => "Only the OS user who owns the Host may control it.",
        "pairing_offer_expired" => "The pairing offer expired. Create a new code.",
        "pairing_not_waiting" => {
            "That pairing request is no longer waiting. It may have expired or been answered already."
        }
        "pairing_store_failed" => {
            "The Host could not save the pairing. Check that its data folder is writable and try again."
        }
        "pairing_failed" => "The Host could not complete the pairing.",
        "pairing_not_found" => "That phone is no longer paired. The list has already been updated.",
        "takeover_not_waiting" => {
            "That takeover request is no longer waiting. It may have expired or been answered already."
        }
        "host_connecting" => "Looking for the running Wandpad Host.",
        "host_not_running" => "Start Wandpad to see live Host state.",
        "host_stopped" => {
            "The Wandpad Host is no longer running. Close this window; start Wandpad again to reconnect."
        }
        "host_starting" => "Starting Wandpad from {0}",
        "host_start_failed" => "Wandpad could not start the Host at {0}. {1}",
        _ => return None,
    })
}

/// The header of the connection bar for a connection code.
pub fn connection_title(code: Option<&str>) -> &'static str {
    match code {
        Some("host_connecting") => "Connecting to the Host",
        Some("host_not_running") => "Host not running",
        Some("host_stopped") => "Host has stopped",
        Some("host_starting") => "Starting the Host",
        Some("host_start_failed") => "Could not start the Host",
        _ => "Cannot talk to this Host",
    }
}

/// The body template of the connection bar for a connection code.
pub fn connection_message(code: Option<&str>) -> Option<&'static str> {
    match code {
        Some("host_connecting") => Some("Looking for the running Wandpad Host."),
        Some("host_not_running") => Some("Start Wandpad to see live Host state."),
        Some("host_stopped") => Some(
            "The Wandpad Host is no longer running. Close this window; start Wandpad again to reconnect.",
        ),
        Some("host_starting") => Some("Starting Wandpad from {0}"),
        Some("host_start_failed") => Some("Wandpad could not start the Host at {0}. {1}"),
        _ => None,
    }
}

/// The template for a pairing command or offer failure.
pub fn pairing_error_template(code: &str) -> Option<&'static str> {
    match code {
        "pairing_offer_expired"
        | "pairing_not_waiting"
        | "pairing_store_failed"
        | "pairing_failed"
        | "pairing_not_found"
        | "takeover_not_waiting" => notice_template(code),
        _ => None,
    }
}

/// The template for a takeover command refusal.
pub fn takeover_error_template(code: &str) -> Option<&'static str> {
    match code {
        "takeover_not_waiting" => notice_template(code),
        _ => None,
    }
}

/// The wording for why a pairing request ended.
pub fn pairing_reason_template(code: &str) -> Option<&'static str> {
    Some(match code {
        "approved" => "“{0}” is now paired.",
        "denied_by_user" => "The pairing request from “{0}” was denied. The phone was told why.",
        "cancelled" => "The pairing request was cancelled.",
        "expired" => "The pairing request expired before it was answered.",
        "superseded" => "A new pairing code replaced the request.",
        "store_failed" => {
            "The Host could not save the pairing. Check that its data folder is writable and try again."
        }
        "client_left" => "The phone disconnected before the request was answered.",
        "denied" => "The pairing request was denied.",
        _ => return None,
    })
}

/// The label for a full-text state code.
pub fn text_state_label(code: &str) -> Option<&'static str> {
    Some(match code {
        "unavailable" => "Not available",
        "needs_grant" => "Permission needed",
        "granted" => "Available",
        "restore_failed" => "Restore failed",
        "native" => "Available",
        "clipboard" => "Available (clipboard)",
        _ => return None,
    })
}

/// The label for a capability code.
pub fn capability_label(capability: &str) -> Option<&'static str> {
    Some(match capability {
        "mouse" => "pointer",
        "keyboard" => "keyboard",
        "media" => "media",
        _ => return None,
    })
}

/// The label for one typed capability.
pub fn capability_label_for(capability: crate::protocol::Capability) -> &'static str {
    capability_label(capability.as_str()).expect("every protocol capability has a label")
}

/// Format a notice from its template, falling back to the core's English text
/// when the code is unknown or the template needs parameters that are absent.
pub fn format_notice(notice: &Notice) -> String {
    let values: Vec<&str> = notice.params.values().map(String::as_str).collect();
    notice_template(&notice.code)
        .and_then(|template| format_template(template, &values))
        .unwrap_or_else(|| notice.message.clone())
}

/// Format one known code with positional parameters.
pub fn format_code(code: &str, values: &[&str]) -> Option<String> {
    notice_template(code).and_then(|template| format_template(template, values))
}

/// Substitute `{0}`, `{1}`, ... in a template.
///
/// Returns `None` when the template still contains a placeholder (missing
/// values, or a malformed template) so the caller keeps the core's message.
pub fn format_template(template: &str, values: &[&str]) -> Option<String> {
    let mut formatted = template.to_owned();
    for (index, value) in values.iter().enumerate() {
        formatted = formatted.replace(&format!("{{{index}}}"), value);
    }
    if formatted.contains('{') || formatted.contains('}') {
        return None;
    }
    Some(formatted)
}

/// Format a labelled notice from a parameter map, preserving the map order.
pub fn format_mapped(template: &str, params: &BTreeMap<String, String>) -> Option<String> {
    let values: Vec<&str> = params.values().map(String::as_str).collect();
    format_template(template, &values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(code: &str, message: &str, params: &[(&str, &str)]) -> Notice {
        Notice {
            code: code.to_owned(),
            message: message.to_owned(),
            params: params
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_known_code_uses_the_window_template_not_the_core_wording() {
        let formatted = format_notice(&notice(
            "config_write_failed",
            "could not write the Host config: access denied",
            &[],
        ));
        assert_eq!(
            formatted,
            "The Host could not save the settings change. The new value applies for this run only."
        );
    }

    #[test]
    fn every_text_state_code_formats_without_parameters() {
        for code in [
            "text_unavailable",
            "text_needs_grant",
            "text_granted",
            "text_restore_failed",
            "text_native",
            "text_clipboard",
        ] {
            let formatted = format_notice(&notice(code, "core fallback", &[]));
            assert_ne!(formatted, "core fallback", "{code}");
            assert!(!formatted.is_empty(), "{code}");
        }
    }

    #[test]
    fn an_unknown_code_falls_back_to_the_core_message() {
        let formatted = format_notice(&notice(
            "future_code",
            "the core explains this itself",
            &[("anything", "value")],
        ));
        assert_eq!(formatted, "the core explains this itself");
    }

    #[test]
    fn a_known_code_with_missing_parameters_falls_back_to_the_core_message() {
        let formatted = format_notice(&notice("host_starting", "the core fallback", &[]));
        assert_eq!(formatted, "the core fallback");
    }

    #[test]
    fn parameters_are_substituted_in_map_order() {
        let formatted = format_notice(&notice(
            "host_start_failed",
            "fallback",
            &[("path", "/usr/bin/wandpad"), ("reason", "not executable")],
        ));
        assert_eq!(
            formatted,
            "Wandpad could not start the Host at /usr/bin/wandpad. not executable"
        );
    }

    #[test]
    fn a_malformed_template_does_not_lose_the_core_message() {
        assert_eq!(
            format_notice(&notice("host_starting", "fallback", &[("path", "/x")])),
            "Starting Wandpad from /x"
        );
        assert_eq!(format_template("bad {1}", &["only"]), None);
        assert_eq!(
            format_template("no slots", &["ignored"]),
            Some("no slots".to_owned())
        );
    }

    #[test]
    fn connection_titles_and_messages_cover_every_connection_code() {
        for code in [
            "host_connecting",
            "host_not_running",
            "host_stopped",
            "host_starting",
            "host_start_failed",
        ] {
            assert_ne!(connection_title(Some(code)), "Cannot talk to this Host");
            assert!(connection_message(Some(code)).is_some(), "{code}");
        }
        assert_eq!(
            connection_title(Some("protocol_mismatch")),
            "Cannot talk to this Host"
        );
        assert_eq!(connection_message(Some("protocol_mismatch")), None);
    }

    #[test]
    fn pairing_and_takeover_errors_use_the_notice_templates() {
        assert_eq!(
            pairing_error_template("pairing_not_waiting"),
            notice_template("pairing_not_waiting")
        );
        assert_eq!(
            takeover_error_template("takeover_not_waiting"),
            notice_template("takeover_not_waiting")
        );
        assert_eq!(pairing_error_template("future_code"), None);
        assert_eq!(takeover_error_template("pairing_failed"), None);
    }

    #[test]
    fn pairing_reasons_cover_the_cores_reason_codes() {
        for code in [
            "approved",
            "denied_by_user",
            "cancelled",
            "expired",
            "superseded",
            "store_failed",
            "client_left",
            "denied",
        ] {
            assert!(pairing_reason_template(code).is_some(), "{code}");
        }
        assert_eq!(
            format_template(pairing_reason_template("approved").unwrap(), &["Phone B"]),
            Some("“Phone B” is now paired.".to_owned())
        );
        assert_eq!(pairing_reason_template("future_reason"), None);
    }

    #[test]
    fn text_states_and_capabilities_have_labels() {
        assert_eq!(text_state_label("restore_failed"), Some("Restore failed"));
        assert_eq!(text_state_label("future_state"), None);
        assert_eq!(capability_label("mouse"), Some("pointer"));
        assert_eq!(capability_label("keyboard"), Some("keyboard"));
        assert_eq!(capability_label("media"), Some("media"));
        assert_eq!(capability_label("gamepad"), None);
        assert_eq!(
            capability_label_for(crate::protocol::Capability::Mouse),
            "pointer"
        );
    }
}
