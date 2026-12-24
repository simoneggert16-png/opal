using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;
using DrawingColor = System.Drawing.Color;
using PixelFormat = System.Drawing.Imaging.PixelFormat;

namespace Opal.Services;

/// <summary>
/// Real-time optical backdrop sampler for Apple Liquid Glass on Windows 11.
/// Composites the exact top-center region of the user's real desktop wallpaper PLUS any visible
/// windows sitting underneath Opal (via PrintWindow PW_RENDERFULLCONTENT) — with zero feedback loop
/// and WITHOUT WDA_EXCLUDEFROMCAPTURE so Opal's refracted glass remains 100% capturable in OBS/FFmpeg.
/// Also computes real background luminance for smooth adaptive glass tinting.
/// </summary>
public sealed class LiquidBackdropSampler : IDisposable
{
    private static readonly HashSet<string> ShellClasses = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow", "Windows.UI.Core.CoreWindow", "TopLevelWindowForOverflowXamlIsland"
    };

    private readonly object _captureGate = new();
    private bool _disposed;
    private string _cachedWallpaperPath = string.Empty;
    private Bitmap? _wallpaperStrip;
    private int _stripScreenLeft;
    private int _stripScreenTop;
    private int _stripWidth;
    private int _stripHeight;
    private double _lastLuminance = 0.45;
    private BitmapSource? _lastBackdrop;

    public double LastLuminance => _lastLuminance;

    public (BitmapSource? Backdrop, double Luminance) CaptureBackdrop(
        IntPtr ownHwnd,
        int screenLeft,
        int screenTop,
        int width,
        int height,
        bool wallpaperOnly = false,
        int monitorWidth = 0,
        int monitorHeight = 0,
        double dpiX = 96.0,
        double dpiY = 96.0)
    {
        if (width < 32 || height < 32) return (_lastBackdrop, _lastLuminance);

        lock (_captureGate)
        {
            if (_disposed) return (_lastBackdrop, _lastLuminance);
            try
            {
                EnsureWallpaperStrip(screenLeft, screenTop, width, height, monitorWidth, monitorHeight);

                using var composite = new Bitmap(width, height, PixelFormat.Format32bppPArgb);
                using (var g = Graphics.FromImage(composite))
                {
                    g.CompositingMode = CompositingMode.SourceOver;
                    g.InterpolationMode = InterpolationMode.HighQualityBicubic;

                    if (_wallpaperStrip is not null)
                    {
                        g.DrawImageUnscaled(_wallpaperStrip, 0, 0);
                    }
                    else
                    {
                        using var fallback = new System.Drawing.Drawing2D.LinearGradientBrush(
                            new Rectangle(0, 0, width, height),
                            DrawingColor.FromArgb(255, 68, 60, 54),
                            DrawingColor.FromArgb(255, 42, 48, 68),
                            32f);
                        g.FillRectangle(fallback, 0, 0, width, height);
                    }

                    // Composite top-to-bottom visible windows overlapping Opal's screen region
                    var targetRect = new Rectangle(screenLeft, screenTop, width, height);
                    var overlapping = wallpaperOnly ? new List<(IntPtr, Rectangle)>() : FindOverlappingWindows(ownHwnd, targetRect);

                    // Draw back-to-front (reverse Z-order)
                    for (int i = overlapping.Count - 1; i >= 0; i--)
                    {
                        var (hwnd, rect) = overlapping[i];
                        int w = rect.Width;
                        int h = rect.Height;
                        if (w < 80 || h < 40 || w > 6000 || h > 3000) continue;

                        using var winBmp = new Bitmap(w, h, PixelFormat.Format32bppPArgb);
                        bool ok;
                        using (var wg = Graphics.FromImage(winBmp))
                        {
                            IntPtr hdc = wg.GetHdc();
                            try
                            {
                                ok = NativeMethods.PrintWindow(hwnd, hdc, NativeMethods.PW_RENDERFULLCONTENT);
                            }
                            finally
                            {
                                wg.ReleaseHdc(hdc);
                            }
                        }

                        if (ok && !IsMostlyBlack(winBmp))
                        {
                            var inter = Rectangle.Intersect(targetRect, rect);
                            if (!inter.IsEmpty)
                            {
                                var srcRect = new Rectangle(inter.X - rect.X, inter.Y - rect.Y, inter.Width, inter.Height);
                                var dstRect = new Rectangle(inter.X - screenLeft, inter.Y - screenTop, inter.Width, inter.Height);
                                g.DrawImage(winBmp, dstRect, srcRect, GraphicsUnit.Pixel);
                            }
                        }
                    }
                }

                // Boost optical color saturation slightly (authentic Apple UIGlassEffect vibrancy) & measure luminance
                _lastLuminance = ApplyOpticalVibrancyAndMeasure(composite);
                _lastBackdrop = ToFrozenBitmapSource(composite, dpiX, dpiY);
                return (_lastBackdrop, _lastLuminance);
            }
            catch
            {
                return (_lastBackdrop, _lastLuminance);
            }
        }
    }

    private void EnsureWallpaperStrip(int screenLeft, int screenTop, int width, int height, int monitorWidth, int monitorHeight)
    {
        string wpPath = GetCurrentWallpaperPath();
        if (_wallpaperStrip is not null &&
            wpPath == _cachedWallpaperPath &&
            screenLeft == _stripScreenLeft &&
            screenTop == _stripScreenTop &&
            width == _stripWidth &&
            height == _stripHeight)
        {
            return;
        }

        _wallpaperStrip?.Dispose();
        _wallpaperStrip = null;
        _cachedWallpaperPath = wpPath;
        _stripScreenLeft = screenLeft;
        _stripScreenTop = screenTop;
        _stripWidth = width;
        _stripHeight = height;

        if (string.IsNullOrWhiteSpace(wpPath) || !File.Exists(wpPath))
        {
            return;
        }

        try
        {
            int monW = monitorWidth > 0 ? monitorWidth : Math.Max(1, (int)Math.Round(SystemParameters.PrimaryScreenWidth));
            int monH = monitorHeight > 0 ? monitorHeight : Math.Max(1, (int)Math.Round(SystemParameters.PrimaryScreenHeight));

            using var src = new Bitmap(wpPath);
            // Windows "Fill" (UniformToFill) center-crop mapping onto primary monitor
            double scale = Math.Max((double)monW / src.Width, (double)monH / src.Height);
            double scaledW = src.Width * scale;
            double scaledH = src.Height * scale;
            double offsetX = (scaledW - monW) * 0.5;
            double offsetY = (scaledH - monH) * 0.5;

            float srcX = (float)((screenLeft + offsetX) / scale);
            float srcY = (float)((screenTop + offsetY) / scale);
            float srcW = (float)(width / scale);
            float srcH = (float)(height / scale);

            var strip = new Bitmap(width, height, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(strip))
            {
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.SmoothingMode = SmoothingMode.HighQuality;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.DrawImage(src, new RectangleF(0, 0, width, height), new RectangleF(srcX, srcY, srcW, srcH), GraphicsUnit.Pixel);
            }
            _wallpaperStrip = strip;
        }
        catch
        {
            _wallpaperStrip = null;
        }
    }

    private static string GetCurrentWallpaperPath()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Control Panel\Desktop", false);
            return key?.GetValue("WallPaper") as string ?? string.Empty;
        }
        catch
        {
            return string.Empty;
        }
    }

    private static List<(IntPtr Hwnd, Rectangle Rect)> FindOverlappingWindows(IntPtr ownHwnd, Rectangle target)
    {
        var results = new List<(IntPtr, Rectangle)>(4);
        uint ownPid = (uint)Environment.ProcessId;
        var sb = new StringBuilder(128);

        NativeMethods.EnumWindows((hwnd, _) =>
        {
            if (results.Count >= 3) return false;
            if (hwnd == ownHwnd) return true;
            if (!NativeMethods.IsWindowVisible(hwnd) || NativeMethods.IsIconic(hwnd)) return true;

            NativeMethods.GetWindowThreadProcessId(hwnd, out uint pid);
            if (pid == ownPid || pid == 0) return true;

            // Ignore topmost / layered / tool overlay windows (e.g. legacy HUDs, cursors, popups)
            int exStyle = NativeMethods.GetWindowLong(hwnd, NativeMethods.GWL_EXSTYLE);
            if ((exStyle & (NativeMethods.WS_EX_TOPMOST | NativeMethods.WS_EX_TOOLWINDOW | 0x00080000 /* WS_EX_LAYERED */)) != 0)
            {
                return true;
            }

            // Ignore cloaked UWP/virtual-desktop windows
            if (NativeMethods.DwmGetWindowAttribute(hwnd, NativeMethods.DWMWA_CLOAKED, out int cloaked, sizeof(int)) == 0 && cloaked != 0)
            {
                return true;
            }

            sb.Clear();
            NativeMethods.GetClassName(hwnd, sb, sb.Capacity);
            if (ShellClasses.Contains(sb.ToString())) return true;

            NativeMethods.RECT r;
            if (NativeMethods.DwmGetWindowAttribute(hwnd, NativeMethods.DWMWA_EXTENDED_FRAME_BOUNDS, out r, Marshal.SizeOf<NativeMethods.RECT>()) != 0)
            {
                if (!NativeMethods.GetWindowRect(hwnd, out r)) return true;
            }

            var rect = new Rectangle(r.Left, r.Top, r.Width, r.Height);
            if (rect.Width < 120 || rect.Height < 60) return true;

            var inter = Rectangle.Intersect(target, rect);
            if (inter.Width >= 24 && inter.Height >= 12)
            {
                results.Add((hwnd, rect));
            }
            return true;
        }, IntPtr.Zero);

        return results;
    }

    private static bool IsMostlyBlack(Bitmap bmp)
    {
        int sampleH = Math.Min(bmp.Height, 160);
        if (bmp.Width <= 0 || sampleH <= 0) return true;
        var rect = new Rectangle(0, 0, bmp.Width, sampleH);
        var data = bmp.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        try
        {
            int stride = Math.Abs(data.Stride);
            byte[] buf = new byte[stride * sampleH];
            Marshal.Copy(data.Scan0, buf, 0, buf.Length);
            int dark = 0, total = 0;
            int stepX = Math.Max(1, bmp.Width / 24);
            int stepY = Math.Max(1, sampleH / 12);
            for (int y = 0; y < sampleH; y += stepY)
            {
                int row = y * stride;
                for (int x = 0; x < bmp.Width; x += stepX)
                {
                    int i = row + x * 4;
                    total++;
                    if (buf[i] < 10 && buf[i + 1] < 10 && buf[i + 2] < 10) dark++;
                }
            }
            return total > 0 && (dark / (double)total) > 0.62;
        }
        finally
        {
            bmp.UnlockBits(data);
        }
    }

    private static double ApplyOpticalVibrancyAndMeasure(Bitmap bmp)
    {
        var rect = new Rectangle(0, 0, bmp.Width, bmp.Height);
        var data = bmp.LockBits(rect, ImageLockMode.ReadWrite, PixelFormat.Format32bppPArgb);
        try
        {
            int byteCount = Math.Abs(data.Stride) * data.Height;
            byte[] buf = new byte[byteCount];
            Marshal.Copy(data.Scan0, buf, 0, byteCount);

            double lumSum = 0;
            int lumCount = 0;
            const double satBoost = 1.28;

            for (int y = 0; y < data.Height; y++)
            {
                int row = y * data.Stride;
                for (int x = 0; x < data.Width; x++)
                {
                    int i = row + x * 4;
                    double b = buf[i];
                    double g = buf[i + 1];
                    double r = buf[i + 2];

                    double l = 0.299 * r + 0.587 * g + 0.114 * b;
                    if ((x & 7) == 0 && (y & 7) == 0 && y < 72)
                    {
                        lumSum += l / 255.0;
                        lumCount++;
                    }

                    // Gentle optical glass saturation & crystalline micro-lift
                    r = Math.Clamp(l + (r - l) * satBoost, 0, 255);
                    g = Math.Clamp(l + (g - l) * satBoost, 0, 255);
                    b = Math.Clamp(l + (b - l) * satBoost, 0, 255);

                    buf[i] = (byte)b;
                    buf[i + 1] = (byte)g;
                    buf[i + 2] = (byte)r;
                    buf[i + 3] = 255;
                }
            }

            Marshal.Copy(buf, 0, data.Scan0, byteCount);
            return lumCount > 0 ? lumSum / lumCount : 0.45;
        }
        finally
        {
            bmp.UnlockBits(data);
        }
    }

    private static BitmapSource ToFrozenBitmapSource(Bitmap bmp, double dpiX = 96.0, double dpiY = 96.0)
    {
        var rect = new Rectangle(0, 0, bmp.Width, bmp.Height);
        var data = bmp.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        try
        {
            var src = BitmapSource.Create(
                bmp.Width, bmp.Height,
                Math.Max(72.0, dpiX), Math.Max(72.0, dpiY),
                PixelFormats.Pbgra32, null,
                data.Scan0, Math.Abs(data.Stride) * bmp.Height, data.Stride);
            src.Freeze();
            return src;
        }
        finally
        {
            bmp.UnlockBits(data);
        }
    }

    public void Dispose()
    {
        lock (_captureGate)
        {
            _disposed = true;
            _wallpaperStrip?.Dispose();
            _wallpaperStrip = null;
        }
    }
}
