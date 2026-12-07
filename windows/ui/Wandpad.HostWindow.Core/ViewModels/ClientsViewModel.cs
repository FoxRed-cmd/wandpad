using System.ComponentModel;
using System.Runtime.CompilerServices;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.ViewModels;

/// <summary>
/// The Clients page's projection of every saved Pairing, with its capabilities
/// and live connected state. Revoke is deliberately two-step: <see cref="RequestRevoke"/>
/// only remembers the choice, and nothing reaches the core until
/// <see cref="ConfirmRevokeAsync"/> is called from the confirmation dialog.
/// </summary>
public sealed class ClientsViewModel : INotifyPropertyChanged
{
    private static readonly string[] PropertyNames =
    [
        nameof(Pairings),
        nameof(HasPairings),
        nameof(PendingRevoke),
        nameof(HasPendingRevoke),
        nameof(Failure),
        nameof(HasFailure),
    ];

    private IPairingAdminCommands? _commands;
    private IReadOnlyList<PairingView> _pairings = [];
    private PairingView? _pendingRevoke;
    private Notice? _failure;

    public ClientsViewModel(IPairingAdminCommands? commands = null)
    {
        _commands = commands;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>The bridge, or a recorder in tests.</summary>
    public IPairingAdminCommands? Commands
    {
        get => _commands;
        set => _commands = value;
    }

    /// <summary>Every saved Pairing, never its secret.</summary>
    public IReadOnlyList<PairingView> Pairings => _pairings;

    public bool HasPairings => _pairings.Count > 0;

    /// <summary>The Pairing a confirmation dialog is asking about.</summary>
    public PairingView? PendingRevoke => _pendingRevoke;

    public bool HasPendingRevoke => _pendingRevoke is not null;

    /// <summary>A typed refusal, such as a Pairing that is already gone.</summary>
    public Notice? Failure => _failure;

    public bool HasFailure => _failure is not null;

    /// <summary>Take the Pairings section from the snapshot or a delta.</summary>
    public void ApplyState(HostState state)
    {
        _pairings = state.Pairings;

        // The Pairing may have been revoked elsewhere while the confirmation
        // was open; never keep asking about something that no longer exists.
        if (_pendingRevoke is not null
            && !_pairings.Any(pairing => pairing.Id == _pendingRevoke.Id))
        {
            _pendingRevoke = null;
        }

        RaiseAll();
    }

    /// <summary>
    /// Remember which Pairing the person asked to revoke. Sends nothing; the
    /// confirmation dialog calls <see cref="ConfirmRevokeAsync"/> on primary.
    /// </summary>
    public bool RequestRevoke(string id)
    {
        var pairing = _pairings.FirstOrDefault(entry => entry.Id == id);
        if (pairing is null)
        {
            return false;
        }
        _pendingRevoke = pairing;
        Raise(nameof(PendingRevoke));
        Raise(nameof(HasPendingRevoke));
        return true;
    }

    /// <summary>Dismiss the confirmation without changing anything.</summary>
    public void CancelRevoke()
    {
        if (_pendingRevoke is null)
        {
            return;
        }
        _pendingRevoke = null;
        Raise(nameof(PendingRevoke));
        Raise(nameof(HasPendingRevoke));
    }

    /// <summary>
    /// Send the revoke the person confirmed. The core removes the Pairing and
    /// closes its live Session; the next <c>pairings_changed</c> updates this
    /// list. A refusal is kept for the page to display.
    /// </summary>
    public async Task<bool> ConfirmRevokeAsync(CancellationToken cancellationToken = default)
    {
        var pairing = _pendingRevoke;
        _pendingRevoke = null;
        Raise(nameof(PendingRevoke));
        Raise(nameof(HasPendingRevoke));

        var commands = _commands;
        if (pairing is null || commands is null)
        {
            return false;
        }

        var result = await commands.RevokePairingAsync(pairing.Id, cancellationToken);
        _failure = result.Ok
            ? null
            : Notice.Plain(
                result.Code ?? "pairing_failed",
                result.Message ?? string.Empty);
        Raise(nameof(Failure));
        Raise(nameof(HasFailure));
        return result.Ok;
    }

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
