using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;

namespace Wandpad.HostWindow.Core.Consent;

/// <summary>
/// Turns core state into queued dialogs, independent of the page on screen.
///
/// The shell feeds it every state update; a pending pairing or takeover
/// request becomes one dialog keyed by its id, so a repeated delta cannot open
/// it twice and the request disappearing removes it.
/// </summary>
public sealed class DialogCoordinator
{
    private string? _pairingPendingId;
    private string? _takeoverPendingId;

    /// <summary>The one dialog lane the shell drains.</summary>
    public DialogQueue Queue { get; } = new();

    /// <summary>Apply the core's current state and reconcile the dialog lane.</summary>
    public void ApplyState(HostState state)
    {
        SyncPairing(state.PairingPending);
        SyncTakeover(state.TakeoverPending);
        SyncRevoke(state.Pairings);
    }

    /// <summary>Queue About through the same lane so it cannot stack on a consent dialog.</summary>
    public bool RequestAbout() =>
        Queue.Enqueue(new DialogRequest("about", DialogKind.About));

    /// <summary>
    /// Queue the revoke confirmation for one saved Pairing. It shares the lane
    /// with pairing and takeover consent, so a request that arrives while the
    /// confirmation is open waits instead of opening a second ContentDialog.
    /// </summary>
    public bool RequestRevoke(PairingView pairing) =>
        Queue.Enqueue(new DialogRequest(RevokeKey(pairing.Id), DialogKind.RevokeConfirm, Revoke: pairing));

    private void SyncPairing(PendingPairingView? pending)
    {
        var key = pending is null ? null : PairingKey(pending.Id);
        if (key == _pairingPendingId)
        {
            return;
        }

        if (_pairingPendingId is not null)
        {
            Queue.Remove(_pairingPendingId);
        }
        _pairingPendingId = key;

        if (pending is not null)
        {
            Queue.Enqueue(new DialogRequest(key!, DialogKind.PairingConsent, Pairing: pending));
        }
    }

    private void SyncTakeover(TakeoverPendingView? pending)
    {
        var key = pending is null ? null : TakeoverKey(pending.Id);
        if (key == _takeoverPendingId)
        {
            return;
        }

        if (_takeoverPendingId is not null)
        {
            Queue.Remove(_takeoverPendingId);
        }
        _takeoverPendingId = key;

        if (pending is not null)
        {
            Queue.Enqueue(new DialogRequest(key!, DialogKind.TakeoverConsent, Takeover: pending));
        }
    }

    private static string PairingKey(string id) => $"pairing:{id}";

    private static string TakeoverKey(string id) => $"takeover:{id}";

    private static string RevokeKey(string id) => $"revoke:{id}";

    /// <summary>
    /// Drop a revoke confirmation whose Pairing no longer exists in core state:
    /// it may have been revoked from another window or already removed. The
    /// shell hides a current dialog and sends nothing for it.
    /// </summary>
    private void SyncRevoke(IReadOnlyList<PairingView> pairings)
    {
        var revokes = new List<DialogRequest>();
        if (Queue.Current is { Kind: DialogKind.RevokeConfirm } current)
        {
            revokes.Add(current);
        }
        revokes.AddRange(Queue.Pending.Where(request => request.Kind == DialogKind.RevokeConfirm));

        foreach (var request in revokes)
        {
            if (request.Revoke is { } pairing
                && !pairings.Any(entry => entry.Id == pairing.Id))
            {
                Queue.Remove(request.Key);
            }
        }
    }
}
