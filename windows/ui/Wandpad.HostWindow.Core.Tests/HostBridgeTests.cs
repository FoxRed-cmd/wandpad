using System.Text.Json.Nodes;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class HostBridgeTests
{
    [Fact]
    public async Task The_bridge_sends_hello_then_subscribes()
    {
        await using var harness = BridgeHarness.Start();

        await Wait.UntilAsync(() => harness.Transport.Written.Count >= 1);
        Assert.Equal("hello", KindOf(harness.Transport.Written[0]));

        harness.Transport.Push(Fixtures.Read("hello_ok.json"));
        await Wait.UntilAsync(() => harness.Transport.Written.Count >= 2);
        Assert.Equal("subscribe", KindOf(harness.Transport.Written[1]));
    }

    [Fact]
    public async Task A_snapshot_populates_the_status_view_model()
    {
        await using var harness = BridgeHarness.Start();

        await harness.ConnectAndSnapshotAsync();

        Assert.True(harness.Status.IsConnected);
        Assert.True(harness.Status.IsListening);
        Assert.Equal(17321, harness.Status.Port);
        Assert.Equal("AA:BB:CC", harness.Status.Fingerprint);
        Assert.True(harness.Status.HasFingerprint);
        Assert.Equal("1 active Session", harness.Status.SessionSummary);
        Assert.Equal("Phone A", harness.Status.ActiveClient);
        Assert.True(harness.Status.HasActiveClient);
        Assert.True(harness.Status.TextFull);
        Assert.Equal("granted", harness.Status.TextStateCode);
        Assert.False(harness.Status.ShowFullTextNotice);
    }

    [Fact]
    public async Task A_delta_sequence_moves_the_status_view_model()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Push(Fixtures.Read("session_event.json"));
        await Wait.UntilAsync(() => harness.Status.ActiveClient == "Phone A");

        harness.Transport.Push(Fixtures.Read("text_changed.json"));
        await Wait.UntilAsync(() => !harness.Status.TextFull);
        Assert.Equal("restore_failed", harness.Status.TextStateCode);
        Assert.Equal("text_restore_failed", harness.Status.TextNotice?.Code);
        Assert.True(harness.Status.ShowFullTextNotice);
        Assert.True(harness.Status.CanRestore);

        harness.Transport.Push(Fixtures.Read("pairing_pending_changed.json"));
        await Wait.UntilAsync(() => harness.Status.HasPairingPending);
        Assert.Equal("Phone B", harness.Status.PairingPending!.ClientName);

        harness.Transport.Push(Fixtures.Read("autostart_changed.json"));
        await Wait.UntilAsync(() => harness.Status.HasAutostartFailure);
        Assert.Equal(
            "could not write the HKCU Run value: access denied",
            harness.Status.AutostartFailureMessage);

        harness.Transport.Push(Fixtures.WithRevision("session_changed.json", 19));
        await Wait.UntilAsync(() => harness.Status.SessionSummary == "no active Session");
        Assert.False(harness.Status.HasActiveClient);
        Assert.Equal(0, harness.Status.State.Session?.Count);
    }

    [Fact]
    public async Task Every_delta_of_one_refresh_batch_reaches_the_sink()
    {
        // A phone finishing pairing makes the core refresh once. Pairing
        // decided, the new saved Pairing, the Session and the cleared offer
        // all carry that refresh's one revision; the window must apply all of
        // them, not just the first.
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        const long revision = 19;
        harness.Transport.Push(Fixtures.WithRevision("session_changed.json", revision));
        harness.Transport.Push(Fixtures.Edit("pairings_changed.json", node =>
        {
            node["revision"] = revision;
            // The snapshot starts with Phone A; the batch brings the phone
            // that just finished pairing.
            node["pairings"]!.AsArray().Add(new JsonObject
            {
                ["id"] = "pair-2",
                ["name"] = "Phone B",
                ["capabilities"] = new JsonArray("pointer", "keyboard"),
                ["connected"] = true,
            });
        }));
        harness.Transport.Push(Fixtures.Edit("pairing_offer_changed.json", node =>
        {
            node["revision"] = revision;
            node["offer"] = null;
        }));

        await Wait.UntilAsync(() =>
            harness.Status.State.Session?.Count == 0
            && harness.Status.State.Pairings.Count == 2
            && harness.Status.State.PairingOffer is null);
        Assert.Equal("Phone B", harness.Status.State.Pairings[1].Name);
        Assert.True(harness.Status.State.Pairings[1].Connected);
        Assert.Equal(revision, harness.Status.State.Revision);
    }

    [Fact]
    public async Task A_snapshot_mid_stream_resynchronises_the_state()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var resync = Fixtures.WithRevision("snapshot.json", 40);
        harness.Transport.Push(resync);
        await Wait.UntilAsync(() => harness.Status.State.Revision == 40);

        // A delta older than the resync but newer than the first snapshot is
        // now stale and must not overwrite it.
        harness.Transport.Push(Fixtures.WithRevision("listener_changed.json", 20));
        await Task.Delay(50);
        Assert.False(harness.Status.RestartRequired);
        Assert.Equal(40, harness.Status.State.Revision);
    }

    [Fact]
    public async Task A_delta_before_the_snapshot_is_ignored()
    {
        // The review of #26 found that a non-revisioned `config_error` can be
        // written between `hello_ok` and `snapshot`. The bridge must survive
        // that and let the snapshot be the truth.
        await using var harness = BridgeHarness.Start();
        harness.Transport.Push(Fixtures.Read("hello_ok.json"));
        await Wait.UntilAsync(() => harness.Transport.Written.Any(line => line.Contains("\"subscribe\"")));

        harness.Transport.Push(Fixtures.Read("config_error.json"));
        harness.Transport.Push(Fixtures.WithRevision("listener_changed.json", 99));
        harness.Transport.Push(Fixtures.Read("snapshot.json"));

        await Wait.UntilAsync(() => harness.Status.HasSnapshot);
        Assert.Null(harness.Status.ConfigError);
        Assert.False(harness.Status.RestartRequired);
        Assert.Equal(17321, harness.Status.Port);
        Assert.Equal(7, harness.Status.State.Revision);
    }

    [Fact]
    public async Task A_protocol_refusal_is_a_displayable_state()
    {
        await using var harness = BridgeHarness.Start();
        harness.Transport.Push(Fixtures.Read("hello_ok.json"));
        harness.Transport.Push(Fixtures.Read("error.json"));

        await harness.Run;

        Assert.True(harness.Status.IsConnectionRefused);
        Assert.Equal("unknown_command", harness.Status.ConnectionCode);
        Assert.Equal("unknown request: bogus", harness.Status.ConnectionMessage);
        Assert.True(harness.Status.OffersClose);
    }

    [Fact]
    public async Task A_host_stopping_error_is_a_typed_stop()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Push(
            """{"proto":1,"kind":"error","code":"host_stopping","message":"the Host is shutting down"}""");

        await harness.Run;

        Assert.True(harness.Status.IsHostStopped);
        Assert.Equal("host_stopped", harness.Status.ConnectionCode);
        Assert.True(harness.Status.OffersClose);
    }

    [Fact]
    public async Task Prose_that_mentions_shutting_down_does_not_stop_a_live_feed()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Push(
            """{"proto":1,"kind":"error","code":"bad_request","message":"the Host is shutting down"}""");

        await Wait.UntilAsync(() => harness.Status.State.CommandError?.Code == "bad_request");
        Assert.True(harness.Status.IsConnected, "only the typed code may end the feed");
    }

    [Fact]
    public async Task A_closed_pipe_produces_the_documented_stopped_state()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Close();
        await Wait.UntilAsync(() => harness.Status.IsHostStopped);
        await harness.Run;

        Assert.True(harness.Status.IsHostStopped);
        Assert.Equal("host_stopped", harness.Status.ConnectionCode);
        Assert.True(harness.Status.OffersClose);
        Assert.False(harness.Status.IsConnected);
    }

    [Fact]
    public async Task A_missing_host_produces_the_host_not_running_state()
    {
        await using var harness = BridgeHarness.Start(
            new IOException("there is no pipe by that name"));

        await harness.Run;

        Assert.True(harness.Status.IsHostStopped);
        Assert.Equal("host_not_running", harness.Status.ConnectionCode);
        Assert.True(harness.Status.OffersClose);
    }

    [Fact]
    public async Task Window_show_and_navigate_commands_reach_the_window()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Push(Fixtures.Read("window_show.json"));
        await Wait.UntilAsync(() => harness.Window.Shows.Count == 1);
        Assert.True(harness.Window.Shows[0]);

        // The takeover seam: raise without stealing focus.
        harness.Transport.Push("""{"proto":1,"kind":"window_show","focus":false}""");
        await Wait.UntilAsync(() => harness.Window.Shows.Count == 2);
        Assert.False(harness.Window.Shows[1]);

        harness.Transport.Push(Fixtures.Read("window_navigate.json"));
        await Wait.UntilAsync(() => harness.Window.Navigations.Count == 1);
        Assert.Equal("pair", harness.Window.Navigations[0]);
    }

    [Fact]
    public async Task Window_visibility_is_written_as_a_protocol_line()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        await harness.Bridge.ReportVisibilityAsync(true);

        var line = Assert.Single(
            harness.Transport.Written,
            line => KindOf(line) == "window_visible");
        using var document = System.Text.Json.JsonDocument.Parse(line);
        Assert.True(document.RootElement.GetProperty("visible").GetBoolean());
    }

    [Fact]
    public async Task A_set_is_sent_as_a_field_level_json_line()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        Assert.True(await harness.Bridge.SetAsync("sensitivity", 1.5));

        var line = harness.Transport.Written.Last(line => KindOf(line) == "set");
        using var document = System.Text.Json.JsonDocument.Parse(line);
        Assert.Equal("sensitivity", document.RootElement.GetProperty("field").GetString());
        Assert.Equal(1.5, document.RootElement.GetProperty("value").GetDouble());
    }

    [Fact]
    public async Task Settings_fields_use_the_camel_case_wire_names()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        Assert.True(await harness.Bridge.SetAsync(ConfigFields.HostLayout, "ru"));
        Assert.True(await harness.Bridge.SetAsync(ConfigFields.StartMinimized, true));

        var fields = harness.Transport.Written
            .Where(line => KindOf(line) == "set")
            .Select(line =>
            {
                using var document = System.Text.Json.JsonDocument.Parse(line);
                return document.RootElement.GetProperty("field").GetString();
            })
            .ToList();
        Assert.Equal(["hostLayout", "startMinimized"], fields);
    }

    [Fact]
    public async Task Text_open_is_sent_as_a_typed_command()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        Assert.True(await harness.Bridge.TextOpenAsync());

        Assert.Contains(harness.Transport.Written, line => KindOf(line) == "text_open");
    }

    [Fact]
    public async Task A_rejected_set_is_surfaced_without_dropping_the_feed()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        harness.Transport.Push(
            """{"proto":1,"kind":"error","code":"invalid_value","message":"the port must be between 1 and 65535"}""");
        await Wait.UntilAsync(() => harness.Status.State.CommandError?.Code == "invalid_value");

        Assert.True(harness.Status.IsConnected, "a typo must not drop the connection");

        harness.Transport.Push(Fixtures.WithRevision("session_changed.json", 20));
        await Wait.UntilAsync(() => harness.Status.SessionSummary == "no active Session");
    }

    [Fact]
    public async Task Disconnect_is_sent_immediately_as_a_protocol_line()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        Assert.True(await harness.Bridge.DisconnectAsync());

        Assert.Contains(
            harness.Transport.Written,
            line => KindOf(line) == "disconnect");
    }

    [Fact]
    public async Task Quit_waits_for_the_hosts_reply()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var quit = harness.Bridge.QuitAsync(TimeSpan.FromSeconds(2));
        await Wait.UntilAsync(() => harness.Transport.Written.Any(line => KindOf(line) == "quit"));

        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"quitting"}""");

        Assert.True(await quit);
    }

    [Fact]
    public async Task Quit_gives_up_when_no_reply_arrives()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var quit = await harness.Bridge.QuitAsync(TimeSpan.FromMilliseconds(50));

        Assert.False(quit);
    }

    [Fact]
    public async Task Connecting_to_a_missing_pipe_times_out_instead_of_hanging()
    {
        var name = $"wandpad-missing-{Guid.NewGuid():N}";
        await using var transport = new Wandpad.HostWindow.Core.Ipc.NamedPipeTransport(
            name,
            TimeSpan.FromMilliseconds(100));

        var started = DateTime.UtcNow;
        await Assert.ThrowsAnyAsync<Exception>(() => transport.ConnectAsync(CancellationToken.None));
        Assert.True(
            DateTime.UtcNow - started < TimeSpan.FromSeconds(5),
            "a missing Host must produce a stopped state, not a hang");
    }

    [Fact]
    public async Task Pairing_commands_are_protocol_lines_and_their_reply_resolves_them()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var start = harness.Bridge.StartPairingAsync();
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_start"));
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing offer created"}""");
        Assert.True((await start).Ok);

        var cancel = harness.Bridge.CancelPairingAsync();
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_cancel"));
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing offer cancelled"}""");
        Assert.True((await cancel).Ok);

        var approve = harness.Bridge.ApprovePairingAsync("request-1");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_approve"));
        var approveLine = harness.Transport.Written.First(line => KindOf(line) == "pairing_approve");
        Assert.Contains("\"id\":\"request-1\"", approveLine);
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing approved"}""");
        Assert.True((await approve).Ok);

        var deny = harness.Bridge.DenyPairingAsync("request-1", "denied_by_user");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_deny"));
        var denyLine = harness.Transport.Written.First(line => KindOf(line) == "pairing_deny");
        Assert.Contains("\"id\":\"request-1\"", denyLine);
        Assert.Contains("\"reason\":\"denied_by_user\"", denyLine);
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing denied"}""");
        Assert.True((await deny).Ok);
    }

    [Fact]
    public async Task A_pairing_refusal_is_a_result_and_keeps_the_connection()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var approve = harness.Bridge.ApprovePairingAsync("gone");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_approve"));
        harness.Transport.Push(
            """
            {"proto":1,"kind":"error","code":"pairing_not_waiting",
             "message":"the pairing request is no longer waiting"}
            """);

        var result = await approve;
        Assert.False(result.Ok);
        Assert.Equal("pairing_not_waiting", result.Code);
        Assert.Equal("the pairing request is no longer waiting", result.Message);
        Assert.True(harness.Status.IsConnected, "a refusal is not a protocol failure");

        // The channel still carries the next command.
        var cancel = harness.Bridge.CancelPairingAsync();
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_cancel"));
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing offer cancelled"}""");
        Assert.True((await cancel).Ok);
    }

    [Fact]
    public async Task Takeover_allow_and_deny_and_revoke_are_protocol_lines()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var allow = harness.Bridge.AllowTakeoverAsync("takeover-1");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "takeover_allow"));
        var allowLine = harness.Transport.Written.First(line => KindOf(line) == "takeover_allow");
        Assert.Contains("\"id\":\"takeover-1\"", allowLine);
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"takeover allowed"}""");
        Assert.True((await allow).Ok);

        var deny = harness.Bridge.DenyTakeoverAsync("takeover-1", "not now");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "takeover_deny"));
        var denyLine = harness.Transport.Written.First(line => KindOf(line) == "takeover_deny");
        Assert.Contains("\"id\":\"takeover-1\"", denyLine);
        Assert.Contains("\"reason\":\"not now\"", denyLine);
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"takeover denied"}""");
        Assert.True((await deny).Ok);

        var revoke = harness.Bridge.RevokePairingAsync("pair-1");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_revoke"));
        var revokeLine = harness.Transport.Written.First(line => KindOf(line) == "pairing_revoke");
        Assert.Contains("\"id\":\"pair-1\"", revokeLine);
        harness.Transport.Push("""{"proto":1,"kind":"reply","text":"pairing revoked"}""");
        Assert.True((await revoke).Ok);
    }

    [Fact]
    public async Task A_stale_takeover_or_revoke_is_a_result_and_keeps_the_connection()
    {
        await using var harness = BridgeHarness.Start();
        await harness.ConnectAndSnapshotAsync();

        var allow = harness.Bridge.AllowTakeoverAsync("gone");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "takeover_allow"));
        harness.Transport.Push(
            """
            {"proto":1,"kind":"error","code":"takeover_not_waiting",
             "message":"the takeover request is no longer waiting"}
            """);
        var allowResult = await allow;
        Assert.False(allowResult.Ok);
        Assert.Equal("takeover_not_waiting", allowResult.Code);

        var revoke = harness.Bridge.RevokePairingAsync("gone");
        await Wait.UntilAsync(() => harness.Transport.Written.Any(
            line => KindOf(line) == "pairing_revoke"));
        harness.Transport.Push(
            """
            {"proto":1,"kind":"error","code":"pairing_not_found",
             "message":"that Pairing is no longer saved"}
            """);
        var revokeResult = await revoke;
        Assert.False(revokeResult.Ok);
        Assert.Equal("pairing_not_found", revokeResult.Code);
        Assert.True(harness.Status.IsConnected, "a refusal is not a protocol failure");
    }

    private static string KindOf(string line)
    {
        using var document = System.Text.Json.JsonDocument.Parse(line);
        return document.RootElement.GetProperty("kind").GetString()
            ?? throw new FormatException("a command has no kind");
    }
}
