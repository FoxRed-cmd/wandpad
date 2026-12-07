using System.Text.Json;

namespace Wandpad.HostWindow.Core.Ipc;

/// <summary>The channel protocol version this window speaks.</summary>
public static class ProtocolVersion
{
    public const int Current = 1;
}

/// <summary>
/// A machine-readable notice: a stable code, the core's English fallback and
/// any values a translated string needs.
/// </summary>
public sealed record Notice(string Code, string Message, Dictionary<string, string>? Params)
{
    /// <summary>A notice whose text has no parameters.</summary>
    public static Notice Plain(string code, string message) => new(code, message, null);

    /// <summary>The value of one parameter, or <c>null</c> when it is absent.</summary>
    public string? Param(string name) =>
        Params is not null && Params.TryGetValue(name, out var value) ? value : null;
}

/// <summary>The listener and its relationship to the saved port.</summary>
public sealed record ListenerState(
    int Port,
    bool Listening,
    int ConfiguredPort,
    string PortSource,
    bool RestartRequired,
    int? OverridePort);

/// <summary>The address the manual pairing path advertises.</summary>
public sealed record AdvertisementView(string Host, int Port);

/// <summary>The active Session as the Host window shows it.</summary>
public sealed record SessionState(
    int Count,
    string Summary,
    string? ActiveClient,
    string? ActivePairingId);

/// <summary>The full-text state for the banner.</summary>
public sealed record TextStateView(
    string State,
    string Label,
    Notice? Notice,
    bool TextFull,
    bool CanRestore);

/// <summary>One saved Pairing without its secret.</summary>
public sealed record PairingView(
    string Id,
    string Name,
    List<string> Capabilities,
    bool Connected);

/// <summary>The live six-digit/QR offer.</summary>
public sealed record PairingOfferView(
    string Uri,
    string Code,
    string CodeDisplay,
    string Host,
    int Port,
    long ExpiresInSecs,
    long ExpiresAtUnixMs);

/// <summary>A Client waiting for pairing consent.</summary>
public sealed record PendingPairingView(string Id, string ClientName, string Remote);

/// <summary>A Client waiting for takeover consent.</summary>
public sealed record TakeoverPendingView(
    string Id,
    string Requester,
    string ActiveClient,
    string Remote,
    long ExpiresInSecs,
    long ExpiresAtUnixMs);

/// <summary>Remembered autostart choice and the system change's progress.</summary>
public sealed record AutostartView(bool Enabled, string State, string? Message);

/// <summary>The accepted settings, as the core sees them.</summary>
public sealed record ConfigView(
    int Port,
    double Sensitivity,
    string HostLayout,
    bool Autostart,
    bool StartMinimized);

/// <summary>The complete truth the window displays.</summary>
public sealed record HostSnapshot(
    string Version,
    ListenerState Listener,
    string? Fingerprint,
    AdvertisementView Advertisement,
    SessionState Session,
    TextStateView Text,
    List<PairingView> Pairings,
    PairingOfferView? PairingOffer,
    PendingPairingView? PairingPending,
    TakeoverPendingView? TakeoverPending,
    AutostartView Autostart,
    ConfigView Config,
    Notice? ConfigWarning);

/// <summary>A decision the core already made, kept for the next page that needs it.</summary>
public sealed record PairingDecision(
    string Id,
    string ClientName,
    bool Approved,
    string ReasonCode,
    string? Reason);

/// <summary>A takeover decision the core already made.</summary>
public sealed record TakeoverDecision(string Id, string ClientName, bool Allowed, string? Reason);

/// <summary>One message from the Host core.</summary>
public abstract record HostMessage;

/// <summary>A message that belongs to the live feed and therefore carries a revision.</summary>
public abstract record RevisionedMessage(long Revision) : HostMessage;

public sealed record HelloOkMessage(int Proto) : HostMessage;

public sealed record ReplyMessage(int Proto, string Text) : HostMessage;

public sealed record ErrorMessage(int Proto, string Code, string Message) : HostMessage;

/// <summary>Show the window; <see cref="Focus"/> is false for a raise that must not steal focus.</summary>
public sealed record WindowShowMessage(int Proto, bool Focus) : HostMessage;

/// <summary>Bring one page to the front. Sent after <see cref="WindowShowMessage"/>.</summary>
public sealed record WindowNavigateMessage(int Proto, string Page) : HostMessage;

public sealed record SnapshotMessage(int Proto, long Revision, HostSnapshot State)
    : RevisionedMessage(Revision);

public sealed record ListenerChangedMessage(long Revision, ListenerState Listener)
    : RevisionedMessage(Revision);

public sealed record SessionChangedMessage(long Revision, SessionState Session)
    : RevisionedMessage(Revision);

public sealed record SessionEventMessage(
    long Revision,
    string Event,
    string ClientName,
    SessionState Session) : RevisionedMessage(Revision);

public sealed record TextChangedMessage(long Revision, TextStateView Text)
    : RevisionedMessage(Revision);

public sealed record PairingsChangedMessage(long Revision, List<PairingView> Pairings)
    : RevisionedMessage(Revision);

public sealed record PairingOfferChangedMessage(long Revision, PairingOfferView? Offer)
    : RevisionedMessage(Revision);

public sealed record PairingPendingChangedMessage(long Revision, PendingPairingView? Pending)
    : RevisionedMessage(Revision);

public sealed record PairingDecidedMessage(
    long Revision,
    string Id,
    string ClientName,
    bool Approved,
    string ReasonCode,
    string? Reason) : RevisionedMessage(Revision);

public sealed record TakeoverPendingChangedMessage(long Revision, TakeoverPendingView? Pending)
    : RevisionedMessage(Revision);

public sealed record TakeoverDecidedMessage(
    long Revision,
    string Id,
    string ClientName,
    bool Allowed,
    string? Reason) : RevisionedMessage(Revision);

public sealed record AutostartChangedMessage(long Revision, AutostartView Autostart)
    : RevisionedMessage(Revision);

public sealed record ConfigChangedMessage(long Revision, ConfigView Config)
    : RevisionedMessage(Revision);

public sealed record ConfigWarningChangedMessage(long Revision, Notice? Warning)
    : RevisionedMessage(Revision);

/// <summary>The accepted value of this client's <c>set</c>, with the whole config.</summary>
public sealed record SetAckMessage(int Proto, string Field, JsonElement Value, ConfigView Config)
    : HostMessage;

/// <summary>A config write failure. The accepted value is still in memory.</summary>
public sealed record ConfigErrorMessage(int Proto, string? Field, string Code, string Message)
    : HostMessage;

/// <summary>One message from a client, used by the fixture tests.</summary>
public sealed record ClientMessage(
    string Kind,
    int Proto,
    string? Field,
    JsonElement? Value,
    string? Id = null,
    string? Reason = null);

/// <summary>Parses the Host's newline-delimited JSON messages.</summary>
public static class HostMessageParser
{
    private static readonly JsonSerializerOptions Options =
        new(JsonSerializerDefaults.Web) { PropertyNameCaseInsensitive = true };

    /// <summary>Parse one line into a typed Host message.</summary>
    public static HostMessage Parse(string line)
    {
        using var document = JsonDocument.Parse(line);
        var root = document.RootElement;
        var kind = RequiredString(root, "kind");
        return kind switch
        {
            "hello_ok" => new HelloOkMessage(RequiredInt(root, "proto")),
            "reply" => new ReplyMessage(RequiredInt(root, "proto"), RequiredString(root, "text")),
            "error" => new ErrorMessage(
                RequiredInt(root, "proto"),
                RequiredString(root, "code"),
                RequiredString(root, "message")),
            "window_show" => new WindowShowMessage(
                RequiredInt(root, "proto"),
                RequiredBool(root, "focus")),
            "window_navigate" => new WindowNavigateMessage(
                RequiredInt(root, "proto"),
                RequiredString(root, "page")),
            "snapshot" => new SnapshotMessage(
                RequiredInt(root, "proto"),
                RequiredLong(root, "revision"),
                Deserialize<HostSnapshot>(root, "state")),
            "listener_changed" => new ListenerChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<ListenerState>(root, "listener")),
            "session_changed" => new SessionChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<SessionState>(root, "session")),
            "session_event" => new SessionEventMessage(
                RequiredLong(root, "revision"),
                RequiredString(root, "event"),
                RequiredString(root, "clientName"),
                Deserialize<SessionState>(root, "session")),
            "text_changed" => new TextChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<TextStateView>(root, "text")),
            "pairings_changed" => new PairingsChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<List<PairingView>>(root, "pairings")),
            "pairing_offer_changed" => new PairingOfferChangedMessage(
                RequiredLong(root, "revision"),
                Optional<PairingOfferView>(root, "offer")),
            "pairing_pending_changed" => new PairingPendingChangedMessage(
                RequiredLong(root, "revision"),
                Optional<PendingPairingView>(root, "pending")),
            "pairing_decided" => new PairingDecidedMessage(
                RequiredLong(root, "revision"),
                RequiredString(root, "id"),
                RequiredString(root, "clientName"),
                RequiredBool(root, "approved"),
                RequiredString(root, "reasonCode"),
                OptionalString(root, "reason")),
            "takeover_pending_changed" => new TakeoverPendingChangedMessage(
                RequiredLong(root, "revision"),
                Optional<TakeoverPendingView>(root, "pending")),
            "takeover_decided" => new TakeoverDecidedMessage(
                RequiredLong(root, "revision"),
                RequiredString(root, "id"),
                RequiredString(root, "clientName"),
                RequiredBool(root, "allowed"),
                OptionalString(root, "reason")),
            "autostart_changed" => new AutostartChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<AutostartView>(root, "autostart")),
            "config_changed" => new ConfigChangedMessage(
                RequiredLong(root, "revision"),
                Deserialize<ConfigView>(root, "config")),
            "config_warning_changed" => new ConfigWarningChangedMessage(
                RequiredLong(root, "revision"),
                Optional<Notice>(root, "warning")),
            "set_ack" => new SetAckMessage(
                RequiredInt(root, "proto"),
                RequiredString(root, "field"),
                RequiredProperty(root, "value").Clone(),
                Deserialize<ConfigView>(root, "config")),
            "config_error" => new ConfigErrorMessage(
                RequiredInt(root, "proto"),
                OptionalString(root, "field"),
                RequiredString(root, "code"),
                RequiredString(root, "message")),
            _ => throw new FormatException($"unknown Host message kind: {kind}"),
        };
    }

    internal static T Deserialize<T>(JsonElement root, string property) =>
        RequiredProperty(root, property).Deserialize<T>(Options)
        ?? throw new FormatException($"the {property} value is null");

    internal static T? Optional<T>(JsonElement root, string property)
        where T : class
    {
        var value = RequiredProperty(root, property);
        return value.ValueKind == JsonValueKind.Null ? null : value.Deserialize<T>(Options);
    }

    internal static string RequiredString(JsonElement element, string property) =>
        RequiredProperty(element, property).GetString()
        ?? throw new FormatException($"the {property} value is not a string");

    internal static string? OptionalString(JsonElement element, string property) =>
        element.TryGetProperty(property, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;

    internal static int RequiredInt(JsonElement element, string property) =>
        RequiredProperty(element, property).GetInt32();

    internal static long RequiredLong(JsonElement element, string property) =>
        RequiredProperty(element, property).GetInt64();

    internal static bool RequiredBool(JsonElement element, string property) =>
        RequiredProperty(element, property).GetBoolean();

    internal static JsonElement RequiredProperty(JsonElement element, string property)
    {
        if (!element.TryGetProperty(property, out var value))
        {
            throw new FormatException($"the message has no \"{property}\"");
        }
        return value;
    }
}

/// <summary>Parses a client message; used to check the shared client fixtures.</summary>
public static class ClientMessageParser
{
    private static readonly HashSet<string> Kinds =
    [
        "hello",
        "subscribe",
        "set",
        "show",
        "status",
        "pair",
        "disconnect",
        "text_open",
        "quit",
        "window_visible",
        "pairing_start",
        "pairing_cancel",
        "pairing_approve",
        "pairing_deny",
        "pairing_revoke",
        "takeover_allow",
        "takeover_deny",
    ];

    /// <summary>Parse one client line, refusing an unknown kind.</summary>
    public static ClientMessage Parse(string line)
    {
        using var document = JsonDocument.Parse(line);
        var root = document.RootElement;
        var kind = HostMessageParser.RequiredString(root, "kind");
        if (!Kinds.Contains(kind))
        {
            throw new FormatException($"unknown client message kind: {kind}");
        }
        var field = HostMessageParser.OptionalString(root, "field");
        JsonElement? value = root.TryGetProperty("value", out var element)
            ? element.Clone()
            : null;
        var id = HostMessageParser.OptionalString(root, "id");
        var reason = HostMessageParser.OptionalString(root, "reason");
        if (kind == "set" && (field is null || value is null))
        {
            throw new FormatException("a set needs a field and a value");
        }
        if ((kind is "pairing_approve" or "pairing_deny"
            or "pairing_revoke" or "takeover_allow" or "takeover_deny")
            && id is null)
        {
            throw new FormatException($"{kind} needs an id");
        }
        return new ClientMessage(
            kind,
            HostMessageParser.RequiredInt(root, "proto"),
            field,
            value,
            id,
            reason);
    }
}

/// <summary>The JSON lines this window sends.</summary>
public static class ClientMessages
{
    private static readonly JsonSerializerOptions Options = new(JsonSerializerDefaults.Web);

    /// <summary>A one-word command for the current protocol version.</summary>
    public static string Command(string kind) =>
        JsonSerializer.Serialize(new CommandLine(ProtocolVersion.Current, kind), Options);

    /// <summary>A field-level <c>set</c> for the current protocol version.</summary>
    public static string Set(string field, object? value) =>
        JsonSerializer.Serialize(new SetLine(ProtocolVersion.Current, "set", field, value), Options);

    /// <summary>Create (or replace) the one-time pairing offer.</summary>
    public static string PairingStart() => Command("pairing_start");

    /// <summary>Cancel the live pairing offer.</summary>
    public static string PairingCancel() => Command("pairing_cancel");

    /// <summary>Approve one pending pairing request.</summary>
    public static string PairingApprove(string id) =>
        JsonSerializer.Serialize(
            new IdLine(ProtocolVersion.Current, "pairing_approve", id),
            Options);

    /// <summary>Deny one pending pairing request with a stable reason code.</summary>
    public static string PairingDeny(string id, string? reason) =>
        JsonSerializer.Serialize(
            new DenyLine(ProtocolVersion.Current, "pairing_deny", id, reason),
            Options);

    /// <summary>Remove one saved Pairing and close its live Session.</summary>
    public static string PairingRevoke(string id) =>
        JsonSerializer.Serialize(
            new IdLine(ProtocolVersion.Current, "pairing_revoke", id),
            Options);

    /// <summary>Allow one pending takeover request.</summary>
    public static string TakeoverAllow(string id) =>
        JsonSerializer.Serialize(
            new IdLine(ProtocolVersion.Current, "takeover_allow", id),
            Options);

    /// <summary>Deny one pending takeover request with an English reason.</summary>
    public static string TakeoverDeny(string id, string? reason) =>
        JsonSerializer.Serialize(
            new DenyLine(ProtocolVersion.Current, "takeover_deny", id, reason),
            Options);

    /// <summary>Report whether the window is shown and not minimized.</summary>
    public static string WindowVisible(bool visible) =>
        JsonSerializer.Serialize(
            new WindowVisibleLine(ProtocolVersion.Current, "window_visible", visible),
            Options);

    private sealed record CommandLine(int Proto, string Kind);

    private sealed record SetLine(int Proto, string Kind, string Field, object? Value);

    private sealed record IdLine(int Proto, string Kind, string Id);

    private sealed record DenyLine(int Proto, string Kind, string Id, string? Reason);

    private sealed record WindowVisibleLine(int Proto, string Kind, bool Visible);
}
