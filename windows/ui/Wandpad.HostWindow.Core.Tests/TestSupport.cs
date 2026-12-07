using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.State;
using Wandpad.HostWindow.Core.ViewModels;

namespace Wandpad.HostWindow.Core.Tests;

internal static class Fixtures
{
    public static string Directory => Path.Combine(AppContext.BaseDirectory, "ipc-fixtures");

    public static string Read(string name) => File.ReadAllText(Path.Combine(Directory, name));

    /// <summary>The fixture with its <c>revision</c> replaced, for ordering tests.</summary>
    public static string WithRevision(string name, long revision) =>
        Edit(name, node => node["revision"] = revision);

    /// <summary>Mutate a copy of a fixture without editing the shared file.</summary>
    public static string Edit(string name, Action<JsonNode> edit)
    {
        var node = JsonNode.Parse(Read(name))
            ?? throw new InvalidOperationException($"{name} is null");
        edit(node);
        return node.ToJsonString();
    }

    public static IEnumerable<string> MessageFiles =>
        System.IO.Directory
            .EnumerateFiles(Directory, "*.json")
            .Where(path => Path.GetFileName(path) != "messages.json");

    public static (HashSet<string> Client, HashSet<string> Server) Index()
    {
        var node = JsonNode.Parse(Read("messages.json"))?.AsObject()
            ?? throw new InvalidOperationException("messages.json is not a JSON object");
        static HashSet<string> Strings(JsonNode? node) =>
            node?.AsArray().Select(entry => entry!.GetValue<string>()).ToHashSet()
            ?? throw new InvalidOperationException("the index is missing a message list");
        return (Strings(node["clientMessages"]), Strings(node["serverMessages"]));
    }
}

/// <summary>Records the core's typed window commands instead of showing a UI.</summary>
internal sealed class FakeWindowCommands : IWindowCommandSink
{
    public List<bool> Shows { get; } = [];

    public List<string> Navigations { get; } = [];

    public void Show(bool focus) => Shows.Add(focus);

    public void Navigate(string page) => Navigations.Add(page);
}

/// <summary>Records every connection status a startup state machine reports.</summary>
internal sealed class RecordingSink : IHostStateSink
{
    public StatusViewModel Status { get; } = new();

    public List<HostConnectionStatus> Connections { get; } = [];

    public void ApplyState(HostState state) => Status.ApplyState(state);

    public void ApplyConnection(HostConnectionStatus status)
    {
        Connections.Add(status);
        Status.ApplyConnection(status);
    }
}

internal sealed class ScriptedTransport : IHostTransport
{
    private readonly System.Threading.Channels.Channel<string> _lines =
        System.Threading.Channels.Channel.CreateUnbounded<string>();

    private readonly ConcurrentQueue<string> _written = new();

    /// <summary>When set, <see cref="ConnectAsync"/> throws it, like a missing pipe.</summary>
    public Exception? ConnectException { get; init; }

    public IReadOnlyList<string> Written => _written.ToArray();

    public Task ConnectAsync(CancellationToken cancellationToken) =>
        ConnectException is null ? Task.CompletedTask : Task.FromException(ConnectException);

    public async Task<string?> ReadLineAsync(CancellationToken cancellationToken)
    {
        try
        {
            return await _lines.Reader.ReadAsync(cancellationToken);
        }
        catch (System.Threading.Channels.ChannelClosedException)
        {
            return null;
        }
    }

    public Task WriteLineAsync(string line, CancellationToken cancellationToken)
    {
        _written.Enqueue(line);
        return Task.CompletedTask;
    }

    public void Push(string line) => _lines.Writer.TryWrite(line);

    public void Close() => _lines.Writer.TryComplete();

    public ValueTask DisposeAsync()
    {
        _lines.Writer.TryComplete();
        return ValueTask.CompletedTask;
    }
}

internal sealed class BridgeHarness : IAsyncDisposable
{
    public StatusViewModel Status { get; } = new();

    public FakeWindowCommands Window { get; } = new();

    public ScriptedTransport Transport { get; }

    public HostBridge Bridge { get; }

    public Task Run { get; }

    private BridgeHarness(Exception? connectException)
    {
        Transport = new ScriptedTransport { ConnectException = connectException };
        Bridge = new HostBridge(Transport, Status, Window);
        Run = Bridge.RunAsync();
    }

    public static BridgeHarness Start(Exception? connectException = null) =>
        new(connectException);

    public async Task ConnectAndSnapshotAsync(string snapshot = "snapshot.json")
    {
        Transport.Push(Fixtures.Read("hello_ok.json"));
        await Wait.UntilAsync(() => Transport.Written.Any(line => line.Contains("\"subscribe\"")));
        Transport.Push(Fixtures.Read(snapshot));
        await Wait.UntilAsync(() => Status.HasSnapshot);
    }

    public async ValueTask DisposeAsync()
    {
        Transport.Close();
        try
        {
            await Run;
        }
        catch (Exception)
        {
            // A test may dispose before the bridge consumed its script.
        }
        await Bridge.DisposeAsync();
    }
}

internal static class Wait
{
    public static async Task UntilAsync(Func<bool> condition, string? because = null)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(5);
        while (!condition())
        {
            if (DateTime.UtcNow > deadline)
            {
                throw new TimeoutException(because ?? "the condition was not met in time");
            }
            await Task.Delay(10);
        }
    }
}
