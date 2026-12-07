using Wandpad.HostWindow.Core.Lifecycle;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

/// <summary>
/// The core/window resolution seam the installer depends on. The installer
/// puts the window payload in a <c>window</c> subdirectory of the install
/// directory, so a window started from there must walk up one level to find
/// <c>wandpad.exe</c>; a development publish folder keeps the flat layout.
/// </summary>
public sealed class CoreExecutableTests : IDisposable
{
    private readonly string _install;

    public CoreExecutableTests()
    {
        _install = Path.Combine(
            Path.GetTempPath(),
            "wandpad-core-resolve-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(_install);
    }

    public void Dispose()
    {
        try
        {
            Directory.Delete(_install, recursive: true);
        }
        catch (IOException)
        {
            // A failed cleanup must not fail the test.
        }
    }

    private string CreateCore(string directory)
    {
        Directory.CreateDirectory(directory);
        var path = Path.Combine(directory, CoreExecutable.FileName);
        File.WriteAllText(path, string.Empty);
        return path;
    }

    [Fact]
    public void The_installer_payload_layout_walks_up_to_the_install_directory()
    {
        var windowDirectory = Path.Combine(_install, "window");
        Directory.CreateDirectory(windowDirectory);
        var expected = CreateCore(_install);

        Assert.Equal(expected, CoreExecutable.Resolve(null, windowDirectory));
    }

    [Fact]
    public void A_flat_sibling_core_wins_over_the_install_directory()
    {
        var windowDirectory = Path.Combine(_install, "window");
        Directory.CreateDirectory(windowDirectory);
        CreateCore(_install);
        var expected = CreateCore(windowDirectory);

        Assert.Equal(expected, CoreExecutable.Resolve(null, windowDirectory));
    }

    [Fact]
    public void With_no_core_anywhere_the_usual_sibling_path_is_reported()
    {
        var windowDirectory = Path.Combine(_install, "window");
        Directory.CreateDirectory(windowDirectory);

        Assert.Equal(
            Path.Combine(windowDirectory, CoreExecutable.FileName),
            CoreExecutable.Resolve(null, windowDirectory));
    }

    [Fact]
    public void The_override_always_wins()
    {
        var windowDirectory = Path.Combine(_install, "window");
        Directory.CreateDirectory(windowDirectory);
        CreateCore(_install);

        Assert.Equal(
            Path.GetFullPath(@"D:\stub\wandpad.exe"),
            CoreExecutable.Resolve(@"D:\stub\wandpad.exe", windowDirectory));
    }
}
