using System.Text.Json;
using Wandpad.HostWindow.Core.Ipc;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

/// <summary>
/// The C# half of the shared IPC contract: every fixture the Rust tests check
/// must parse here too, as the message direction the index declares.
/// </summary>
public sealed class FixtureTests
{
    [Fact]
    public void Every_client_fixture_parses_as_a_client_message()
    {
        var (clientKinds, _) = Fixtures.Index();
        var seen = new HashSet<string>();
        foreach (var path in Fixtures.MessageFiles)
        {
            var kind = KindOf(path);
            if (!clientKinds.Contains(kind))
            {
                continue;
            }

            var message = ClientMessageParser.Parse(File.ReadAllText(path));
            Assert.Equal(kind, message.Kind);
            Assert.Equal(ProtocolVersion.Current, message.Proto);
            seen.Add(kind);
        }

        Assert.Equal(clientKinds, seen);
    }

    [Fact]
    public void Every_server_fixture_parses_as_a_host_message()
    {
        var (_, serverKinds) = Fixtures.Index();
        var seen = new HashSet<string>();
        foreach (var path in Fixtures.MessageFiles)
        {
            var kind = KindOf(path);
            if (!serverKinds.Contains(kind))
            {
                continue;
            }

            var message = HostMessageParser.Parse(File.ReadAllText(path));
            Assert.NotNull(message);
            seen.Add(kind);
        }

        Assert.Equal(serverKinds, seen);
    }

    [Fact]
    public void The_snapshot_fixture_carries_every_displayed_section()
    {
        var message = Assert.IsType<SnapshotMessage>(
            HostMessageParser.Parse(Fixtures.Read("snapshot.json")));

        Assert.Equal(7, message.Revision);
        Assert.Equal("0.1.0", message.State.Version);
        Assert.Equal(17321, message.State.Listener.Port);
        Assert.True(message.State.Listener.Listening);
        Assert.Equal("AA:BB:CC", message.State.Fingerprint);
        Assert.Equal("192.168.1.10", message.State.Advertisement.Host);
        Assert.Equal(17321, message.State.Advertisement.Port);
        Assert.Equal(1, message.State.Session.Count);
        Assert.Equal("Phone A", message.State.Session.ActiveClient);
        Assert.Equal("granted", message.State.Text.State);
        Assert.True(message.State.Text.TextFull);
        Assert.Single(message.State.Pairings);
        Assert.NotNull(message.State.PairingOffer);
        Assert.NotNull(message.State.PairingPending);
        Assert.NotNull(message.State.TakeoverPending);
        Assert.Equal("settled", message.State.Autostart.State);
        Assert.Equal(17321, message.State.Config.Port);
        Assert.Null(message.State.ConfigWarning);
    }

    [Fact]
    public void A_delta_fixture_keeps_its_revision_and_typed_payload()
    {
        var message = Assert.IsType<TextChangedMessage>(
            HostMessageParser.Parse(Fixtures.Read("text_changed.json")));

        Assert.Equal(11, message.Revision);
        Assert.Equal("restore_failed", message.Text.State);
        Assert.False(message.Text.TextFull);
        Assert.True(message.Text.CanRestore);
        Assert.Equal("text_restore_failed", message.Text.Notice?.Code);
    }

    [Fact]
    public void An_unknown_host_message_kind_is_refused()
    {
        var error = Assert.Throws<FormatException>(() =>
            HostMessageParser.Parse("""{"proto":1,"kind":"invented"}"""));
        Assert.Contains("invented", error.Message);
    }

    [Fact]
    public void An_unknown_client_message_kind_is_refused()
    {
        var error = Assert.Throws<FormatException>(() =>
            ClientMessageParser.Parse("""{"proto":1,"kind":"invented"}"""));
        Assert.Contains("invented", error.Message);
    }

    [Fact]
    public void Pairing_client_fixtures_carry_the_fields_the_window_sends()
    {
        var start = ClientMessageParser.Parse(Fixtures.Read("pairing_start.json"));
        Assert.Equal("pairing_start", start.Kind);

        var cancel = ClientMessageParser.Parse(Fixtures.Read("pairing_cancel.json"));
        Assert.Equal("pairing_cancel", cancel.Kind);

        var approve = ClientMessageParser.Parse(Fixtures.Read("pairing_approve.json"));
        Assert.Equal("pairing_approve", approve.Kind);
        Assert.Equal("request-1", approve.Id);

        var deny = ClientMessageParser.Parse(Fixtures.Read("pairing_deny.json"));
        Assert.Equal("pairing_deny", deny.Kind);
        Assert.Equal("request-1", deny.Id);
        Assert.Equal("denied_by_user", deny.Reason);

        var revoke = ClientMessageParser.Parse(Fixtures.Read("pairing_revoke.json"));
        Assert.Equal("pairing_revoke", revoke.Kind);
        Assert.Equal("pair-1", revoke.Id);

        var allow = ClientMessageParser.Parse(Fixtures.Read("takeover_allow.json"));
        Assert.Equal("takeover_allow", allow.Kind);
        Assert.Equal("takeover-1", allow.Id);

        var takeoverDeny = ClientMessageParser.Parse(Fixtures.Read("takeover_deny.json"));
        Assert.Equal("takeover_deny", takeoverDeny.Kind);
        Assert.Equal("takeover-1", takeoverDeny.Id);
        Assert.Equal("not now", takeoverDeny.Reason);
    }

    [Fact]
    public void The_window_commands_serialise_as_camel_case_json_lines()
    {
        var quit = ClientMessageParser.Parse(ClientMessages.Command("quit"));
        Assert.Equal("quit", quit.Kind);
        Assert.Equal(ProtocolVersion.Current, quit.Proto);

        var set = ClientMessageParser.Parse(ClientMessages.Set("port", 18000));
        Assert.Equal("set", set.Kind);
        Assert.Equal("port", set.Field);
        Assert.Equal(18000, set.Value!.Value.GetInt32());
    }

    private static string KindOf(string path)
    {
        using var document = JsonDocument.Parse(File.ReadAllText(path));
        return document.RootElement.GetProperty("kind").GetString()
            ?? throw new FormatException($"{path} has no kind");
    }
}
