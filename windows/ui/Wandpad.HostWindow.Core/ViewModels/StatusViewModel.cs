using System.ComponentModel;
using System.Runtime.CompilerServices;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>Where a state sink gets its updates.</summary>
public interface IHostStateSink
{
    void ApplyState(HostState state);

    void ApplyConnection(HostConnectionStatus status);
}

/// <summary>
/// Receives the individual wire messages in addition to the projected state.
/// Settings need the typed <c>set_ack</c> and error moments; the state alone
/// cannot say which field the core just confirmed.
/// </summary>
public interface IHostMessageSink
{
    void ApplyMessage(HostMessage message);
}

/// <summary>
/// The Status page's projection of the core's state. It exposes only codes and
/// data; the view layer turns codes into `.resw` strings, falling back to the
/// core's English text.
/// </summary>
public sealed class StatusViewModel : INotifyPropertyChanged, IHostStateSink
{
    private static readonly string[] PropertyNames =
    [
        nameof(HasSnapshot),
        nameof(HostVersion),
        nameof(Port),
        nameof(IsListening),
        nameof(ListenerPortSource),
        nameof(RestartRequired),
        nameof(Fingerprint),
        nameof(HasFingerprint),
        nameof(SessionSummary),
        nameof(ActiveClient),
        nameof(HasActiveClient),
        nameof(TextLabel),
        nameof(TextStateCode),
        nameof(TextFull),
        nameof(TextNotice),
        nameof(CanRestore),
        nameof(ShowTextAction),
        nameof(ShowFullTextNotice),
        nameof(PairingPending),
        nameof(HasPairingPending),
        nameof(TakeoverPending),
        nameof(HasTakeoverPending),
        nameof(AutostartFailureMessage),
        nameof(HasAutostartFailure),
        nameof(ConfigWarning),
        nameof(HasConfigWarning),
        nameof(ConfigError),
        nameof(HasConfigError),
        nameof(Connection),
        nameof(IsConnecting),
        nameof(IsStartingCore),
        nameof(IsConnected),
        nameof(IsHostStopped),
        nameof(IsConnectionRefused),
        nameof(IsStartFailed),
        nameof(IsConnectionProblem),
        nameof(OffersClose),
        nameof(ConnectionCode),
        nameof(ConnectionMessage),
        nameof(CorePath),
    ];

    private HostState _state = new();
    private HostConnectionStatus _connection = HostConnectionStatus.Connecting;

    public event PropertyChangedEventHandler? PropertyChanged;

    public HostState State => _state;

    public HostConnectionStatus Connection => _connection;

    public bool HasSnapshot => _state.HasSnapshot;

    public string? HostVersion => _state.Version;

    public int Port => _state.Listener?.Port ?? 0;

    public bool IsListening => _state.Listener?.Listening ?? false;

    public string ListenerPortSource => _state.Listener?.PortSource ?? string.Empty;

    public bool RestartRequired => _state.Listener?.RestartRequired ?? false;

    public string? Fingerprint => _state.Fingerprint;

    public bool HasFingerprint => !string.IsNullOrEmpty(_state.Fingerprint);

    public string SessionSummary => _state.Session?.Summary ?? string.Empty;

    public string? ActiveClient => _state.Session?.ActiveClient;

    public bool HasActiveClient => !string.IsNullOrEmpty(ActiveClient);

    public string TextLabel => _state.Text?.Label ?? string.Empty;

    public string TextStateCode => _state.Text?.State ?? string.Empty;

    public bool TextFull => _state.Text?.TextFull ?? false;

    public Notice? TextNotice => _state.Text?.Notice;

    public bool CanRestore => _state.Text?.CanRestore ?? false;

    /// <summary>The Restore/Grant action exists only when the core offers it.</summary>
    public bool ShowTextAction => CanRestore;

    /// <summary>The banner appears when full text is not available or is being explained.</summary>
    public bool ShowFullTextNotice =>
        _state.Text is { } text && (!text.TextFull || text.Notice is not null);

    public PendingPairingView? PairingPending => _state.PairingPending;

    public bool HasPairingPending => PairingPending is not null;

    public TakeoverPendingView? TakeoverPending => _state.TakeoverPending;

    public bool HasTakeoverPending => TakeoverPending is not null;

    public string? AutostartFailureMessage =>
        _state.Autostart is { State: "failed" } autostart ? autostart.Message : null;

    public bool HasAutostartFailure => AutostartFailureMessage is not null;

    public Notice? ConfigWarning => _state.ConfigWarning;

    public bool HasConfigWarning => ConfigWarning is not null;

    public Notice? ConfigError => _state.ConfigError;

    public bool HasConfigError => ConfigError is not null;

    public bool IsConnecting => _connection.State == HostConnectionState.Connecting;

    public bool IsStartingCore => _connection.State == HostConnectionState.StartingCore;

    public bool IsConnected => _connection.State == HostConnectionState.Connected;

    public bool IsHostStopped => _connection.State == HostConnectionState.Stopped;

    public bool IsConnectionRefused => _connection.State == HostConnectionState.Refused;

    public bool IsStartFailed => _connection.State == HostConnectionState.StartFailed;

    /// <summary>
    /// The Host is not reachable: it stopped, refused this window or could not
    /// be started. This is the state the shell must surface on the Status page;
    /// Connecting and StartingCore are transient and stay on the current page.
    /// </summary>
    public bool IsHostUnavailable => IsHostStopped || IsConnectionRefused || IsStartFailed;

    public bool IsConnectionProblem =>
        IsConnecting || IsStartingCore || IsHostStopped || IsConnectionRefused || IsStartFailed;

    public bool OffersClose => _connection.OffersClose;

    public string? ConnectionCode => _connection.Code;

    public string? ConnectionMessage => _connection.Message;

    public string? CorePath => _connection.CorePath;

    public void ApplyState(HostState state)
    {
        _state = state;
        foreach (var name in PropertyNames)
        {
            Raise(name);
        }
    }

    public void ApplyConnection(HostConnectionStatus status)
    {
        _connection = status;
        Raise(nameof(Connection));
        Raise(nameof(IsConnecting));
        Raise(nameof(IsStartingCore));
        Raise(nameof(IsConnected));
        Raise(nameof(IsHostStopped));
        Raise(nameof(IsConnectionRefused));
        Raise(nameof(IsStartFailed));
        Raise(nameof(IsHostUnavailable));
        Raise(nameof(IsConnectionProblem));
        Raise(nameof(OffersClose));
        Raise(nameof(ConnectionCode));
        Raise(nameof(ConnectionMessage));
        Raise(nameof(CorePath));
    }

    private void Raise([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
