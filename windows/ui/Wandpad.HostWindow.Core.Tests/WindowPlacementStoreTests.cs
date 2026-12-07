using System.Text.Json;
using Wandpad.HostWindow.Core.Placement;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class WindowPlacementStoreTests : IDisposable
{
    private readonly string _directory = Path.Combine(
        Path.GetTempPath(),
        $"wandpad-placement-test-{Guid.NewGuid():N}");

    private string FilePath => Path.Combine(_directory, WindowPlacementStore.FileName);

    public void Dispose()
    {
        try
        {
            Directory.Delete(_directory, recursive: true);
        }
        catch (DirectoryNotFoundException)
        {
        }
    }

    [Fact]
    public void A_missing_file_loads_as_no_placement()
    {
        var store = new WindowPlacementStore(FilePath);

        Assert.Null(store.Load());
    }

    [Fact]
    public void A_saved_placement_round_trips()
    {
        var store = new WindowPlacementStore(FilePath);
        var placement = new WindowPlacement(new WindowRectangle(120, 80, 980, 720), 120, true);

        store.Save(placement);

        Assert.True(File.Exists(FilePath));
        Assert.Equal(placement, store.Load());
    }

    [Fact]
    public void Corrupt_json_loads_as_no_placement_instead_of_throwing()
    {
        Directory.CreateDirectory(_directory);
        File.WriteAllText(FilePath, "{ this is not json");
        var store = new WindowPlacementStore(FilePath);

        Assert.Null(store.Load());
    }

    [Fact]
    public void Truncated_json_loads_as_no_placement()
    {
        Directory.CreateDirectory(_directory);
        File.WriteAllText(FilePath, """{"schema":1,"bounds":""");
        var store = new WindowPlacementStore(FilePath);

        Assert.Null(store.Load());
    }

    [Fact]
    public void An_unknown_schema_is_ignored_rather_than_misread()
    {
        Directory.CreateDirectory(_directory);
        File.WriteAllText(
            FilePath,
            """{"schema":2,"bounds":{"x":1,"y":2,"width":900,"height":700},"dpi":96,"maximized":false}""");
        var store = new WindowPlacementStore(FilePath);

        Assert.Null(store.Load());
    }

    [Theory]
    [InlineData(0, 720)]
    [InlineData(-10, 720)]
    [InlineData(980, 0)]
    [InlineData(980, -20)]
    [InlineData(500_000, 720)]
    public void Invalid_geometry_loads_as_no_placement(int width, int height)
    {
        Directory.CreateDirectory(_directory);
        var json = JsonSerializer.Serialize(new
        {
            schema = 1,
            bounds = new { x = 100, y = 100, width, height },
            dpi = 96,
            maximized = false,
        });
        File.WriteAllText(FilePath, json);
        var store = new WindowPlacementStore(FilePath);

        Assert.Null(store.Load());
    }

    [Fact]
    public void The_default_store_lives_in_local_app_data_not_the_roaming_config()
    {
        var path = WindowPlacementStore.DefaultPath;
        var local = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Wandpad");

        Assert.StartsWith(local, path, StringComparison.OrdinalIgnoreCase);
        Assert.Equal("window-placement.json", Path.GetFileName(path));
        Assert.DoesNotContain(
            Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
            path,
            StringComparison.OrdinalIgnoreCase);
    }
}
