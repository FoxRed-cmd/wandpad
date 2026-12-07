using Wandpad.HostWindow.Core.Ipc;

namespace Wandpad.HostWindow.Core.Consent;

/// <summary>What a queued dialog asks the person at the Host.</summary>
public enum DialogKind
{
    /// <summary>Allow or deny a new phone.</summary>
    PairingConsent,

    /// <summary>Allow or deny a takeover. Added by the takeover ticket; the queue already carries it.</summary>
    TakeoverConsent,

    /// <summary>Confirm revoking a saved Pairing. Shares the lane so a consent cannot stack on it.</summary>
    RevokeConfirm,

    /// <summary>Informational About dialog.</summary>
    About,
}

/// <summary>One dialog the shell should show, with the data it names.</summary>
public sealed record DialogRequest(
    string Key,
    DialogKind Kind,
    PendingPairingView? Pairing = null,
    TakeoverPendingView? Takeover = null,
    PairingView? Revoke = null);

/// <summary>
/// The shell's one dialog lane. A second request waits instead of stacking, a
/// duplicate key cannot open twice, and a request that disappears (the phone
/// gave up, the offer expired) is removed rather than shown stale.
/// </summary>
public sealed class DialogQueue
{
    private readonly List<DialogRequest> _pending = [];
    private DialogRequest? _current;

    /// <summary>Raised whenever the queue changes; the shell re-checks the lane.</summary>
    public event EventHandler? Changed;

    /// <summary>The dialog currently shown, if any.</summary>
    public DialogRequest? Current => _current;

    /// <summary>Requests waiting behind the current dialog, in arrival order.</summary>
    public IReadOnlyList<DialogRequest> Pending => _pending;

    /// <summary>Whether a key is current or still waiting.</summary>
    public bool Contains(string key) =>
        _current?.Key == key || _pending.Exists(request => request.Key == key);

    /// <summary>Queue a request unless its key is already current or waiting.</summary>
    public bool Enqueue(DialogRequest request)
    {
        if (Contains(request.Key))
        {
            return false;
        }
        _pending.Add(request);
        Changed?.Invoke(this, EventArgs.Empty);
        return true;
    }

    /// <summary>
    /// Start the next request when no dialog is open. Returns the current
    /// request (the one already open, or the one just started), or <c>null</c>.
    /// </summary>
    public DialogRequest? Dequeue()
    {
        if (_current is null && _pending.Count > 0)
        {
            _current = _pending[0];
            _pending.RemoveAt(0);
            Changed?.Invoke(this, EventArgs.Empty);
        }
        return _current;
    }

    /// <summary>Mark a request finished and free the lane for the next one.</summary>
    public bool Complete(string key)
    {
        if (_current?.Key != key)
        {
            return false;
        }
        _current = null;
        Changed?.Invoke(this, EventArgs.Empty);
        return true;
    }

    /// <summary>
    /// Drop a request that no longer exists. A current dialog is left for the
    /// shell to hide; the queue only stops tracking it.
    /// </summary>
    public bool Remove(string key)
    {
        var removed = _pending.RemoveAll(request => request.Key == key) > 0;
        if (_current?.Key == key)
        {
            _current = null;
            removed = true;
        }
        if (removed)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
        return removed;
    }
}
