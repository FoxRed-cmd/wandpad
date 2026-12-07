using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class TakeoverViewModelTests
{
    private sealed class Recorder : ITakeoverCommands
    {
        public List<(string Id, string? Reason)> Allowed { get; } = [];

        public List<(string Id, string? Reason)> Denied { get; } = [];

        public CommandResult Result { get; set; } = CommandResult.Success;

        public Task<CommandResult> AllowTakeoverAsync(
            string id,
            CancellationToken cancellationToken = default)
        {
            Allowed.Add((id, null));
            return Task.FromResult(Result);
        }

        public Task<CommandResult> DenyTakeoverAsync(
            string id,
            string? reason = null,
            CancellationToken cancellationToken = default)
        {
            Denied.Add((id, reason));
            return Task.FromResult(Result);
        }
    }

    private static HostState Snapshot() => StateOf(Fixtures.Read("snapshot.json"));

    private static HostState StateOf(string message)
    {
        var state = new HostState();
        Assert.True(state.Apply(HostMessageParser.Parse(message)));
        return state;
    }

    [Fact]
    public void A_pending_takeover_names_the_requester_and_the_current_client()
    {
        var viewModel = new TakeoverViewModel();

        viewModel.ApplyState(Snapshot());

        Assert.True(viewModel.HasPending);
        Assert.Equal("takeover-1", viewModel.Pending!.Id);
        Assert.Equal("Phone B", viewModel.Pending.Requester);
        Assert.Equal("Phone A", viewModel.Pending.ActiveClient);
        Assert.Equal("192.168.1.11", viewModel.Pending.Remote);
    }

    [Fact]
    public async Task Allow_sends_the_pending_id_and_no_extra_wording()
    {
        var recorder = new Recorder();
        var viewModel = new TakeoverViewModel(recorder);
        viewModel.ApplyState(Snapshot());

        await viewModel.AllowAsync(viewModel.Pending!.Id);

        var (id, reason) = Assert.Single(recorder.Allowed);
        Assert.Equal("takeover-1", id);
        Assert.Null(reason);
        Assert.False(viewModel.HasFailure);
    }

    [Fact]
    public async Task Deny_sends_the_pending_id_and_the_reason_the_core_forwards()
    {
        var recorder = new Recorder();
        var viewModel = new TakeoverViewModel(recorder);
        viewModel.ApplyState(Snapshot());

        await viewModel.DenyAsync(viewModel.Pending!.Id, "not now");

        var (id, reason) = Assert.Single(recorder.Denied);
        Assert.Equal("takeover-1", id);
        Assert.Equal("not now", reason);
    }

    [Fact]
    public async Task A_typed_refusal_is_shown_and_clears_when_the_next_decision_succeeds()
    {
        var recorder = new Recorder
        {
            Result = CommandResult.Refused(
                "takeover_not_waiting",
                "the takeover request is no longer waiting"),
        };
        var viewModel = new TakeoverViewModel(recorder);
        viewModel.ApplyState(Snapshot());

        await viewModel.AllowAsync("takeover-1");

        Assert.True(viewModel.HasFailure);
        Assert.Equal("takeover_not_waiting", viewModel.Failure!.Code);
        Assert.Equal(
            "the takeover request is no longer waiting",
            viewModel.Failure.Message);

        recorder.Result = CommandResult.Success;
        await viewModel.AllowAsync("takeover-1");
        Assert.False(viewModel.HasFailure);
    }

    [Fact]
    public void A_decision_and_a_cleared_request_move_the_projection()
    {
        var viewModel = new TakeoverViewModel();
        viewModel.ApplyState(Snapshot());

        var state = Snapshot();
        Assert.True(state.Apply(HostMessageParser.Parse(
            Fixtures.WithRevision("takeover_decided.json", 17))));
        Assert.True(state.Apply(HostMessageParser.Parse(
            """{"proto":1,"kind":"takeover_pending_changed","revision":18,"pending":null}""")));
        viewModel.ApplyState(state);

        Assert.False(viewModel.HasPending);
        Assert.True(viewModel.HasDecision);
        Assert.False(viewModel.Decision!.Allowed);
        Assert.Equal("Phone B", viewModel.Decision.ClientName);
    }
}
