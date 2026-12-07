using System.Text.Json;

namespace Wandpad.HostWindow.Core.Placement;

/// <summary>
/// Loads and saves the Host window's size and position. This is a window-owned
/// preference, not Host config: it lives under <c>%LOCALAPPDATA%\Wandpad\</c>
/// and never touches the roaming <c>config.toml</c> the core owns.
///
/// Any unreadable, corrupt or implausible file is treated as "no placement";
/// the caller then opens the default window instead of failing to start.
/// </summary>
public sealed class WindowPlacementStore
{
    /// <summary>The file name inside the Wandpad local-data directory.</summary>
    public const string FileName = "window-placement.json";

    private const int SchemaVersion = 1;

    private static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
    };

    public WindowPlacementStore(string path) => Path = path;

    /// <summary>The file this store reads and writes.</summary>
    public string Path { get; }

    /// <summary>The default path for the current user's window placement.</summary>
    public static string DefaultPath => System.IO.Path.Combine(DefaultDirectory, FileName);

    /// <summary>The window-owned local-data directory, separate from roaming config.</summary>
    public static string DefaultDirectory => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Wandpad");

    /// <summary>The store the app uses for this user.</summary>
    public static WindowPlacementStore ForCurrentUser() => new(DefaultPath);

    /// <summary>The saved placement, or <c>null</c> when there is none or it is unusable.</summary>
    public WindowPlacement? Load()
    {
        if (!File.Exists(Path))
        {
            return null;
        }

        try
        {
            var file = JsonSerializer.Deserialize<PlacementFile>(
                File.ReadAllText(Path),
                Options);
            if (file is null
                || file.Schema != SchemaVersion
                || !WindowPlacementPolicy.IsUsable(file.Bounds))
            {
                return null;
            }
            return new WindowPlacement(file.Bounds, file.Dpi, file.Maximized);
        }
        catch (Exception error) when (error is JsonException
            or IOException
            or UnauthorizedAccessException
            or NotSupportedException)
        {
            // A corrupt or unreadable preference must never stop the window
            // from opening; the default placement is always usable.
            return null;
        }
    }

    /// <summary>Write the placement atomically so a crash cannot leave half a file.</summary>
    public void Save(WindowPlacement placement)
    {
        var directory = System.IO.Path.GetDirectoryName(Path);
        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }

        var file = new PlacementFile(
            SchemaVersion,
            placement.Bounds,
            placement.Dpi,
            placement.Maximized);
        var temporary = Path + ".tmp";
        File.WriteAllText(temporary, JsonSerializer.Serialize(file, Options));
        File.Move(temporary, Path, overwrite: true);
    }

    private sealed record PlacementFile(
        int Schema,
        WindowRectangle Bounds,
        uint Dpi,
        bool Maximized);
}
