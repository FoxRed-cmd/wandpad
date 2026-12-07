namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// Maps the core's stable codes to `.resw` keys. The keys, not the English
/// sentences, are the contract between the view models and the view layer; an
/// unknown code returns <c>null</c> so the view can fall back to the core's
/// English message.
/// </summary>
public static class ResourceKeys
{
    /// <summary>The resource key for a full-text state code.</summary>
    public static string? TextState(string? state) => state switch
    {
        "unavailable" => "TextStateUnavailable",
        "needs_grant" => "TextStateNeedsGrant",
        "granted" => "TextStateGranted",
        "restore_failed" => "TextStateRestoreFailed",
        "native" => "TextStateNative",
        "clipboard" => "TextStateClipboard",
        _ => null,
    };

    /// <summary>The resource key for a notice/error code.</summary>
    public static string? Notice(string? code) => code switch
    {
        "text_unavailable" => "NoticeTextUnavailable",
        "text_needs_grant" => "NoticeTextNeedsGrant",
        "text_granted" => "NoticeTextGranted",
        "text_restore_failed" => "NoticeTextRestoreFailed",
        "text_native" => "NoticeTextNative",
        "text_clipboard" => "NoticeTextClipboard",
        "config_invalid" => "NoticeConfigInvalid",
        "config_write_failed" => "NoticeConfigWriteFailed",
        "protocol_mismatch" => "NoticeProtocolMismatch",
        "handshake_required" => "NoticeHandshakeRequired",
        "unknown_command" => "NoticeUnknownCommand",
        "unknown_field" => "NoticeUnknownField",
        "invalid_value" => "NoticeInvalidValue",
        "bad_request" => "NoticeBadRequest",
        "forbidden" => "NoticeForbidden",
        "pairing_not_found" => "NoticePairingNotFound",
        "takeover_not_waiting" => "NoticeTakeoverNotWaiting",
        "host_connecting" => "ConnectionHostConnectingMessage",
        "host_not_running" => "ConnectionHostNotRunningMessage",
        "host_stopped" => "ConnectionHostStoppedMessage",
        "host_starting" => "ConnectionHostStartingMessage",
        "host_start_failed" => "ConnectionStartFailedMessage",
        _ => null,
    };

    /// <summary>The header of the connection bar for a connection code.</summary>
    public static string ConnectionTitle(string? code) => code switch
    {
        "host_connecting" => "ConnectionHostConnectingTitle",
        "host_not_running" => "ConnectionHostNotRunningTitle",
        "host_stopped" => "ConnectionHostStoppedTitle",
        "host_starting" => "ConnectionHostStartingTitle",
        "host_start_failed" => "ConnectionStartFailedTitle",
        _ => "ConnectionProtocolTitle",
    };

    /// <summary>The body of the connection bar; a refused Host supplies its own.</summary>
    public static string? ConnectionMessage(string? code) => code switch
    {
        "host_connecting" => "ConnectionHostConnectingMessage",
        "host_not_running" => "ConnectionHostNotRunningMessage",
        "host_stopped" => "ConnectionHostStoppedMessage",
        "host_starting" => "ConnectionHostStartingMessage",
        "host_start_failed" => "ConnectionStartFailedMessage",
        _ => null,
    };

    /// <summary>A pairing command or offer failure from the core's stable code.</summary>
    public static string? PairingError(string? code) => code switch
    {
        "pairing_offer_expired" => "NoticePairingOfferExpired",
        "pairing_not_waiting" => "NoticePairingNotWaiting",
        "pairing_store_failed" => "NoticePairingStoreFailed",
        "pairing_failed" => "NoticePairingFailed",
        "pairing_not_found" => "NoticePairingNotFound",
        "takeover_not_waiting" => "NoticeTakeoverNotWaiting",
        _ => null,
    };

    /// <summary>A takeover command refusal from the core's stable code.</summary>
    public static string? TakeoverError(string? code) => code switch
    {
        "takeover_not_waiting" => "NoticeTakeoverNotWaiting",
        _ => null,
    };

    /// <summary>A capability label for the Clients page.</summary>
    public static string? Capability(string? capability) => capability switch
    {
        "mouse" => "CapabilityMouse",
        "keyboard" => "CapabilityKeyboard",
        "media" => "CapabilityMedia",
        _ => null,
    };

    /// <summary>
    /// The wording for why a pairing request ended. Approval and denial are
    /// not errors, so their resources name the phone rather than a problem.
    /// </summary>
    public static string? PairingReason(string? code) => code switch
    {
        "approved" => "PairingApprovedNotice",
        "denied_by_user" => "PairingDeniedNotice",
        "cancelled" => "NoticePairingCancelled",
        "expired" => "NoticePairingExpired",
        "superseded" => "NoticePairingSuperseded",
        "store_failed" => "NoticePairingStoreFailed",
        "client_left" => "NoticePairingClientLeft",
        "denied" => "NoticePairingDenied",
        _ => null,
    };
}
