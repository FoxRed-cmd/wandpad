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
}
