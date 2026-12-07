using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Text.Json;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The Settings projection. Values shown are the core's accepted config; a
/// value the person changed is displayed optimistically only until the core's
/// <c>set_ack</c> or the next snapshot replaces it.
///
/// Dragging the sensitivity slider calls <see cref="DraftSensitivity"/>, which
/// never sends anything. <see cref="CommitSensitivityAsync"/> sends exactly one
/// <c>set</c> when the drag settles; the core's settle-based debounce remains
/// the authority for the file write.
/// </summary>
public sealed class SettingsViewModel : INotifyPropertyChanged, IHostMessageSink
{
    /// <summary>The layouts the core offers. Nothing else is invented here.</summary>
    public static readonly IReadOnlyList<string> HostLayouts =
        ["us", "uk", "de", "fr", "es", "ru", "se"];

    private static readonly string[] PropertyNames =
    [
        nameof(Accepted),
        nameof(DisplayedPort),
        nameof(DisplayedSensitivity),
        nameof(DisplayedHostLayout),
        nameof(DisplayedAutostart),
        nameof(DisplayedStartMinimized),
        nameof(LivePort),
        nameof(ConfiguredPort),
        nameof(IsListening),
        nameof(RestartRequired),
        nameof(PortSource),
        nameof(UsesPortOverride),
        nameof(OverridePort),
        nameof(AutostartState),
        nameof(AutostartApplying),
        nameof(AutostartFailureMessage),
        nameof(HasAutostartFailure),
        nameof(LastErrorCode),
        nameof(LastErrorMessage),
        nameof(HasError),
        nameof(ConfigWarning),
        nameof(HasConfigWarning),
    ];

    private readonly Dictionary<string, JsonElement> _pending = [];
    private ConfigView? _accepted;
    private ListenerState? _listener;
    private AutostartView? _autostart;
    private Notice? _configWarning;
    private string? _lastErrorCode;
    private string? _lastErrorMessage;
    private double? _sensitivityDraft;

    public event PropertyChangedEventHandler? PropertyChanged;

    public ConfigView? Accepted => _accepted;

    public int DisplayedPort => PendingInt(ConfigFields.Port) ?? _accepted?.Port ?? 0;

    public double DisplayedSensitivity =>
        _sensitivityDraft ?? PendingDouble(ConfigFields.Sensitivity) ?? _accepted?.Sensitivity ?? 0;

    public string DisplayedHostLayout =>
        PendingString(ConfigFields.HostLayout) ?? _accepted?.HostLayout ?? string.Empty;

    /// <summary>
    /// The switch reads the autostart section, not the ack: a failed login
    /// entry reverts there before the window's own <c>set</c> reply may arrive.
    /// </summary>
    public bool DisplayedAutostart =>
        PendingBool(ConfigFields.Autostart) ?? _autostart?.Enabled ?? _accepted?.Autostart ?? false;

    public bool DisplayedStartMinimized =>
        PendingBool(ConfigFields.StartMinimized) ?? _accepted?.StartMinimized ?? false;

    /// <summary>The port the listener is using right now.</summary>
    public int LivePort => _listener?.Port ?? _accepted?.Port ?? 0;

    /// <summary>The port the core will use after a restart.</summary>
    public int ConfiguredPort => _listener?.ConfiguredPort ?? _accepted?.Port ?? 0;

    public bool IsListening => _listener?.Listening ?? false;

    public bool RestartRequired => _listener?.RestartRequired ?? false;

    public string PortSource => _listener?.PortSource ?? string.Empty;

    /// <summary>This run used <c>--port</c>, so the saved value is not live.</summary>
    public bool UsesPortOverride => PortSource == "override";

    public int? OverridePort => _listener?.OverridePort;

    public string AutostartState => _autostart?.State ?? "idle";

    public bool AutostartApplying => AutostartState == "applying";

    public string? AutostartFailureMessage =>
        _autostart is { State: "failed" } autostart ? autostart.Message : null;

    public bool HasAutostartFailure => AutostartFailureMessage is not null;

    public string? LastErrorCode => _lastErrorCode;

    public string? LastErrorMessage => _lastErrorMessage;

    public bool HasError => _lastErrorCode is not null;

    public Notice? ConfigWarning => _configWarning;

    public bool HasConfigWarning => ConfigWarning is not null;

    /// <summary>Take the sections of a live projection.</summary>
    public void ApplyState(HostState state)
    {
        if (state.Config is not null)
        {
            _accepted = state.Config;
        }
        _listener = state.Listener;
        _autostart = state.Autostart;
        _configWarning = state.ConfigWarning;
        RaiseAll();
    }

    /// <summary>Take the whole accepted config, for example from a snapshot.</summary>
    public void ApplyConfig(ConfigView config)
    {
        _accepted = config;
        _pending.Clear();
        _sensitivityDraft = null;
        RaiseAll();
    }

    /// <summary>Apply one wire message; the bridge calls this for every delta.</summary>
    public void ApplyMessage(HostMessage message)
    {
        switch (message)
        {
            case SnapshotMessage snapshot:
                _accepted = snapshot.State.Config;
                _listener = snapshot.State.Listener;
                _autostart = snapshot.State.Autostart;
                _configWarning = snapshot.State.ConfigWarning;
                _pending.Clear();
                _sensitivityDraft = null;
                _lastErrorCode = null;
                _lastErrorMessage = null;
                RaiseAll();
                break;

            case SetAckMessage ack:
                _pending.Remove(ack.Field);
                _accepted = ack.Config;
                _lastErrorCode = null;
                _lastErrorMessage = null;
                RaiseAll();
                break;

            case ConfigErrorMessage error:
                ApplyConfigError(error.Code, error.Message);
                break;

            case ErrorMessage error:
                // A rejected set (unknown_field / invalid_value) must revert
                // the optimistic value instead of leaving it on screen.
                _pending.Clear();
                _sensitivityDraft = null;
                ApplyConfigError(error.Code, error.Message);
                break;

            case ListenerChangedMessage changed:
                _listener = changed.Listener;
                RaisePort();
                break;

            case AutostartChangedMessage changed:
                _autostart = changed.Autostart;
                RaiseAutostart();
                break;

            case ConfigChangedMessage changed:
                _accepted = changed.Config;
                ClearError();
                RaiseAll();
                break;

            case ConfigWarningChangedMessage changed:
                _configWarning = changed.Warning;
                Raise(nameof(ConfigWarning));
                Raise(nameof(HasConfigWarning));
                break;
        }
    }

    /// <summary>Show an edit before the core has confirmed it.</summary>
    public void SetOptimistic(string field, JsonElement value)
    {
        _pending[field] = value.Clone();
        RaiseFor(field);
    }

    public void SetPortOptimistic(int port)
    {
        using var document = JsonDocument.Parse(port.ToString(System.Globalization.CultureInfo.InvariantCulture));
        SetOptimistic(ConfigFields.Port, document.RootElement.Clone());
    }

    public void SetSensitivityOptimistic(double sensitivity)
    {
        using var document = JsonDocument.Parse(
            sensitivity.ToString("R", System.Globalization.CultureInfo.InvariantCulture));
        SetOptimistic(ConfigFields.Sensitivity, document.RootElement.Clone());
    }

    public void SetHostLayoutOptimistic(string layout) =>
        SetOptimistic(ConfigFields.HostLayout, JsonSerializer.SerializeToElement(layout));

    public void SetAutostartOptimistic(bool enabled) =>
        SetOptimistic(ConfigFields.Autostart, JsonSerializer.SerializeToElement(enabled));

    public void SetStartMinimizedOptimistic(bool minimized) =>
        SetOptimistic(ConfigFields.StartMinimized, JsonSerializer.SerializeToElement(minimized));

    /// <summary>Remember a slider frame without sending anything.</summary>
    public void DraftSensitivity(double sensitivity)
    {
        _sensitivityDraft = sensitivity;
        Raise(nameof(DisplayedSensitivity));
    }

    /// <summary>
    /// Send the settled slider value exactly once. Returns <c>false</c> when no
    /// drag is pending, so a release without movement writes nothing.
    /// </summary>
    public async Task<bool> CommitSensitivityAsync(
        Func<string, object?, Task> send,
        CancellationToken cancellationToken = default)
    {
        if (_sensitivityDraft is not { } sensitivity)
        {
            return false;
        }
        _sensitivityDraft = null;
        cancellationToken.ThrowIfCancellationRequested();
        SetSensitivityOptimistic(sensitivity);
        await send(ConfigFields.Sensitivity, sensitivity).ConfigureAwait(false);
        return true;
    }

    /// <summary>The core accepted a value: display its own echo, not ours.</summary>
    public void ApplyAck(string field, JsonElement value, ConfigView config)
    {
        _pending.Remove(field);
        _accepted = config;
        _lastErrorCode = null;
        _lastErrorMessage = null;
        RaiseAll();
    }

    public void ApplyConfigError(string code, string message)
    {
        _lastErrorCode = code;
        _lastErrorMessage = message;
        Raise(nameof(LastErrorCode));
        Raise(nameof(LastErrorMessage));
        Raise(nameof(HasError));
    }

    public void ClearError()
    {
        if (_lastErrorCode is null)
        {
            return;
        }
        _lastErrorCode = null;
        _lastErrorMessage = null;
        Raise(nameof(LastErrorCode));
        Raise(nameof(LastErrorMessage));
        Raise(nameof(HasError));
    }

    private JsonElement? Pending(string field) =>
        _pending.TryGetValue(field, out var value) ? value : null;

    private int? PendingInt(string field) =>
        Pending(field) is { ValueKind: JsonValueKind.Number } value && value.TryGetInt32(out var parsed)
            ? parsed
            : null;

    private double? PendingDouble(string field) =>
        Pending(field) is { ValueKind: JsonValueKind.Number } value && value.TryGetDouble(out var parsed)
            ? parsed
            : null;

    private string? PendingString(string field) =>
        Pending(field) is { ValueKind: JsonValueKind.String } value ? value.GetString() : null;

    private bool? PendingBool(string field) => Pending(field) switch
    {
        { ValueKind: JsonValueKind.True } => true,
        { ValueKind: JsonValueKind.False } => false,
        _ => null,
    };

    private void RaisePort()
    {
        Raise(nameof(DisplayedPort));
        Raise(nameof(LivePort));
        Raise(nameof(ConfiguredPort));
        Raise(nameof(IsListening));
        Raise(nameof(RestartRequired));
        Raise(nameof(PortSource));
        Raise(nameof(UsesPortOverride));
        Raise(nameof(OverridePort));
    }

    private void RaiseAutostart()
    {
        Raise(nameof(DisplayedAutostart));
        Raise(nameof(AutostartState));
        Raise(nameof(AutostartApplying));
        Raise(nameof(AutostartFailureMessage));
        Raise(nameof(HasAutostartFailure));
    }

    private void RaiseFor(string field)
    {
        switch (field)
        {
            case ConfigFields.Port:
                Raise(nameof(DisplayedPort));
                break;
            case ConfigFields.Sensitivity:
                Raise(nameof(DisplayedSensitivity));
                break;
            case ConfigFields.HostLayout:
                Raise(nameof(DisplayedHostLayout));
                break;
            case ConfigFields.Autostart:
                Raise(nameof(DisplayedAutostart));
                break;
            case ConfigFields.StartMinimized:
                Raise(nameof(DisplayedStartMinimized));
                break;
            default:
                RaiseAll();
                break;
        }
    }

    private void RaiseAll()
    {
        foreach (var name in PropertyNames)
        {
            Raise(name);
        }
    }

    private void Raise([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
