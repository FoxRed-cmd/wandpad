using Wandpad.HostWindow.Core.Placement;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class WindowPlacementPolicyTests
{
    private static readonly WindowRectangle Default = new(0, 0, 980, 720);

    private static readonly DisplayAreaInfo Primary = new(
        new WindowRectangle(0, 0, 1920, 1040),
        96,
        true);

    private static readonly DisplayAreaInfo Secondary = new(
        new WindowRectangle(1920, 0, 2560, 1400),
        144,
        false);

    private static readonly DisplayAreaInfo[] TwoDisplays = [Primary, Secondary];

    [Fact]
    public void A_saved_placement_on_the_same_display_is_kept()
    {
        var saved = new WindowPlacement(new WindowRectangle(100, 120, 900, 700), 96, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(100, 120, 900, 700), restored.Bounds);
        Assert.False(restored.Maximized);
    }

    [Fact]
    public void No_saved_placement_centers_the_default_on_the_primary_display()
    {
        var restored = WindowPlacementPolicy.Restore(null, TwoDisplays, Default);

        Assert.Equal(new WindowRectangle(470, 160, 980, 720), restored.Bounds);
        Assert.False(restored.Maximized);
    }

    [Fact]
    public void A_placement_from_a_removed_monitor_is_clamped_onto_a_remaining_one()
    {
        // The window was last on a monitor to the right that is now gone.
        var saved = new WindowPlacement(new WindowRectangle(3000, 100, 980, 720), 96, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(940, 100, 980, 720), restored.Bounds);
    }

    [Fact]
    public void A_visible_placement_on_a_second_monitor_is_kept()
    {
        var saved = new WindowPlacement(new WindowRectangle(2200, 200, 980, 720), 144, false);

        var restored = WindowPlacementPolicy.Restore(saved, TwoDisplays, Default);

        Assert.Equal(new WindowRectangle(2200, 200, 980, 720), restored.Bounds);
    }

    [Fact]
    public void A_negative_origin_is_clamped_fully_into_the_work_area()
    {
        var saved = new WindowPlacement(new WindowRectangle(-500, -300, 980, 720), 96, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(0, 0, 980, 720), restored.Bounds);
    }

    [Fact]
    public void A_larger_dpi_scales_the_saved_size_to_the_target_display()
    {
        var saved = new WindowPlacement(new WindowRectangle(2000, 100, 980, 700), 96, false);

        var restored = WindowPlacementPolicy.Restore(saved, TwoDisplays, Default);

        // 150% of 980x700 is 1470x1050, which fits the 2560x1400 work area.
        Assert.Equal(new WindowRectangle(2000, 100, 1470, 1050), restored.Bounds);
    }

    [Fact]
    public void A_smaller_dpi_scales_the_saved_size_down()
    {
        var saved = new WindowPlacement(new WindowRectangle(100, 100, 1470, 1050), 144, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(100, 100, 980, 700), restored.Bounds);
    }

    [Fact]
    public void An_oversized_window_is_clamped_to_the_work_area()
    {
        var saved = new WindowPlacement(new WindowRectangle(0, 0, 4000, 3000), 96, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(0, 0, 1920, 1040), restored.Bounds);
    }

    [Fact]
    public void Invalid_saved_geometry_uses_the_default_centered_on_the_primary()
    {
        foreach (var bounds in new[]
                 {
                     new WindowRectangle(100, 100, 0, 720),
                     new WindowRectangle(100, 100, 980, -1),
                     new WindowRectangle(100, 100, 500_000, 720),
                 })
        {
            var saved = new WindowPlacement(bounds, 96, true);

            var restored = WindowPlacementPolicy.Restore(saved, TwoDisplays, Default);

            Assert.Equal(new WindowRectangle(470, 160, 980, 720), restored.Bounds);
            Assert.False(restored.Maximized, "a corrupt placement must not restore maximized");
        }
    }

    [Fact]
    public void A_maximized_window_keeps_its_maximized_flag()
    {
        var saved = new WindowPlacement(new WindowRectangle(100, 100, 980, 720), 96, true);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.True(restored.Maximized);
        Assert.Equal(new WindowRectangle(100, 100, 980, 720), restored.Bounds);
    }

    [Fact]
    public void No_displays_falls_back_to_the_default_bounds()
    {
        var saved = new WindowPlacement(new WindowRectangle(100, 100, 900, 700), 96, true);

        var restored = WindowPlacementPolicy.Restore(saved, [], Default);

        Assert.Equal(Default, restored.Bounds);
        Assert.True(restored.Maximized);
    }

    [Fact]
    public void A_zero_dpi_never_scales_the_size()
    {
        var saved = new WindowPlacement(new WindowRectangle(100, 100, 900, 700), 0, false);

        var restored = WindowPlacementPolicy.Restore(saved, [Primary], Default);

        Assert.Equal(new WindowRectangle(100, 100, 900, 700), restored.Bounds);
    }
}
