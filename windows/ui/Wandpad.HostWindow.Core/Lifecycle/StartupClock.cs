namespace Wandpad.HostWindow.Core.Lifecycle;

/// <summary>Time and waiting, replaceable so retry tests stay deterministic.</summary>
public interface IStartupClock
{
    /// <summary>The current instant.</summary>
    DateTimeOffset Now { get; }

    /// <summary>Wait for <paramref name="delay"/>, or throw when cancelled.</summary>
    Task DelayAsync(TimeSpan delay, CancellationToken cancellationToken);
}

/// <summary>The real clock.</summary>
public sealed class SystemStartupClock : IStartupClock
{
    public DateTimeOffset Now => DateTimeOffset.UtcNow;

    public Task DelayAsync(TimeSpan delay, CancellationToken cancellationToken) =>
        Task.Delay(delay, cancellationToken);
}

/// <summary>How long and how often to retry the channel while the core starts.</summary>
public sealed record RetryPolicy(TimeSpan InitialDelay, TimeSpan MaximumDelay, TimeSpan Budget)
{
    /// <summary>Enough for a cold core start without a long, silent wait.</summary>
    public static RetryPolicy Default { get; } = new(
        TimeSpan.FromMilliseconds(100),
        TimeSpan.FromMilliseconds(1000),
        TimeSpan.FromSeconds(10));

    /// <summary>The next delay, doubled up to the ceiling.</summary>
    public TimeSpan Next(TimeSpan current)
    {
        var doubled = current.Ticks > MaximumDelay.Ticks / 2
            ? MaximumDelay
            : TimeSpan.FromTicks(current.Ticks * 2);
        return doubled > MaximumDelay ? MaximumDelay : doubled;
    }
}
