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
    }

    /// <summary>Queue About through the same lane so it cannot stack on a consent dialog.</summary>
    public bool RequestAbout() =>
        Queue.Enqueue(new DialogRequest("about", DialogKind.About));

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
}
