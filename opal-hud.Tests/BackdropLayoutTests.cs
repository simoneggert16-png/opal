using Opal;
using Xunit;

namespace Opal.Tests;

public class BackdropLayoutTests
{
    private const double ScaleX = 1.10;
    private const double ScaleY = 1.12;

    private static (double Left, double Right, double Top, double Bottom) ComputeTransformedBounds(
        double backdropW, double backdropH, double offsetX, double offsetY)
    {
        // TransformGroup applies ScaleTransform around RenderTransformOrigin (0.5, 0.5) first,
        // then TranslateTransform(offsetX, offsetY).
        double cx = backdropW * 0.5;
        double cy = backdropH * 0.5;
        double left = cx + (0.0 - cx) * ScaleX + offsetX;
        double right = cx + (backdropW - cx) * ScaleX + offsetX;
        double top = cy + (0.0 - cy) * ScaleY + offsetY;
        double bottom = cy + (backdropH - cy) * ScaleY + offsetY;
        return (left, right, top, bottom);
    }

    [Theory]
    [InlineData(484, 590, 96, 0, 0)]      // Compact idle
    [InlineData(484, 590, 294, 0, 0)]     // Compact media
    [InlineData(484, 590, 364, 0, 0)]     // Compact voice
    [InlineData(484, 633, 436, 0, 0)]     // Expanded deck
    [InlineData(484, 590, 364, 38, 9)]    // Dual-island split
    [InlineData(968, 633, 294, 0, 0)]     // Mixed-DPI doubled window width (regression case!)
    [InlineData(968, 633, 364, 0, 0)]     // Mixed-DPI doubled window width + voice pill
    [InlineData(968, 633, 364, 38, 9)]    // Mixed-DPI doubled window width + dual split
    public void BackdropAlwaysCoversFullMainAndSplitCapsulesWithZeroSeam(
        double winW, double winH, double capsuleW, double splitW, double splitMargin)
    {
        var layout = MainWindow.ComputeBackdropLayout(winW, winH, capsuleW, splitW, splitMargin, slideY: 0.0);

        Assert.True(layout.BackdropWidth >= winW, "Backdrop width must track window width");
        Assert.True(layout.BackdropHeight >= winH, "Backdrop height must track window height");

        var mainBounds = ComputeTransformedBounds(
            layout.BackdropWidth, layout.BackdropHeight, layout.MainOffsetX, layout.MainOffsetY);

        // Must cover 100% of [0, capsuleW] horizontally and [0, 560] vertically with generous bleed
        Assert.True(mainBounds.Left < -10.0, $"Main backdrop left edge {mainBounds.Left:F1} must bleed past 0");
        Assert.True(mainBounds.Right > capsuleW + 10.0, $"Main backdrop right edge {mainBounds.Right:F1} must bleed past capsuleW={capsuleW}");
        Assert.True(mainBounds.Top < -10.0, $"Main backdrop top edge {mainBounds.Top:F1} must bleed past 0");
        Assert.True(mainBounds.Bottom > 560.0, $"Main backdrop bottom edge {mainBounds.Bottom:F1} must cover expanded deck");

        if (splitW > 0.5)
        {
            var splitBounds = ComputeTransformedBounds(
                layout.BackdropWidth, layout.BackdropHeight, layout.SplitOffsetX, layout.SplitOffsetY);
            Assert.True(splitBounds.Left < -10.0, $"Split backdrop left edge {splitBounds.Left:F1} must bleed past 0");
            Assert.True(splitBounds.Right > splitW + 10.0, $"Split backdrop right edge {splitBounds.Right:F1} must bleed past splitW={splitW}");
        }
    }
}
