using System.Text.Json;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class HostStateTests
{
    [Fact]
    public void A_snapshot_replaces_the_whole_state()
    {
        var state = new HostState();
        Assert.False(state.HasSnapshot);

        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        Assert.True(state.HasSnapshot);
        Assert.Equal(7, state.Revision);
        Assert.Equal(17321, state.Listener?.Port);
        Assert.Equal("AA:BB:CC", state.Fingerprint);
        Assert.Equal("Phone A", state.Session?.ActiveClient);
    }

    [Fact]
    public void A_delta_older_than_the_snapshot_is_dropped()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        var stale = HostMessageParser.Parse(
            Fixtures.WithRevision("listener_changed.json", 6));
        Assert.False(state.Apply(stale));
        Assert.False(state.Listener?.RestartRequired ?? true);
        Assert.Equal(7, state.Revision);
    }

    [Fact]
    public void Every_section_of_one_refresh_batch_is_applied()
    {
        // The core stamps every delta of one refresh with the same revision:
        // pairing_decided, session_changed, pairings_changed and the cleared
        // offer all share it. Only the first would survive a "must be newer"
        // rule, leaving the Clients page and the QR code stale until restart.
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        const long revision = 9;
        var decided = $$"""
            {"proto":1,"kind":"pairing_decided","revision":{{revision}},
             "id":"request-1","clientName":"Phone B","approved":true,
             "reasonCode":"approved","reason":null}
            """;
        var clearedOffer = $$"""
            {"proto":1,"kind":"pairing_offer_changed","revision":{{revision}},"offer":null}
            """;
        Assert.True(state.Apply(HostMessageParser.Parse(decided)));
        Assert.True(state.Apply(HostMessageParser.Parse(
            Fixtures.WithRevision("session_changed.json", revision))));
        Assert.True(state.Apply(HostMessageParser.Parse(
            Fixtures.WithRevision("pairings_changed.json", revision))));
        Assert.True(state.Apply(HostMessageParser.Parse(clearedOffer)));

        Assert.Equal("request-1", state.LastPairingDecision?.Id);
        Assert.Null(state.PairingPending);
        Assert.Null(state.PairingOffer);
        Assert.Equal(0, state.Session?.Count);
        Assert.Single(state.Pairings);
        Assert.Equal(9, state.Revision);
    }

    [Fact]
    public void A_delta_that_arrives_before_the_snapshot_is_dropped()
    {
        var state = new HostState();
        var early = HostMessageParser.Parse(
            Fixtures.WithRevision("listener_changed.json", 8));

        Assert.False(state.Apply(early));
        Assert.Null(state.Listener);
    }

    [Fact]
    public void A_newer_delta_replaces_only_its_section()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        Assert.True(state.Apply(HostMessageParser.Parse(Fixtures.Read("text_changed.json"))));

        Assert.Equal("restore_failed", state.Text?.State);
        Assert.Equal(17321, state.Listener?.Port);
        Assert.Equal("Phone A", state.Session?.ActiveClient);
        Assert.Equal(11, state.Revision);
    }

    [Fact]
    public void A_session_event_carries_the_new_session_section()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        var start = Assert.IsType<SessionEventMessage>(
            HostMessageParser.Parse(Fixtures.WithRevision("session_event.json", 10)));
        Assert.True(state.Apply(start));
        Assert.Equal("started", state.LastSessionEvent);
        Assert.Equal("Phone A", state.LastSessionEventClient);
        Assert.Equal(1, state.Session?.Count);
    }

    [Fact]
    public void A_set_ack_replaces_the_config_without_a_revision()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));
        var ack = Assert.IsType<SetAckMessage>(
            HostMessageParser.Parse(Fixtures.Read("set_ack.json")));

        Assert.True(state.Apply(ack));

        Assert.Equal(18000, state.Config?.Port);
        Assert.Equal(7, state.Revision);
    }
}

public sealed class SettingsViewModelTests
{
    private static HostState StateWithSnapshot()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));
        return state;
    }

    [Fact]
    public void A_snapshot_populates_every_setting_and_the_live_port()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyState(StateWithSnapshot());

        Assert.Equal(17321, viewModel.Accepted?.Port);
        Assert.Equal(17321, viewModel.DisplayedPort);
        Assert.Equal(17321, viewModel.LivePort);
        Assert.Equal(17321, viewModel.ConfiguredPort);
        Assert.True(viewModel.IsListening);
        Assert.False(viewModel.RestartRequired);
        Assert.Equal(1.0, viewModel.DisplayedSensitivity);
        Assert.Equal("us", viewModel.DisplayedHostLayout);
        Assert.True(viewModel.DisplayedAutostart);
        Assert.False(viewModel.DisplayedStartMinimized);
        Assert.Equal(7, SettingsViewModel.HostLayouts.Count);
    }

    [Fact]
    public void An_accepted_set_ack_replaces_an_optimistic_edit()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyState(StateWithSnapshot());

        viewModel.SetPortOptimistic(18001);
        Assert.Equal(18001, viewModel.DisplayedPort);

        var ack = Assert.IsType<SetAckMessage>(
            HostMessageParser.Parse(Fixtures.Read("set_ack.json")));
        viewModel.ApplyMessage(ack);

        Assert.Equal(18000, viewModel.DisplayedPort);
        Assert.Equal(18000, viewModel.Accepted?.Port);
    }

    [Fact]
    public void A_changed_port_is_restart_required_while_the_live_port_stays_visible()
    {
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));
        state.Apply(HostMessageParser.Parse(Fixtures.Read("listener_changed.json")));
        state.Apply(HostMessageParser.Parse(Fixtures.Read("config_changed.json")));
        var viewModel = new SettingsViewModel();

        viewModel.ApplyState(state);

        Assert.True(viewModel.RestartRequired);
        Assert.Equal(17321, viewModel.LivePort);
        Assert.Equal(18000, viewModel.ConfiguredPort);
        Assert.Equal(18000, viewModel.DisplayedPort);
    }

    [Fact]
    public void A_port_override_is_marked_as_this_run_only()
    {
        var overrideLine = Fixtures.Edit("listener_changed.json", node =>
        {
            var listener = node["listener"]!;
            listener["portSource"] = "override";
            listener["overridePort"] = 19000;
        });
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));
        state.Apply(HostMessageParser.Parse(overrideLine));
        var viewModel = new SettingsViewModel();

        viewModel.ApplyState(state);

        Assert.True(viewModel.UsesPortOverride);
        Assert.Equal("override", viewModel.PortSource);
        Assert.Equal(19000, viewModel.OverridePort);
        Assert.Equal(17321, viewModel.LivePort);
    }

    [Fact]
    public void A_rejected_set_surfaces_the_typed_error_and_reverts_the_optimistic_value()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyState(StateWithSnapshot());
        viewModel.SetPortOptimistic(70000);
        var error = Assert.IsType<ErrorMessage>(
            HostMessageParser.Parse("""{"proto":1,"kind":"error","code":"invalid_value","message":"the port must be between 1 and 65535"}"""));

        viewModel.ApplyMessage(error);

        Assert.Equal("invalid_value", viewModel.LastErrorCode);
        Assert.Contains("65535", viewModel.LastErrorMessage);
        Assert.Equal(17321, viewModel.DisplayedPort);
    }

    [Fact]
    public void Autostart_applying_then_failed_reverts_the_switch_and_keeps_the_reason()
    {
        var settled = Fixtures.Edit("snapshot.json", node =>
        {
            var state = node["state"]!;
            state["autostart"]!["enabled"] = false;
            state["autostart"]!["state"] = "settled";
            state["config"]!["autostart"] = false;
        });
        var viewModel = new SettingsViewModel();
        viewModel.ApplyMessage(HostMessageParser.Parse(settled));

        viewModel.SetAutostartOptimistic(true);
        Assert.True(viewModel.DisplayedAutostart);

        var ack = Fixtures.Edit("set_ack.json", node =>
        {
            node["field"] = "autostart";
            node["value"] = true;
            node["config"]!["autostart"] = true;
        });
        viewModel.ApplyMessage(HostMessageParser.Parse(ack));

        var applying = Fixtures.Edit("autostart_changed.json", node =>
        {
            node["autostart"]!["enabled"] = true;
            node["autostart"]!["state"] = "applying";
            node["autostart"]!["message"] = null;
        });
        viewModel.ApplyMessage(HostMessageParser.Parse(applying));
        Assert.True(viewModel.DisplayedAutostart);
        Assert.True(viewModel.AutostartApplying);

        viewModel.ApplyMessage(HostMessageParser.Parse(Fixtures.Read("autostart_changed.json")));

        Assert.False(viewModel.DisplayedAutostart, "the switch reverts");
        Assert.False(viewModel.AutostartApplying);
        Assert.True(viewModel.HasAutostartFailure);
        Assert.Contains("access denied", viewModel.AutostartFailureMessage);
    }

    [Fact]
    public async Task A_slider_drag_sends_one_set_only_when_it_settles()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyState(StateWithSnapshot());
        var sent = new List<(string Field, object? Value)>();
        Task Send(string field, object? value)
        {
            sent.Add((field, value));
            return Task.CompletedTask;
        }

        for (var step = 10; step <= 20; step++)
        {
            viewModel.DraftSensitivity(step / 10.0);
        }

        Assert.Empty(sent);
        Assert.Equal(2.0, viewModel.DisplayedSensitivity);

        Assert.True(await viewModel.CommitSensitivityAsync(Send));
        Assert.False(await viewModel.CommitSensitivityAsync(Send));

        var set = Assert.Single(sent);
        Assert.Equal("sensitivity", set.Field);
        Assert.Equal(2.0, set.Value);
    }

    [Fact]
    public void A_config_write_failure_keeps_the_new_value_and_shows_the_reason()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyState(StateWithSnapshot());
        viewModel.SetPortOptimistic(18000);
        var ack = Assert.IsType<SetAckMessage>(
            HostMessageParser.Parse(Fixtures.Read("set_ack.json")));
        viewModel.ApplyMessage(ack);
        var error = Assert.IsType<ConfigErrorMessage>(
            HostMessageParser.Parse(Fixtures.Read("config_error.json")));

        viewModel.ApplyMessage(error);

        Assert.Equal("config_write_failed", viewModel.LastErrorCode);
        Assert.Contains("access denied", viewModel.LastErrorMessage);
        Assert.Equal(18000, viewModel.DisplayedPort);
    }

    [Fact]
    public void A_snapshot_config_clears_a_pending_edit()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyConfig(new ConfigView(17321, 1.0, "us", false, false));
        viewModel.SetSensitivityOptimistic(2.0);

        viewModel.ApplyConfig(new ConfigView(17321, 1.25, "us", false, false));

        Assert.Equal(1.25, viewModel.DisplayedSensitivity);
    }

    [Fact]
    public void A_config_error_is_exposed_as_code_and_core_message()
    {
        var viewModel = new SettingsViewModel();
        var error = Assert.IsType<ConfigErrorMessage>(
            HostMessageParser.Parse(Fixtures.Read("config_error.json")));

        viewModel.ApplyConfigError(error.Code, error.Message);

        Assert.Equal("config_write_failed", viewModel.LastErrorCode);
        Assert.Contains("access denied", viewModel.LastErrorMessage);
    }
}

public sealed class StatusFullTextActionTests
{
    [Fact]
    public void The_text_action_exists_only_when_the_core_can_restore()
    {
        var viewModel = new StatusViewModel();
        var state = new HostState();
        state.Apply(HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        viewModel.ApplyState(state.Clone());
        Assert.False(viewModel.CanRestore);
        Assert.False(viewModel.ShowTextAction);

        state.Apply(HostMessageParser.Parse(Fixtures.Read("text_changed.json")));
        viewModel.ApplyState(state.Clone());
        Assert.True(viewModel.CanRestore);
        Assert.True(viewModel.ShowTextAction);
    }
}

public sealed class NoticeFormatterTests
{
    [Fact]
    public void A_known_code_uses_its_resource_and_substitutes_parameters()
    {
        var notice = new Notice(
            "config_write_failed",
            "could not save config.toml: access denied",
            new Dictionary<string, string> { ["path"] = "config.toml" });

        var text = NoticeFormatter.Format(
            notice,
            key => key == "NoticeConfigWriteFailed" ? "Could not save {0}." : null);

        Assert.Equal("Could not save config.toml.", text);
    }

    [Fact]
    public void An_unknown_code_falls_back_to_the_cores_english_message()
    {
        var notice = Notice.Plain("future_code", "the core explains this itself");

        var text = NoticeFormatter.Format(notice, _ => null);

        Assert.Equal("the core explains this itself", text);
    }
}

public sealed class ResourceKeysTests
{
    [Fact]
    public void Known_notice_and_text_codes_map_to_resources()
    {
        Assert.Equal("TextStateRestoreFailed", ResourceKeys.TextState("restore_failed"));
        Assert.Equal("NoticeTextRestoreFailed", ResourceKeys.Notice("text_restore_failed"));
        Assert.Equal("NoticeConfigWriteFailed", ResourceKeys.Notice("config_write_failed"));
        Assert.Equal(
            "ConnectionHostStoppedTitle",
            ResourceKeys.ConnectionTitle("host_stopped"));
        Assert.Equal(
            "ConnectionHostNotRunningMessage",
            ResourceKeys.ConnectionMessage("host_not_running"));
    }

    [Fact]
    public void An_unknown_code_has_no_resource_so_the_core_text_is_used()
    {
        Assert.Null(ResourceKeys.Notice("future_code"));
        Assert.Null(ResourceKeys.TextState("future_state"));
    }
}

public sealed class WindowFocusArgumentTests
{
    [Fact]
    public void A_launch_is_focused_unless_the_core_asks_for_a_no_focus_raise()
    {
        Assert.True(WindowFocusArgument.ShouldFocus(["Wandpad.HostWindow.exe", "--page", "status"]));
        Assert.False(WindowFocusArgument.ShouldFocus(
            ["Wandpad.HostWindow.exe", "--page", "status", "--no-focus"]));
    }
}

public sealed class HostPipeNameTests
{
    [Theory]
    [InlineData("Kirill", "kirill")]
    [InlineData("Kirill.Blinov", "kirill_blinov")]
    [InlineData("User-1", "user_1")]
    [InlineData("ÄÖ_1", "___1")]
    [InlineData("", "unknown")]
    [InlineData(null, "unknown")]
    public void The_user_name_matches_the_rust_sanitizer(string? userName, string expected)
    {
        Assert.Equal(expected, HostPipeName.SanitizeUser(userName));
    }

    [Fact]
    public void The_pipe_name_is_the_core_prefix_plus_the_user()
    {
        Assert.Equal(
            $"{HostPipeName.Prefix}-kirill_blinov",
            HostPipeName.Build("Kirill.Blinov", null));
    }

    [Fact]
    public void The_test_override_replaces_the_whole_pipe_name()
    {
        Assert.Equal(
            "wandpad-test-channel",
            HostPipeName.Build("Kirill.Blinov", "wandpad-test-channel"));
    }
}
