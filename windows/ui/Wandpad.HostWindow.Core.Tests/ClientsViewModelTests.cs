using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class ClientsViewModelTests
{
    private sealed class Recorder : IPairingAdminCommands
    {
        public List<string> Revoked { get; } = [];

        public CommandResult Result { get; set; } = CommandResult.Success;

        public Task<CommandResult> RevokePairingAsync(
            string id,
            CancellationToken cancellationToken = default)
        {
            Revoked.Add(id);
            return Task.FromResult(Result);
        }
    }

    private static HostState Snapshot()
    {
        var state = new HostState();
        Assert.True(state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json"))));
        return state;
    }

    private static HostState StateOf(string message)
    {
        var state = Snapshot();
        Assert.True(state.Apply(HostMessageParser.Parse(message)));
        return state;
    }

    [Fact]
    public void The_snapshot_lists_every_pairing_with_capabilities_and_connected_state()
    {
        var viewModel = new ClientsViewModel();

        viewModel.ApplyState(Snapshot());

        var pairing = Assert.Single(viewModel.Pairings);
        Assert.Equal("pair-1", pairing.Id);
        Assert.Equal("Phone A", pairing.Name);
        Assert.Equal(["mouse", "keyboard"], pairing.Capabilities);
        Assert.True(pairing.Connected);
        Assert.True(viewModel.HasPairings);
    }

    [Fact]
    public void A_pairings_delta_moves_the_list_and_its_live_connection_state()
    {
        var viewModel = new ClientsViewModel();
        viewModel.ApplyState(Snapshot());

        var state = Snapshot();
        Assert.True(state.Apply(HostMessageParser.Parse(
            Fixtures.WithRevision("pairings_changed.json", 12))));
        viewModel.ApplyState(state);

        var pairing = Assert.Single(viewModel.Pairings);
        Assert.False(pairing.Connected);
        Assert.Equal(["mouse", "keyboard", "media"], pairing.Capabilities);

        var empty = StateOf(
            """{"proto":1,"kind":"pairings_changed","revision":13,"pairings":[]}""");
        viewModel.ApplyState(empty);
        Assert.Empty(viewModel.Pairings);
        Assert.False(viewModel.HasPairings);
    }

    [Fact]
    public async Task Revoke_requires_confirmation_before_anything_is_sent()
    {
        var recorder = new Recorder();
        var viewModel = new ClientsViewModel(recorder);
        viewModel.ApplyState(Snapshot());

        Assert.True(viewModel.RequestRevoke("pair-1"));
        Assert.True(viewModel.HasPendingRevoke);
        Assert.Equal("Phone A", viewModel.PendingRevoke!.Name);
        Assert.Empty(recorder.Revoked);

        viewModel.CancelRevoke();
        Assert.False(viewModel.HasPendingRevoke);
        Assert.Empty(recorder.Revoked);

        Assert.True(viewModel.RequestRevoke("pair-1"));
        Assert.True(await viewModel.ConfirmRevokeAsync());
        Assert.Equal(["pair-1"], recorder.Revoked);
        Assert.False(viewModel.HasPendingRevoke);
    }

    [Fact]
    public async Task A_typed_revoke_failure_surfaces_and_the_pairing_stays_listed()
    {
        var recorder = new Recorder
        {
            Result = CommandResult.Refused(
                "pairing_not_found",
                "that Pairing is no longer saved"),
        };
        var viewModel = new ClientsViewModel(recorder);
        viewModel.ApplyState(Snapshot());

        Assert.True(viewModel.RequestRevoke("pair-1"));
        Assert.False(await viewModel.ConfirmRevokeAsync());

        Assert.True(viewModel.HasFailure);
        Assert.Equal("pairing_not_found", viewModel.Failure!.Code);
        Assert.Equal("that Pairing is no longer saved", viewModel.Failure.Message);
        Assert.Single(viewModel.Pairings);
    }

    [Fact]
    public void An_unknown_or_vanished_pairing_cannot_be_revoked()
    {
        var viewModel = new ClientsViewModel(new Recorder());
        viewModel.ApplyState(Snapshot());

        Assert.False(viewModel.RequestRevoke("missing"));
        Assert.False(viewModel.HasPendingRevoke);

        Assert.True(viewModel.RequestRevoke("pair-1"));
        var state = StateOf(
            """{"proto":1,"kind":"pairings_changed","revision":14,"pairings":[]}""");
        viewModel.ApplyState(state);

        Assert.False(viewModel.HasPendingRevoke);
    }
}
