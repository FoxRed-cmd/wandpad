using Wandpad.HostWindow.Core.Bridge;
using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.Lifecycle;
using Wandpad.HostWindow.Core.State;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class HostStartupTests
{
    [Fact]
    public async Task No_core_starts_it_and_then_connects()
    {
        var (startup, sink, launcher, _) = Build(
            Unavailable(),
            ConnectThenStop());

        var final = await startup.StartAsync();

        Assert.Equal(1, launcher.Launches);
        Assert.True(
            sink.Connections.Exists(status => status.State == HostConnectionState.StartingCore),
            "the window says it is starting the Host");
        Assert.True(
            sink.Connections.Exists(status => status.State == HostConnectionState.Connected),
            "the window connected once the core answered");
        Assert.True(final.State == HostConnectionState.Stopped);
        Assert.True(sink.Status.IsHostStopped);
        Assert.True(sink.Status.OffersClose);
        Assert.True(sink.Status.IsHostUnavailable);
    }

    [Fact]
    public async Task A_core_that_cannot_start_names_the_expected_path()
    {
        var (startup, sink, launcher, _) = Build(Unavailable());
        launcher.Failure = new FileNotFoundException(
            $"the Host executable was not found at {launcher.ExecutablePath}",
            launcher.ExecutablePath);

        var final = await startup.StartAsync();

        Assert.Equal(HostConnectionState.StartFailed, final.State);
        Assert.True(sink.Status.IsStartFailed);
        Assert.Equal(launcher.ExecutablePath, sink.Status.CorePath);
        Assert.Contains(launcher.ExecutablePath, sink.Status.ConnectionMessage);
        Assert.True(sink.Status.OffersClose);
        Assert.True(sink.Status.IsHostUnavailable);
        Assert.Equal(1, launcher.Launches);
    }

    [Fact]
    public async Task A_core_that_exits_during_startup_fails_with_its_path()
    {
        var (startup, sink, launcher, _) = Build(Unavailable(), Unavailable());
        launcher.Exited = true;

        var final = await startup.StartAsync();

        Assert.Equal(HostConnectionState.StartFailed, final.State);
        Assert.Equal(launcher.ExecutablePath, final.CorePath);
        Assert.Contains("Host stopped", final.Message);
        Assert.True(sink.Status.IsStartFailed);
    }

    [Fact]
    public async Task A_host_that_stops_after_connecting_is_reported_stopped_without_launching()
    {
        var (startup, sink, launcher, _) = Build(ConnectThenStop());

        var final = await startup.StartAsync();

        Assert.Equal(0, launcher.Launches);
        Assert.Equal(HostConnectionState.Stopped, final.State);
        Assert.Equal("host_stopped", final.Code);
        Assert.True(sink.Status.IsHostStopped);
        Assert.DoesNotContain(
            sink.Connections,
            status => status.State == HostConnectionState.StartingCore);
    }

    [Fact]
    public async Task Retrying_is_bounded_and_the_delay_grows()
    {
        var transports = Enumerable.Range(0, 8).Select(_ => Unavailable()).ToArray();
        var (startup, sink, launcher, clock) = Build(
            new RetryPolicy(
                TimeSpan.FromMilliseconds(100),
                TimeSpan.FromMilliseconds(400),
                TimeSpan.FromSeconds(1)),
            transports);

        var final = await startup.StartAsync();

        Assert.Equal(HostConnectionState.StartFailed, final.State);
        Assert.True(sink.Status.IsStartFailed);
        Assert.Equal(1, launcher.Launches);
        Assert.NotEmpty(clock.Delays);
        Assert.All(clock.Delays, delay =>
            Assert.True(delay <= TimeSpan.FromMilliseconds(400), $"delay {delay} exceeded the ceiling"));
        Assert.Equal(clock.Delays.OrderBy(delay => delay), clock.Delays);
        Assert.True(
            clock.Elapsed <= TimeSpan.FromSeconds(1.5),
            "the retry budget bounds the clock, got " + clock.Elapsed);
    }

    [Fact]
    public async Task Cancellation_stops_retrying_without_a_start_failure()
    {
        var (startup, sink, launcher, clock) = Build(Unavailable());
        using var cancellation = new CancellationTokenSource();
        clock.OnDelay = cancellation.Cancel;

        var final = await startup.StartAsync(cancellation.Token);

        Assert.Equal(1, launcher.Launches);
        Assert.NotEqual(HostConnectionState.StartFailed, final.State);
        Assert.True(
            sink.Status.IsStartingCore,
            "cancellation leaves the last truthful state, not an error");
        Assert.False(
            sink.Status.IsHostUnavailable,
            "starting the core is transient, not a dead Host to report");
        Assert.True(clock.Elapsed < TimeSpan.FromSeconds(1));
    }

    [Fact]
    public void The_core_executable_defaults_to_a_sibling_and_honours_the_override()
    {
        Assert.Equal(
            Path.Combine(@"C:\Program Files\Wandpad", "wandpad.exe"),
            CoreExecutable.Resolve(null, @"C:\Program Files\Wandpad"));
        Assert.Equal(
            Path.GetFullPath(@"D:\stub\wandpad.exe"),
            CoreExecutable.Resolve(@"D:\stub\wandpad.exe", @"C:\Program Files\Wandpad"));
    }

    [Fact]
    public void The_page_argument_defaults_to_status_and_understands_pair()
    {
        Assert.Equal(WindowPage.Status, WindowPageArgument.Parse([]));
        Assert.Equal(
            WindowPage.Pair,
            WindowPageArgument.Parse(["--page", "pair"]));
        Assert.Equal(
            WindowPage.Settings,
            WindowPageArgument.Parse(["ignored", "--page", "settings"]));
        Assert.Equal(
            WindowPage.Status,
            WindowPageArgument.Parse(["--page", "invented"]));
        Assert.Equal("pair", WindowPageArgument.Tag(WindowPage.Pair));
    }

    private static ScriptedTransport Unavailable() =>
        new() { ConnectException = new IOException("there is no pipe by that name") };

    private static ScriptedTransport ConnectThenStop()
    {
        var transport = new ScriptedTransport();
        transport.Push(Fixtures.Read("hello_ok.json"));
        transport.Push(Fixtures.Read("snapshot.json"));
        transport.Close();
        return transport;
    }

    private static (HostStartup, RecordingSink, FakeLauncher, FakeClock) Build(
        params ScriptedTransport[] transports) =>
        Build(RetryPolicy.Default, transports);

    private static (HostStartup, RecordingSink, FakeLauncher, FakeClock) Build(
        RetryPolicy policy,
        params ScriptedTransport[] transports)
    {
        var queue = new Queue<ScriptedTransport>(transports);
        var sink = new RecordingSink();
        var launcher = new FakeLauncher();
        var clock = new FakeClock();
        var startup = new HostStartup(
            sink,
            stateSink => new HostBridge(queue.Dequeue(), stateSink),
            launcher,
            clock,
            policy);
        return (startup, sink, launcher, clock);
    }

    private sealed class FakeLauncher : ICoreLauncher
    {
        public string ExecutablePath { get; } = @"C:\stub\wandpad.exe";

        public Exception? Failure { get; set; }

        public bool Exited { get; set; }

        public int Launches { get; private set; }

        public Task<ICoreProcess> LaunchAsync(CancellationToken cancellationToken)
        {
            Launches++;
            if (Failure is not null)
            {
                return Task.FromException<ICoreProcess>(Failure);
            }
            return Task.FromResult<ICoreProcess>(new FakeProcess(() => Exited));
        }
    }

    private sealed class FakeProcess(Func<bool> hasExited) : ICoreProcess
    {
        public bool HasExited => hasExited();

        public void Dispose()
        {
        }
    }

    private sealed class FakeClock : IStartupClock
    {
        private DateTimeOffset _now = DateTimeOffset.UnixEpoch;

        public List<TimeSpan> Delays { get; } = [];

        public Action? OnDelay { get; set; }

        public DateTimeOffset Now => _now;

        public TimeSpan Elapsed => _now - DateTimeOffset.UnixEpoch;

        public Task DelayAsync(TimeSpan delay, CancellationToken cancellationToken)
        {
            cancellationToken.ThrowIfCancellationRequested();
            Delays.Add(delay);
            _now += delay;
            OnDelay?.Invoke();
            return Task.CompletedTask;
        }
    }
}
