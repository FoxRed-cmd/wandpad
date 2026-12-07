using Net.Codecrete.QrCodeGenerator;

namespace Wandpad.HostWindow.Core.Qr;

/// <summary>One corner of a filled outline, in module units.</summary>
public readonly record struct QrVertex(int X, int Y);

/// <summary>A closed polygon around dark modules, in module units.</summary>
public sealed record QrShape(IReadOnlyList<QrVertex> Vertices);

/// <summary>
/// A vector drawing of one QR symbol. The view turns the polygons into a single
/// XAML <c>Path</c> and scales it with a <c>Viewbox</c>, so every module edge
/// stays a vector edge at any window size and display scaling.
/// </summary>
public sealed record QrDrawing(int Size, IReadOnlyList<QrShape> Shapes);

/// <summary>
/// Encodes the pairing URI into QR geometry. No image is rendered or written to
/// disk; nothing here knows about WinUI.
/// </summary>
public static class QrCodeDrawing
{
    /// <summary>The standard's quiet zone, in modules.</summary>
    public const int DefaultQuietZone = 4;

    /// <summary>
    /// Build the dark-module outline for <paramref name="text"/>, with the
    /// quiet zone included in <see cref="QrDrawing.Size"/> so scanners see the
    /// same margin at every scale.
    /// </summary>
    public static QrDrawing Build(string text, int quietZone = DefaultQuietZone)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(text);
        ArgumentOutOfRangeException.ThrowIfNegative(quietZone);

        var code = QrCode.EncodeText(text, QrCode.Ecc.Medium);
        var shapes = code
            .ToOutlines()
            .Select(polygon => new QrShape(
                polygon.Vertices
                    .Select(vertex => new QrVertex(vertex.X + quietZone, vertex.Y + quietZone))
                    .ToArray()))
            .ToArray();
        return new QrDrawing(code.Size + (2 * quietZone), shapes);
    }
}
