using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class PairingViewModelTests
{
    private static HostState StateWith(params string[] fixtures)
    {
        var state = new HostState();
        foreach (var fixture in fixtures)
        {
            Assert.True(state.Apply(HostMessageParser.Parse(Fixtures.Read(fixture))));
        }
        return state;
    }

    private static void Apply(HostState state, string json) =>
        Assert.True(state.Apply(HostMessageParser.Parse(json)));

    private static PairingViewModel ViewModel(HostState state, IPairingCommands? commands = null)
    {
        var viewModel = new PairingViewModel(commands);
        viewModel.ApplyState(state);
        return viewModel;
    }

    [Fact]
    public void An_offer_shows_its_code_uri_and_manual_address()
    {
        var viewModel = ViewModel(StateWith("snapshot.json"));

        Assert.True(viewModel.HasOffer);
        Assert.Equal("123456", viewModel.Code);
        Assert.Equal("123 456", viewModel.CodeDisplay);
        Assert.StartsWith("wandpad://pair?", viewModel.Uri);
        Assert.Equal("192.168.1.10:17321", viewModel.ManualAddress);
        Assert.True(viewModel.HasManualAddress);
    }

    [Fact]
    public void The_countdown_is_live_and_stops_when_the_offer_expires()
    {
        var viewModel = ViewModel(StateWith("snapshot.json"));
        var expiry = DateTimeOffset.FromUnixTimeMilliseconds(viewModel.ExpiresAtUnixMs);

        viewModel.Tick(expiry.AddSeconds(-5));
        Assert.True(viewModel.HasLiveOffer);
        Assert.False(viewModel.IsExpired);
        Assert.Equal(5, viewModel.SecondsRemaining);

        viewModel.Tick(expiry);
        Assert.False(viewModel.HasLiveOffer);
        Assert.True(viewModel.IsExpired);
        Assert.Equal(0, viewModel.SecondsRemaining);
    }

    [Fact]
    public void A_delta_that_clears_the_offer_removes_the_code()
    {
        var state = StateWith("snapshot.json");
        var viewModel = ViewModel(state);
        Assert.True(viewModel.HasOffer);

        Apply(
            state,
            """{"proto":1,"kind":"pairing_offer_changed","revision":20,"offer":null}""");
        viewModel.ApplyState(state);

        Assert.False(viewModel.HasOffer);
        Assert.False(viewModel.HasLiveOffer);
        Assert.Equal(string.Empty, viewModel.Code);
        // The manual path still has the advertised address.
        Assert.Equal("192.168.1.10:17321", viewModel.ManualAddress);
    }

    [Fact]
    public async Task New_code_and_cancel_are_sent_to_the_core()
    {
        var commands = new RecordingCommands();
        var viewModel = ViewModel(StateWith("snapshot.json"), commands);

        await viewModel.NewCodeAsync();
        Assert.Equal(1, commands.StartCount);

        await viewModel.CancelAsync();
        Assert.Equal(1, commands.CancelCount);
    }

    [Fact]
    public async Task Allow_and_deny_use_the_pending_request_and_its_reason()
    {
        var commands = new RecordingCommands();
        var viewModel = ViewModel(StateWith("snapshot.json"), commands);

        Assert.True(viewModel.HasPending);
        Assert.Equal("Phone B", viewModel.Pending!.ClientName);

        await viewModel.AllowAsync();
        Assert.Equal("request-1", commands.ApprovedId);

        await viewModel.DenyAsync("denied_by_user");
        Assert.Equal("request-1", commands.DeniedId);
        Assert.Equal("denied_by_user", commands.DeniedReason);
    }

    [Fact]
    public async Task A_refused_command_becomes_a_code_and_the_core_text()
    {
        var commands = new RecordingCommands
        {
            Next = CommandResult.Refused(
                "pairing_offer_expired",
                "the pairing offer expired"),
        };
        var viewModel = ViewModel(StateWith("snapshot.json"), commands);

        await viewModel.AllowAsync();

        Assert.True(viewModel.HasFailure);
        Assert.Equal("pairing_offer_expired", viewModel.Failure!.Code);
        Assert.Equal("the pairing offer expired", viewModel.Failure.Message);
        Assert.Equal(
            "NoticePairingOfferExpired",
            ResourceKeys.PairingError(viewModel.Failure.Code));
    }

    [Fact]
    public async Task An_unknown_failure_code_falls_back_to_the_core_sentence()
    {
        var commands = new RecordingCommands
        {
            Next = CommandResult.Refused("future_code", "the core explains itself"),
        };
        var viewModel = ViewModel(StateWith("snapshot.json"), commands);

        await viewModel.NewCodeAsync();

        Assert.Equal("future_code", viewModel.Failure!.Code);
        Assert.Equal("the core explains itself", viewModel.Failure.Message);
        Assert.Null(ResourceKeys.PairingError("future_code"));
    }

    [Fact]
    public void A_decision_is_a_code_with_the_clients_name()
    {
        var state = StateWith("snapshot.json");
        Apply(
            state,
            """
            {"proto":1,"kind":"pairing_decided","revision":20,"id":"request-1",
             "clientName":"Phone B","approved":true,"reasonCode":"approved","reason":null}
            """);
        var viewModel = ViewModel(state);

        Assert.True(viewModel.HasDecision);
        Assert.Equal("approved", viewModel.DecisionNotice!.Code);
        Assert.Equal("Phone B", viewModel.DecisionNotice.Param("clientName"));
        Assert.Equal("PairingApprovedNotice", ResourceKeys.PairingReason("approved"));
    }

    [Fact]
    public void A_denial_carries_the_reason_code_and_the_sentence_the_phone_got()
    {
        var state = StateWith("snapshot.json");
        Apply(
            state,
            """
            {"proto":1,"kind":"pairing_decided","revision":20,"id":"request-1",
             "clientName":"Phone B","approved":false,"reasonCode":"denied_by_user",
             "reason":"the Host denied the pairing request"}
            """);
        var viewModel = ViewModel(state);

        Assert.Equal("denied_by_user", viewModel.DecisionNotice!.Code);
        Assert.Equal(
            "the Host denied the pairing request",
            viewModel.DecisionNotice.Message);
        Assert.Equal(
            "PairingDeniedNotice",
            ResourceKeys.PairingReason(viewModel.DecisionNotice.Code));
        Assert.Null(ResourceKeys.PairingReason("future_reason"));
    }

    private sealed class RecordingCommands : IPairingCommands
    {
        public CommandResult Next { get; set; } = CommandResult.Success;

        public int StartCount { get; private set; }

        public int CancelCount { get; private set; }

        public string? ApprovedId { get; private set; }

        public string? DeniedId { get; private set; }

        public string? DeniedReason { get; private set; }

        public Task<CommandResult> StartPairingAsync(CancellationToken cancellationToken = default)
        {
            StartCount++;
            return Task.FromResult(Next);
        }

        public Task<CommandResult> CancelPairingAsync(CancellationToken cancellationToken = default)
        {
            CancelCount++;
            return Task.FromResult(Next);
        }

        public Task<CommandResult> ApprovePairingAsync(
            string id,
            CancellationToken cancellationToken = default)
        {
            ApprovedId = id;
            return Task.FromResult(Next);
        }

        public Task<CommandResult> DenyPairingAsync(
            string id,
            string? reason = "denied_by_user",
            CancellationToken cancellationToken = default)
        {
            DeniedId = id;
            DeniedReason = reason;
            return Task.FromResult(Next);
        }
    }
}
