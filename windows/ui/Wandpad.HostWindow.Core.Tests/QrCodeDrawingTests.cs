using Wandpad.HostWindow.Core.Ipc;
using Wandpad.HostWindow.Core.Qr;
using Xunit;

namespace Wandpad.HostWindow.Core.Tests;

public sealed class QrCodeDrawingTests
{
    [Fact]
    public void The_pairing_uri_becomes_a_vector_outline_with_a_quiet_zone()
    {
        var snapshot = Assert.IsType<SnapshotMessage>(
            HostMessageParser.Parse(Fixtures.Read("snapshot.json")));
        var uri = snapshot.State.PairingOffer!.Uri;

        var drawing = QrCodeDrawing.Build(uri);

        Assert.True(drawing.Size > QrCodeDrawing.DefaultQuietZone * 2 + 21);
        Assert.NotEmpty(drawing.Shapes);
        foreach (var shape in drawing.Shapes)
        {
            Assert.True(shape.Vertices.Count >= 4);
            foreach (var vertex in shape.Vertices)
            {
                Assert.InRange(vertex.X, QrCodeDrawing.DefaultQuietZone, drawing.Size - QrCodeDrawing.DefaultQuietZone);
                Assert.InRange(vertex.Y, QrCodeDrawing.DefaultQuietZone, drawing.Size - QrCodeDrawing.DefaultQuietZone);
            }
        }
    }

    [Fact]
    public void The_same_uri_produces_the_same_geometry()
    {
        const string uri = "wandpad://pair?host=192.168.1.10&port=17321&token=abc";

        var first = QrCodeDrawing.Build(uri);
        var second = QrCodeDrawing.Build(uri);

        Assert.Equal(first.Size, second.Size);
        Assert.Equal(first.Shapes.Count, second.Shapes.Count);
        Assert.True(first.Shapes[0].Vertices.SequenceEqual(second.Shapes[0].Vertices));
    }

    [Fact]
    public void Empty_text_is_refused()
    {
        Assert.Throws<ArgumentException>(() => QrCodeDrawing.Build(string.Empty));
        Assert.Throws<ArgumentOutOfRangeException>(() => QrCodeDrawing.Build("x", -1));
    }
}
