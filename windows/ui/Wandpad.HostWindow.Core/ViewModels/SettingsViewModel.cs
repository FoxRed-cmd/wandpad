using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Text.Json;
using Wandpad.HostWindow.Core.Ipc;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The settings edits the window may show optimistically. A value the person
/// changed is displayed immediately, then replaced by the core's <c>set_ack</c>
/// echo, so the window never keeps a value the core rejected.
/// </summary>
public sealed class SettingsViewModel : INotifyPropertyChanged
{
    private readonly Dictionary<string, JsonElement> _pending = [];
    private ConfigView? _accepted;
    private string? _lastErrorCode;
    private string? _lastErrorMessage;

    public event PropertyChangedEventHandler? PropertyChanged;

    public ConfigView? Accepted => _accepted;

    public int DisplayedPort => PendingInt("port") ?? _accepted?.Port ?? 0;

    public double DisplayedSensitivity => PendingDouble("sensitivity") ?? _accepted?.Sensitivity ?? 0;

    public string DisplayedHostLayout => PendingString("host_layout") ?? _accepted?.HostLayout ?? string.Empty;

    public bool DisplayedAutostart => PendingBool("autostart") ?? _accepted?.Autostart ?? false;

    public bool DisplayedStartMinimized => PendingBool("start_minimized") ?? _accepted?.StartMinimized ?? false;

    public string? LastErrorCode => _lastErrorCode;

    public string? LastErrorMessage => _lastErrorMessage;

    /// <summary>Take the whole accepted config, for example from a snapshot.</summary>
    public void ApplyConfig(ConfigView config)
    {
        _accepted = config;
        _pending.Clear();
        RaiseAll();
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
        SetOptimistic("port", document.RootElement.Clone());
    }

    public void SetSensitivityOptimistic(double sensitivity)
    {
        using var document = JsonDocument.Parse(
            sensitivity.ToString("R", System.Globalization.CultureInfo.InvariantCulture));
        SetOptimistic("sensitivity", document.RootElement.Clone());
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

    private void RaiseFor(string field)
    {
        switch (field)
        {
            case "port":
                Raise(nameof(DisplayedPort));
                break;
            case "sensitivity":
                Raise(nameof(DisplayedSensitivity));
                break;
            case "host_layout":
                Raise(nameof(DisplayedHostLayout));
                break;
            case "autostart":
                Raise(nameof(DisplayedAutostart));
                break;
            case "start_minimized":
                Raise(nameof(DisplayedStartMinimized));
                break;
            default:
                RaiseAll();
                break;
        }
    }

    private void RaiseAll()
    {
        Raise(nameof(Accepted));
        Raise(nameof(DisplayedPort));
        Raise(nameof(DisplayedSensitivity));
        Raise(nameof(DisplayedHostLayout));
        Raise(nameof(DisplayedAutostart));
        Raise(nameof(DisplayedStartMinimized));
        Raise(nameof(LastErrorCode));
        Raise(nameof(LastErrorMessage));
    }

    private void Raise([CallerMemberName] string? name = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
