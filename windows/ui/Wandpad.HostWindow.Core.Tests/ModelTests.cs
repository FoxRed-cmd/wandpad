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
            Fixtures.WithRevision("listener_changed.json", 7));
        Assert.False(state.Apply(stale));
        Assert.False(state.Listener?.RestartRequired ?? true);
        Assert.Equal(7, state.Revision);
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
    [Fact]
    public void An_accepted_set_ack_replaces_an_optimistic_edit()
    {
        var viewModel = new SettingsViewModel();
        viewModel.ApplyConfig(new ConfigView(17321, 1.0, "us", false, false));

        viewModel.SetPortOptimistic(18001);
        Assert.Equal(18001, viewModel.DisplayedPort);

        var ack = Assert.IsType<SetAckMessage>(
            HostMessageParser.Parse(Fixtures.Read("set_ack.json")));
        viewModel.ApplyAck(ack.Field, ack.Value, ack.Config);

        Assert.Equal(18000, viewModel.DisplayedPort);
        Assert.Equal(18000, viewModel.Accepted?.Port);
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
