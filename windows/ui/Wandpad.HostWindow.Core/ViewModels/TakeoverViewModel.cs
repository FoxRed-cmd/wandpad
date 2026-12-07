using System.ComponentModel;
using System.Runtime.CompilerServices;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The takeover consent projection. The dialog names the requester and the
/// current client; Allow and Deny only send the typed command. The core still
/// owns the 30-second deadline, the one-request rule and the rate limit, and
/// the resulting state arrives as deltas.
/// </summary>
public sealed class TakeoverViewModel : INotifyPropertyChanged
{
    private static readonly string[] PropertyNames =
    [
        nameof(Pending),
        nameof(HasPending),
        nameof(Decision),
        nameof(HasDecision),
        nameof(Failure),
        nameof(HasFailure),
    ];

    private ITakeoverCommands? _commands;
    private TakeoverPendingView? _pending;
    private TakeoverDecision? _decision;
    private string? _lastDecisionKey;
    private Notice? _failure;

    public TakeoverViewModel(ITakeoverCommands? commands = null)
    {
        _commands = commands;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>The bridge, or a recorder in tests.</summary>
    public ITakeoverCommands? Commands
    {
        get => _commands;
        set => _commands = value;
    }

    public TakeoverPendingView? Pending => _pending;

    public bool HasPending => _pending is not null;

    public TakeoverDecision? Decision => _decision;

    public bool HasDecision => _decision is not null;

    /// <summary>A refused Allow/Deny, as a stable code plus the core's sentence.</summary>
    public Notice? Failure => _failure;

    public bool HasFailure => _failure is not null;

    /// <summary>Take the core's whole state; the pending request is authoritative.</summary>
    public void ApplyState(HostState state)
    {
        _pending = state.TakeoverPending;

        if (state.LastTakeoverDecision is { } decision)
        {
            var key = $"{decision.Id}|{decision.Allowed}|{decision.Reason}";
            if (key != _lastDecisionKey)
            {
                _lastDecisionKey = key;
                _decision = decision;
            }
        }

        RaiseAll();
    }

    /// <summary>Allow the request the user is looking at.</summary>
    public Task AllowAsync(string id, CancellationToken cancellationToken = default) =>
        RunAsync(commands => commands.AllowTakeoverAsync(id, cancellationToken));

    /// <summary>Deny the request; the core tells the requester why.</summary>
    public Task DenyAsync(
        string id,
        string? reason = null,
        CancellationToken cancellationToken = default) =>
        RunAsync(commands => commands.DenyTakeoverAsync(id, reason, cancellationToken));

    public void ClearFailure()
    {
        if (_failure is null)
        {
            return;
        }
        _failure = null;
        Raise(nameof(Failure));
        Raise(nameof(HasFailure));
    }

    private async Task RunAsync(Func<ITakeoverCommands, Task<CommandResult>> run)
    {
        var commands = _commands;
        if (commands is null)
        {
            return;
        }

        var result = await run(commands);
        _failure = result.Ok
            ? null
            : Notice.Plain(result.Code ?? "takeover_failed", result.Message ?? string.Empty);
        Raise(nameof(Failure));
        Raise(nameof(HasFailure));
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
