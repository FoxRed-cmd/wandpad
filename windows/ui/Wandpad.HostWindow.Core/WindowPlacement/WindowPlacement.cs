namespace Wandpad.HostWindow.Core.Placement;

/// <summary>
/// A physical-pixel window rectangle. <see cref="WindowRectangle.X"/> and
/// <see cref="WindowRectangle.Y"/> are in the virtual-screen coordinate space
/// used by <c>AppWindow.MoveAndResize</c>; width and height are positive.
/// </summary>
public readonly record struct WindowRectangle(int X, int Y, int Width, int Height);

/// <summary>One display's usable area and effective DPI.</summary>
public readonly record struct DisplayAreaInfo(
    WindowRectangle WorkArea,
    uint Dpi,
    bool IsPrimary);

/// <summary>The placement persisted between launches, in physical pixels.</summary>
public sealed record WindowPlacement(
    WindowRectangle Bounds,
    uint Dpi,
    bool Maximized);

/// <summary>A placement clamped onto a display that still exists.</summary>
public sealed record RestoredWindowPlacement(WindowRectangle Bounds, bool Maximized);

/// <summary>
/// The pure restore rule: pick the display that still exists, rescale the size
/// when the DPI changed, and clamp the window fully into that display's work
/// area. A window saved on a monitor that is no longer connected therefore
/// becomes reachable instead of opening off-screen.
/// </summary>
public static class WindowPlacementPolicy
{
    /// <summary>A window smaller than this is treated as corrupt placement data.</summary>
    public const int MinimumDimension = 64;

    /// <summary>A window larger than this is treated as corrupt placement data.</summary>
    public const int MaximumDimension = 100_000;

    /// <summary>Whether a saved rectangle is plausible enough to restore.</summary>
    public static bool IsUsable(WindowRectangle bounds) =>
        bounds.Width is >= MinimumDimension and <= MaximumDimension
        && bounds.Height is >= MinimumDimension and <= MaximumDimension;

    /// <summary>
    /// Restore <paramref name="saved"/> against <paramref name="displays"/>.
    /// </summary>
    /// <param name="saved">The stored placement, or <c>null</c> when there is none.</param>
    /// <param name="displays">Every current display with its work area and DPI.</param>
    /// <param name="defaultBounds">
    /// The size and position to use when nothing valid was saved. The app
    /// computes this from its logical default size and the primary DPI.
    /// </param>
    public static RestoredWindowPlacement Restore(
        WindowPlacement? saved,
        IReadOnlyList<DisplayAreaInfo> displays,
        WindowRectangle defaultBounds)
    {
        var usable = displays
            .Where(display => display.WorkArea.Width > 0 && display.WorkArea.Height > 0)
            .ToList();
        if (usable.Count == 0)
        {
            // No display information: a caller-supplied default is still better
            // than an off-screen saved rectangle.
            return new RestoredWindowPlacement(defaultBounds, saved?.Maximized ?? false);
        }

        var primary = usable.FirstOrDefault(display => display.IsPrimary);
        if (primary.WorkArea.Width <= 0 || primary.WorkArea.Height <= 0)
        {
            primary = usable[0];
        }

        if (saved is not { } placement || !IsUsable(placement.Bounds))
        {
            return new RestoredWindowPlacement(Center(defaultBounds, primary), false);
        }

        var target = Choose(placement.Bounds, usable);
        var width = ScaleDimension(placement.Bounds.Width, placement.Dpi, target.Dpi);
        var height = ScaleDimension(placement.Bounds.Height, placement.Dpi, target.Dpi);

        width = Math.Clamp(width, 1, target.WorkArea.Width);
        height = Math.Clamp(height, 1, target.WorkArea.Height);

        // Fully inside the chosen work area: a window dragged half off a monitor
        // is pulled back, and a stale monitor coordinate cannot hide it.
        var x = Math.Clamp(
            placement.Bounds.X,
            target.WorkArea.X,
            target.WorkArea.X + target.WorkArea.Width - width);
        var y = Math.Clamp(
            placement.Bounds.Y,
            target.WorkArea.Y,
            target.WorkArea.Y + target.WorkArea.Height - height);

        return new RestoredWindowPlacement(
            new WindowRectangle(x, y, width, height),
            placement.Maximized);
    }

    private static DisplayAreaInfo Choose(
        WindowRectangle saved,
        IReadOnlyList<DisplayAreaInfo> displays)
    {
        var centerX = (long)saved.X + (saved.Width / 2L);
        var centerY = (long)saved.Y + (saved.Height / 2L);

        foreach (var display in displays)
        {
            if (Contains(display.WorkArea, centerX, centerY))
            {
                return display;
            }
        }

        var best = displays[0];
        var bestIntersection = -1L;
        foreach (var display in displays)
        {
            var intersection = IntersectionArea(saved, display.WorkArea);
            if (intersection > bestIntersection)
            {
                best = display;
                bestIntersection = intersection;
            }
        }
        if (bestIntersection > 0)
        {
            return best;
        }

        // The saved monitor is gone: use the display whose centre is nearest.
        var nearest = displays[0];
        var nearestDistance = long.MaxValue;
        foreach (var display in displays)
        {
            var dx = (long)display.WorkArea.X + (display.WorkArea.Width / 2L) - centerX;
            var dy = (long)display.WorkArea.Y + (display.WorkArea.Height / 2L) - centerY;
            var distance = (dx * dx) + (dy * dy);
            if (distance < nearestDistance)
            {
                nearest = display;
                nearestDistance = distance;
            }
        }
        return nearest;
    }

    private static WindowRectangle Center(WindowRectangle bounds, DisplayAreaInfo display)
    {
        var width = Math.Clamp(bounds.Width, 1, display.WorkArea.Width);
        var height = Math.Clamp(bounds.Height, 1, display.WorkArea.Height);
        return new WindowRectangle(
            display.WorkArea.X + ((display.WorkArea.Width - width) / 2),
            display.WorkArea.Y + ((display.WorkArea.Height - height) / 2),
            width,
            height);
    }

    private static int ScaleDimension(int value, uint savedDpi, uint targetDpi)
    {
        if (savedDpi is < 48 or > 768 || targetDpi is < 48 or > 768)
        {
            return value;
        }
        var scaled = Math.Round(
            value * (double)targetDpi / savedDpi,
            MidpointRounding.AwayFromZero);
        return (int)Math.Clamp(scaled, 1.0, MaximumDimension);
    }

    private static bool Contains(WindowRectangle area, long x, long y) =>
        x >= area.X
        && x < (long)area.X + area.Width
        && y >= area.Y
        && y < (long)area.Y + area.Height;

    private static long IntersectionArea(WindowRectangle left, WindowRectangle right)
    {
        var width = Math.Min(
            (long)left.X + left.Width,
            (long)right.X + right.Width) - Math.Max(left.X, right.X);
        var height = Math.Min(
            (long)left.Y + left.Height,
            (long)right.Y + right.Height) - Math.Max(left.Y, right.Y);
        return width <= 0 || height <= 0 ? 0 : width * height;
    }
}
