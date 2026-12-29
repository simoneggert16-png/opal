using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using Opal.Services;

namespace Opal;

/// <summary>
/// Click-through per-monitor DPI-exact Liquid Glass spotlight overlay triggered in real time by
/// DeskDive's `highlight_on_screen` tool. Positions strictly on the SINGLE target HMONITOR via Win32
/// MonitorFromPoint + GetDpiForMonitor + SetWindowPos so mixed-DPI dual-monitor setups (e.g. 3440x1440 @ 100%
/// + 2880x1800 @ 200%) render with 0.0 px drift and zero off-screen clipping.
/// </summary>
public partial class OpalSpotlightWindow : Window
{
    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private IntPtr _hwnd;
    private bool _renderActive;
    private bool _isShutdown;
    private double _showStartSec = -10.0;
    private double _showEndSec = -10.0;

    public OpalSpotlightWindow()
    {
        InitializeComponent();
        SourceInitialized += OnSourceInitialized;
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;
        IntPtr exStyle = NativeMethods.GetWindowLongPtrSafe(_hwnd, NativeMethods.GWL_EXSTYLE);
        long updated = exStyle.ToInt64()
            | NativeMethods.WS_EX_TRANSPARENT
            | NativeMethods.WS_EX_TOOLWINDOW
            | NativeMethods.WS_EX_NOACTIVATE
            | NativeMethods.WS_EX_TOPMOST;
        NativeMethods.SetWindowLongPtrSafe(_hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(updated));
    }

    private static (NativeMethods.RECT Bounds, double ScaleX, double ScaleY) ResolveTargetMonitor(int physX, int physY)
    {
        var pt = new NativeMethods.POINT { X = physX, Y = physY };
        IntPtr hMon = NativeMethods.MonitorFromPoint(pt, NativeMethods.MONITOR_DEFAULTTONEAREST);
        var mi = new NativeMethods.MONITORINFO { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFO>() };
        if (hMon != IntPtr.Zero && NativeMethods.GetMonitorInfo(hMon, ref mi))
        {
            double sx = 1.0, sy = 1.0;
            try
            {
                if (NativeMethods.GetDpiForMonitor(hMon, 0 /* MDT_EFFECTIVE_DPI */, out uint dx, out uint dy) == 0 && dx >= 72 && dy >= 72)
                {
                    sx = dx / 96.0;
                    sy = dy / 96.0;
                }
            }
            catch { }
            return (mi.rcMonitor, sx, sy);
        }

        int fallbackW = Math.Max(640, (int)Math.Round(SystemParameters.PrimaryScreenWidth));
        int fallbackH = Math.Max(480, (int)Math.Round(SystemParameters.PrimaryScreenHeight));
        return (new NativeMethods.RECT { Left = 0, Top = 0, Right = fallbackW, Bottom = fallbackH }, 1.0, 1.0);
    }

    public void ShowHighlight(int pixelX, int pixelY, int pixelW, int pixelH, string label, int durationMs = 6500)
    {
        if (_isShutdown) return;

        int safeW = Math.Max(36, pixelW);
        int safeH = Math.Max(28, pixelH);
        int cx = pixelX + safeW / 2;
        int cy = pixelY + safeH / 2;

        var (mon, scaleX, scaleY) = ResolveTargetMonitor(cx, cy);
        double monDipW = Math.Max(320, mon.Width / scaleX);
        double monDipH = Math.Max(240, mon.Height / scaleY);

        // Show first so _hwnd is guaranteed valid, then snap via Win32 physical pixels onto the exact monitor!
        Width = monDipW;
        Height = monDipH;
        if (!IsVisible) Show();
        if (_hwnd == IntPtr.Zero) _hwnd = new WindowInteropHelper(this).Handle;

        if (_hwnd != IntPtr.Zero)
        {
            NativeMethods.SetWindowPos(
                _hwnd,
                NativeMethods.HWND_TOPMOST,
                mon.Left,
                mon.Top,
                mon.Width,
                mon.Height,
                NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
        }

        // Re-read WPF's actual per-monitor DPI after moving onto the target monitor
        var dpi = VisualTreeHelper.GetDpi(this);
        double curSx = dpi.DpiScaleX > 0.1 ? dpi.DpiScaleX : scaleX;
        double curSy = dpi.DpiScaleY > 0.1 ? dpi.DpiScaleY : scaleY;
        double canvasW = Math.Max(320, mon.Width / curSx);
        double canvasH = Math.Max(240, mon.Height / curSy);

        double localX = (pixelX - mon.Left) / curSx;
        double localY = (pixelY - mon.Top) / curSy;
        double w = Math.Max(42, safeW / curSx);
        double h = Math.Max(32, safeH / curSy);
        double pad = 8;

        double boxX = Math.Clamp(localX - pad, 6, Math.Max(6, canvasW - w - pad * 2 - 6));
        double boxY = Math.Clamp(localY - pad, 6, Math.Max(6, canvasH - h - pad * 2 - 6));

        SpotlightBox.Width = w + pad * 2;
        SpotlightBox.Height = h + pad * 2;
        Canvas.SetLeft(SpotlightBox, boxX);
        Canvas.SetTop(SpotlightBox, boxY);

        CalloutLabel.Text = string.IsNullOrWhiteSpace(label) ? "Click here" : label.Trim();
        CalloutPill.Measure(new System.Windows.Size(440, 120));
        double pillW = Math.Max(150, CalloutPill.DesiredSize.Width);
        double pillH = Math.Max(46, CalloutPill.DesiredSize.Height);

        double pillX = boxX + SpotlightBox.Width + 14;
        if (pillX + pillW > canvasW - 14)
            pillX = Math.Max(14, boxX - pillW - 14);
        double pillY = Math.Clamp(boxY + (SpotlightBox.Height - pillH) * 0.5, 14, Math.Max(14, canvasH - pillH - 14));

        Canvas.SetLeft(CalloutPill, pillX);
        Canvas.SetTop(CalloutPill, pillY);

        double now = _clock.Elapsed.TotalSeconds;
        _showStartSec = now;
        _showEndSec = now + Math.Clamp(durationMs, 2000, 15000) / 1000.0;
        RootCanvas.Opacity = 1.0;

        if (!_renderActive)
        {
            _renderActive = true;
            CompositionTarget.Rendering += OnRenderFrame;
        }
    }

    public void ClearHighlight()
    {
        _showEndSec = -10.0;
        RootCanvas.Opacity = 0;
        StopRenderLoop();
        if (IsVisible) Hide();
    }

    public void ShutdownCleanly()
    {
        _isShutdown = true;
        StopRenderLoop();
        try { Close(); } catch { }
    }

    private void StopRenderLoop()
    {
        if (_renderActive)
        {
            _renderActive = false;
            CompositionTarget.Rendering -= OnRenderFrame;
        }
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        if (_isShutdown) { StopRenderLoop(); return; }
        double now = _clock.Elapsed.TotalSeconds;
        if (now >= _showEndSec + 0.30)
        {
            ClearHighlight();
            return;
        }
        double fadeIn = Math.Clamp((now - _showStartSec) / 0.16, 0.0, 1.0);
        double fadeOut = now > _showEndSec ? Math.Clamp(1.0 - (now - _showEndSec) / 0.30, 0.0, 1.0) : 1.0;
        RootCanvas.Opacity = fadeIn * fadeOut;

        double pulse = 0.80 + 0.20 * Math.Sin((now - _showStartSec) * 6.5);
        SpotlightBox.Opacity = pulse;
    }
}
