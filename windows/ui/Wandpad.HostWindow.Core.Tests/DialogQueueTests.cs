using Wandpad.HostWindow.Core.Consent;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class DialogQueueTests
{
    private static PendingPairingView Pending(string id = "request-1", string name = "Phone B") =>
        new(id, name, "192.168.1.11");

    private static DialogRequest PairingRequest(PendingPairingView pending) =>
        new($"pairing:{pending.Id}", DialogKind.PairingConsent, Pairing: pending);

    [Fact]
    public void The_same_request_cannot_stack_twice()
    {
        var queue = new DialogQueue();
        var request = PairingRequest(Pending());

        Assert.True(queue.Enqueue(request));
        Assert.False(queue.Enqueue(request));

        Assert.Equal(request, queue.Dequeue());
        Assert.False(queue.Enqueue(request), "the open dialog is still tracked");
        Assert.Empty(queue.Pending);
    }

    [Fact]
    public void A_second_request_waits_until_the_first_is_finished()
    {
        var queue = new DialogQueue();
        var first = PairingRequest(Pending("request-1", "Phone B"));
        var second = PairingRequest(Pending("request-2", "Phone C"));
        queue.Enqueue(first);
        queue.Enqueue(second);

        Assert.Same(first, queue.Dequeue());
        Assert.Same(first, queue.Dequeue());

        Assert.True(queue.Complete(first.Key));
        Assert.Same(second, queue.Dequeue());
        Assert.True(queue.Complete(second.Key));
        Assert.Null(queue.Dequeue());
    }

    [Fact]
    public void A_request_that_disappears_is_removed_instead_of_shown_stale()
    {
        var queue = new DialogQueue();
        var request = PairingRequest(Pending());
        queue.Enqueue(request);

        Assert.True(queue.Remove(request.Key));
        Assert.False(queue.Contains(request.Key));
        Assert.Null(queue.Dequeue());
    }

    [Fact]
    public void A_takeover_request_can_share_the_same_lane()
    {
        var queue = new DialogQueue();
        var takeover = new DialogRequest(
            "takeover:1",
            DialogKind.TakeoverConsent,
            Takeover: new TakeoverPendingView(
                "1",
                "Phone C",
                "Phone B",
                "192.168.1.12",
                29,
                1765000030000));

        Assert.True(queue.Enqueue(takeover));
        Assert.Equal(DialogKind.TakeoverConsent, queue.Dequeue()!.Kind);
    }

    private static HostState StateWithPending(string? id)
    {
        var state = new HostState();
        Assert.True(state.Apply(
            HostMessageParser.Parse(Fixtures.Read("snapshot.json"))));
        // The shared snapshot carries both consent requests; these tests are
        // about one lane each, so clear the other one first.
        Assert.True(state.Apply(
            HostMessageParser.Parse(
                """{"proto":1,"kind":"takeover_pending_changed","revision":17,"pending":null}""")));
        if (id is null)
        {
            Assert.True(state.Apply(
                HostMessageParser.Parse(
                    """{"proto":1,"kind":"pairing_pending_changed","revision":20,"pending":null}""")));
        }
        return state;
    }

    [Fact]
    public void A_pending_request_is_queued_from_core_state_not_from_a_page()
    {
        var coordinator = new DialogCoordinator();

        coordinator.ApplyState(StateWithPending("request-1"));

        var request = coordinator.Queue.Dequeue();
        Assert.NotNull(request);
        Assert.Equal(DialogKind.PairingConsent, request!.Kind);
        Assert.Equal("Phone B", request.Pairing!.ClientName);
        Assert.Equal("192.168.1.11", request.Pairing.Remote);
    }

    [Fact]
    public void Repeating_the_same_state_does_not_open_a_second_dialog()
    {
        var coordinator = new DialogCoordinator();
        var state = StateWithPending("request-1");

        coordinator.ApplyState(state);
        coordinator.ApplyState(state);
        coordinator.ApplyState(state.Clone());

        Assert.Single(coordinator.Queue.Pending);
    }

    [Fact]
    public void A_request_that_clears_is_removed_from_the_lane()
    {
        var coordinator = new DialogCoordinator();
        coordinator.ApplyState(StateWithPending("request-1"));
        coordinator.Queue.Dequeue();

        coordinator.ApplyState(StateWithPending(null));

        Assert.Null(coordinator.Queue.Current);
        Assert.Empty(coordinator.Queue.Pending);
    }

    [Fact]
    public void About_goes_through_the_same_lane()
    {
        var coordinator = new DialogCoordinator();
        coordinator.ApplyState(StateWithPending("request-1"));

        Assert.True(coordinator.RequestAbout());
        Assert.False(coordinator.RequestAbout(), "About cannot stack on itself");

        Assert.Equal(DialogKind.PairingConsent, coordinator.Queue.Dequeue()!.Kind);
        coordinator.Queue.Complete("pairing:request-1");
        Assert.Equal(DialogKind.About, coordinator.Queue.Dequeue()!.Kind);
    }

    private static HostState StateWithTakeover(string? id)
    {
        var state = new HostState();
        Assert.True(state.Apply(
            HostMessageParser.Parse(Fixtures.Read("snapshot.json"))));
        Assert.True(state.Apply(
            HostMessageParser.Parse(
                """{"proto":1,"kind":"pairing_pending_changed","revision":18,"pending":null}""")));
        if (id is null)
        {
            Assert.True(state.Apply(
                HostMessageParser.Parse(
                    """{"proto":1,"kind":"takeover_pending_changed","revision":21,"pending":null}""")));
        }
        return state;
    }

    [Fact]
    public void A_takeover_request_is_queued_from_core_state_not_from_a_page()
    {
        var coordinator = new DialogCoordinator();

        coordinator.ApplyState(StateWithTakeover("takeover-1"));

        var request = coordinator.Queue.Dequeue();
        Assert.NotNull(request);
        Assert.Equal(DialogKind.TakeoverConsent, request!.Kind);
        Assert.Equal("Phone B", request.Takeover!.Requester);
        Assert.Equal("Phone A", request.Takeover.ActiveClient);
    }

    [Fact]
    public void Repeating_a_takeover_state_does_not_open_a_second_dialog()
    {
        var coordinator = new DialogCoordinator();
        var state = StateWithTakeover("takeover-1");

        coordinator.ApplyState(state);
        coordinator.ApplyState(state);
        coordinator.ApplyState(state.Clone());

        Assert.Single(coordinator.Queue.Pending);
    }

    [Fact]
    public void A_takeover_that_clears_is_removed_from_the_lane()
    {
        var coordinator = new DialogCoordinator();
        coordinator.ApplyState(StateWithTakeover("takeover-1"));
        coordinator.Queue.Dequeue();

        coordinator.ApplyState(StateWithTakeover(null));

        Assert.Null(coordinator.Queue.Current);
        Assert.Empty(coordinator.Queue.Pending);
    }

    [Fact]
    public void A_takeover_arriving_behind_another_dialog_waits_and_is_not_lost()
    {
        var coordinator = new DialogCoordinator();
        // The snapshot already carries both requests. They enter the one lane
        // in order: pairing first, takeover queued behind it, never stacked.
        coordinator.ApplyState(SnapshotState());

        Assert.Equal(DialogKind.PairingConsent, coordinator.Queue.Dequeue()!.Kind);
        Assert.Single(coordinator.Queue.Pending);
        Assert.Equal("takeover:takeover-1", coordinator.Queue.Pending[0].Key);

        coordinator.Queue.Complete("pairing:request-1");
        Assert.Equal(DialogKind.TakeoverConsent, coordinator.Queue.Dequeue()!.Kind);

        // Losing the underlying request drops it rather than showing stale text.
        var cleared = SnapshotState();
        Assert.True(cleared.Apply(HostMessageParser.Parse(
            """{"proto":1,"kind":"takeover_pending_changed","revision":22,"pending":null}""")));
        coordinator.ApplyState(cleared);
        Assert.Null(coordinator.Queue.Current);
    }

    private static PairingView SavedPairing(string id = "pair-1", string name = "Phone A") =>
        new(id, name, ["mouse", "keyboard"], Connected: true);

    [Fact]
    public void A_consent_arriving_while_a_revoke_is_queued_waits_and_is_not_lost()
    {
        var coordinator = new DialogCoordinator();
        Assert.True(coordinator.RequestRevoke(SavedPairing()));

        // A pairing request arrives while the revoke confirmation is open. It
        // must enter the same lane behind it, not stack a second ContentDialog
        // in the same XamlRoot and not be dropped.
        coordinator.ApplyState(StateWithPending("request-1"));

        Assert.Equal(DialogKind.RevokeConfirm, coordinator.Queue.Dequeue()!.Kind);
        Assert.Equal("revoke:pair-1", coordinator.Queue.Current!.Key);
        Assert.Single(coordinator.Queue.Pending);
        Assert.Equal("pairing:request-1", coordinator.Queue.Pending[0].Key);

        Assert.True(coordinator.Queue.Complete("revoke:pair-1"));
        var consent = coordinator.Queue.Dequeue();
        Assert.NotNull(consent);
        Assert.Equal(DialogKind.PairingConsent, consent!.Kind);
        Assert.Equal("request-1", consent.Pairing!.Id);
    }

    [Fact]
    public void A_revoke_cannot_stack_on_itself()
    {
        var coordinator = new DialogCoordinator();

        Assert.True(coordinator.RequestRevoke(SavedPairing()));
        Assert.False(coordinator.RequestRevoke(SavedPairing()));
        Assert.Single(coordinator.Queue.Pending);
    }

    [Fact]
    public void A_revoke_for_a_pairing_that_is_gone_is_removed_from_the_lane()
    {
        var coordinator = new DialogCoordinator();
        coordinator.ApplyState(SnapshotState());
        coordinator.Queue.Dequeue();
        coordinator.Queue.Complete("pairing:request-1");
        coordinator.Queue.Dequeue();
        coordinator.Queue.Complete("takeover:takeover-1");
        Assert.True(coordinator.RequestRevoke(SavedPairing()));
        coordinator.Queue.Dequeue();

        var cleared = SnapshotState();
        Assert.True(cleared.Apply(HostMessageParser.Parse(
            """{"proto":1,"kind":"pairings_changed","revision":23,"pairings":[]}""")));
        coordinator.ApplyState(cleared);

        Assert.Null(coordinator.Queue.Current);
        Assert.DoesNotContain(coordinator.Queue.Pending, request => request.Kind == DialogKind.RevokeConfirm);
    }

    private static HostState SnapshotState()
    {
        var state = new HostState();
        Assert.True(state.Apply(
            HostMessageParser.Parse(Fixtures.Read("snapshot.json"))));
        return state;
    }
}
