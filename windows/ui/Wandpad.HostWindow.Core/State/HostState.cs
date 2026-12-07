using Wandpad.HostWindow.Core.Ipc;

namespace Wandpad.HostWindow.Core.State;

/// <summary>
/// The connection's state, in a form the window can render. <see cref="Code"/>
/// is a stable code the view layer maps to a resource; <see cref="Message"/>
/// carries the core's English fallback when there is one.
/// </summary>
public enum HostConnectionState
{
    /// <summary>The window is looking for the Host.</summary>
    Connecting,

    /// <summary>The core was launched and the window is waiting for its channel.</summary>
    StartingCore,

    /// <summary>The handshake completed and the feed is live.</summary>
    Connected,

    /// <summary>The Host is not there: it was never running, or it stopped.</summary>
    Stopped,

    /// <summary>The Host refused this window, usually a protocol mismatch.</summary>
    Refused,

    /// <summary>The core executable could not be started or never answered.</summary>
    StartFailed,
}

/// <summary>The current connection state and how to describe it.</summary>
public sealed record HostConnectionStatus(
    HostConnectionState State,
    string? Code = null,
    string? Message = null,
    string? CorePath = null)
{
    public static readonly HostConnectionStatus Connecting =
        new(HostConnectionState.Connecting, "host_connecting");

    public static readonly HostConnectionStatus Connected =
        new(HostConnectionState.Connected);

    public static HostConnectionStatus NotRunning() =>
        new(HostConnectionState.Stopped, "host_not_running");

    public static HostConnectionStatus Stopped() =>
        new(HostConnectionState.Stopped, "host_stopped");

    public static HostConnectionStatus Refused(string code, string message) =>
        new(HostConnectionState.Refused, code, message);

    /// <summary>The core was started; the window is waiting for its pipe.</summary>
    public static HostConnectionStatus StartingCore(string corePath) =>
        new(HostConnectionState.StartingCore, "host_starting", null, corePath);

    /// <summary>The core could not be started, or never opened its channel.</summary>
    public static HostConnectionStatus StartFailed(string corePath, string message) =>
        new(HostConnectionState.StartFailed, "host_start_failed", message, corePath);

    /// <summary>Whether the window should offer to close itself.</summary>
    public bool OffersClose => State
        is HostConnectionState.Stopped
        or HostConnectionState.Refused
        or HostConnectionState.StartFailed;
}

/// <summary>
/// The window's copy of the core's state. Immutable sections are replaced
/// wholesale; a snapshot replaces everything. Every delta from one core refresh
/// shares that refresh's revision, so anything strictly older than the last
/// applied revision is dropped while the rest of the batch still applies.
/// </summary>
public sealed class HostState
{
    public bool HasSnapshot { get; private set; }

    public long Revision { get; private set; } = -1;

    public string? Version { get; private set; }

    public ListenerState? Listener { get; private set; }

    public string? Fingerprint { get; private set; }

    public AdvertisementView? Advertisement { get; private set; }

    public SessionState? Session { get; private set; }

    public TextStateView? Text { get; private set; }

    public IReadOnlyList<PairingView> Pairings { get; private set; } = [];

    public PairingOfferView? PairingOffer { get; private set; }

    public PendingPairingView? PairingPending { get; private set; }

    public TakeoverPendingView? TakeoverPending { get; private set; }

    public AutostartView? Autostart { get; private set; }

    public ConfigView? Config { get; private set; }

    public Notice? ConfigWarning { get; private set; }

    public Notice? ConfigError { get; private set; }

    /// <summary>A rejected command, such as an unknown field or invalid value.</summary>
    public Notice? CommandError { get; private set; }

    public string? LastSessionEvent { get; private set; }

    public string? LastSessionEventClient { get; private set; }

    public PairingDecision? LastPairingDecision { get; private set; }

    public TakeoverDecision? LastTakeoverDecision { get; private set; }

    /// <summary>
    /// Apply one message. Returns <c>false</c> when the message changed
    /// nothing: a stale delta, a delta that arrived before the snapshot, or a
    /// message type the projection does not hold.
    /// </summary>
    public bool Apply(HostMessage message)
    {
        switch (message)
        {
            case SnapshotMessage snapshot:
                ApplySnapshot(snapshot.State);
                Revision = snapshot.Revision;
                HasSnapshot = true;
                return true;

            // One core refresh stamps every section it changed with the same
            // revision, so an equal revision is the rest of the current batch,
            // not a stale message. Only a strictly older revision is stale.
            case RevisionedMessage revisioned when !HasSnapshot || revisioned.Revision < Revision:
                return false;

            case ListenerChangedMessage changed:
                Listener = changed.Listener;
                Revision = changed.Revision;
                return true;

            case SessionChangedMessage changed:
                Session = changed.Session;
                Revision = changed.Revision;
                return true;

            case SessionEventMessage changed:
                Session = changed.Session;
                LastSessionEvent = changed.Event;
                LastSessionEventClient = changed.ClientName;
                Revision = changed.Revision;
                return true;

            case TextChangedMessage changed:
                Text = changed.Text;
                Revision = changed.Revision;
                return true;

            case PairingsChangedMessage changed:
                Pairings = changed.Pairings;
                Revision = changed.Revision;
                return true;

            case PairingOfferChangedMessage changed:
                PairingOffer = changed.Offer;
                Revision = changed.Revision;
                return true;

            case PairingPendingChangedMessage changed:
                PairingPending = changed.Pending;
                Revision = changed.Revision;
                return true;

            case PairingDecidedMessage changed:
                LastPairingDecision = new PairingDecision(
                    changed.Id,
                    changed.ClientName,
                    changed.Approved,
                    changed.ReasonCode,
                    changed.Reason);
                if (PairingPending?.Id == changed.Id)
                {
                    PairingPending = null;
                }
                Revision = changed.Revision;
                return true;

            case TakeoverPendingChangedMessage changed:
                TakeoverPending = changed.Pending;
                Revision = changed.Revision;
                return true;

            case TakeoverDecidedMessage changed:
                LastTakeoverDecision = new TakeoverDecision(
                    changed.Id,
                    changed.ClientName,
                    changed.Allowed,
                    changed.Reason);
                if (TakeoverPending?.Id == changed.Id)
                {
                    TakeoverPending = null;
                }
                Revision = changed.Revision;
                return true;

            case AutostartChangedMessage changed:
                Autostart = changed.Autostart;
                Revision = changed.Revision;
                return true;

            case ConfigChangedMessage changed:
                Config = changed.Config;
                Revision = changed.Revision;
                return true;

            case ConfigWarningChangedMessage changed:
                ConfigWarning = changed.Warning;
                Revision = changed.Revision;
                return true;

            case SetAckMessage changed:
                Config = changed.Config;
                ConfigError = null;
                CommandError = null;
                return true;

            case ConfigErrorMessage changed:
                ConfigError = Notice.Plain(changed.Code, changed.Message);
                return true;

            case ErrorMessage changed:
                CommandError = Notice.Plain(changed.Code, changed.Message);
                return true;

            default:
                return false;
        }
    }

    /// <summary>
    /// A shallow copy for handing to a UI thread. Sections are never mutated in
    /// place, only replaced, so sharing them is safe.
    /// </summary>
    public HostState Clone() => (HostState)MemberwiseClone();

    private void ApplySnapshot(HostSnapshot snapshot)
    {
        Version = snapshot.Version;
        Listener = snapshot.Listener;
        Fingerprint = snapshot.Fingerprint;
        Advertisement = snapshot.Advertisement;
        Session = snapshot.Session;
        Text = snapshot.Text;
        Pairings = snapshot.Pairings;
        PairingOffer = snapshot.PairingOffer;
        PairingPending = snapshot.PairingPending;
        TakeoverPending = snapshot.TakeoverPending;
        Autostart = snapshot.Autostart;
        Config = snapshot.Config;
        ConfigWarning = snapshot.ConfigWarning;
        ConfigError = null;
        CommandError = null;
    }
}
