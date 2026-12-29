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
/// DeskDive's `highlight_on_screen` tool. Positions strictly on the single target HMONITOR via Win32
/// MonitorFromPoint + GetDpiForMonitor + SetWindowPos with zero 1-frame flash, 4-side collision-free
/// callout placement, subtle scale-in acquisition animation, Esc/pill-click dismiss, and 1x1 hidden VRAM release.
/// </summary>
public partial class OpalSpotlightWindow : Window
{
    private const int VK_LBUTTON = 0x01;
    private const int VK_ESCAPE = 0x1B;

    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private IntPtr _hwnd;
    private HwndSource? _hwndSource;
    private bool _renderActive;
    private bool _isShutdown;
    private double _showStartSec = -10.0;
    private double _showEndSec = -10.0;

    // Active spotlight parameters for clean DpiChanged re-layout & click-on-pill dismiss
    private bool _hasActiveHighlight;
    private int _activePixelX;
    private int _activePixelY;
    private int _activeSafeW;
    private int _activeSafeH;
    private string _activeLabel = "Click here";
    private NativeMethods.RECT _activeMonitorRect;
    private double _activeScaleX = 1.0;
    private double _activeScaleY = 1.0;
    private Rect _activePillScreenRect;
    private bool _prevEscDown;
    private bool _prevLButtonDown;

    public OpalSpotlightWindow()
    {
        InitializeComponent();
        SourceInitialized += OnSourceInitialized;
        DpiChanged += OnDpiChanged;
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;
        _hwndSource = HwndSource.FromHwnd(_hwnd);
        _hwndSource?.AddHook(WndProc);

        NativeMethods.AddWindowExStyle(
            _hwnd,
            NativeMethods.WS_EX_TRANSPARENT
                | NativeMethods.WS_EX_TOOLWINDOW
                | NativeMethods.WS_EX_NOACTIVATE
                | NativeMethods.WS_EX_TOPMOST,
            flushFrame: true);
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_MOUSEACTIVATE)
        {
            handled = true;
            return new IntPtr(NativeMethods.MA_NOACTIVATE);
        }
        return IntPtr.Zero;
    }

    private void OnDpiChanged(object sender, System.Windows.DpiChangedEventArgs e)
    {
        if (!_hasActiveHighlight || _isShutdown || _hwnd == IntPtr.Zero) return;

        double sx = e.NewDpi.DpiScaleX > 0.1 ? e.NewDpi.DpiScaleX : _activeScaleX;
        double sy = e.NewDpi.DpiScaleY > 0.1 ? e.NewDpi.DpiScaleY : _activeScaleY;

        NativeMethods.SetWindowPos(
            _hwnd,
            NativeMethods.HWND_TOPMOST,
            _activeMonitorRect.Left,
            _activeMonitorRect.Top,
            _activeMonitorRect.Width,
            _activeMonitorRect.Height,
            NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);

        LayoutHighlight(_activeMonitorRect, sx, sy);
    }

    protected override void OnClosed(EventArgs e)
    {
        _isShutdown = true;
        _hasActiveHighlight = false;
        StopRenderLoop();
        _hwndSource?.RemoveHook(WndProc);
        _hwndSource = null;
        base.OnClosed(e);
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
        _activePixelX = pixelX;
        _activePixelY = pixelY;
        _activeSafeW = safeW;
        _activeSafeH = safeH;
        _activeLabel = string.IsNullOrWhiteSpace(label) ? "Click here" : label.Trim();
        _activeMonitorRect = mon;
        _activeScaleX = scaleX;
        _activeScaleY = scaleY;
        _hasActiveHighlight = true;

        // 1. Keep invisible before moving/showing so there is ZERO 1-frame flash at an old monitor or opacity.
        RootCanvas.Opacity = 0.0;
        SpotlightScale.ScaleX = 1.08;
        SpotlightScale.ScaleY = 1.08;

        // 2. Ensure Win32 HWND exists FIRST, move to the exact target monitor, then Show().
        if (_hwnd == IntPtr.Zero)
            _hwnd = new WindowInteropHelper(this).EnsureHandle();

        if (_hwnd != IntPtr.Zero)
        {
            NativeMethods.SetWindowPos(
                _hwnd,
                NativeMethods.HWND_TOPMOST,
                mon.Left,
                mon.Top,
                mon.Width,
                mon.Height,
                NativeMethods.SWP_NOACTIVATE);
        }

        if (!IsVisible) Show();

        // 3. Re-apply SetWindowPos after Show() / WM_DPICHANGED and read live monitor DPI.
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

        var dpi = VisualTreeHelper.GetDpi(this);
        double curSx = dpi.DpiScaleX > 0.1 ? dpi.DpiScaleX : scaleX;
        double curSy = dpi.DpiScaleY > 0.1 ? dpi.DpiScaleY : scaleY;

        LayoutHighlight(mon, curSx, curSy);

        double now = _clock.Elapsed.TotalSeconds;
        _showStartSec = now;
        _showEndSec = now + Math.Clamp(durationMs, 2000, 15000) / 1000.0;
        _prevEscDown = (NativeMethods.GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0;
        _prevLButtonDown = (NativeMethods.GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;

        if (!_renderActive)
        {
            _renderActive = true;
            CompositionTarget.Rendering += OnRenderFrame;
        }
    }

    private void LayoutHighlight(NativeMethods.RECT mon, double curSx, double curSy)
    {
        _activeScaleX = curSx;
        _activeScaleY = curSy;

        double canvasW = Math.Max(320, mon.Width / curSx);
        double canvasH = Math.Max(240, mon.Height / curSy);

        double localX = (_activePixelX - mon.Left) / curSx;
        double localY = (_activePixelY - mon.Top) / curSy;
        double w = Math.Max(42, _activeSafeW / curSx);
        double h = Math.Max(32, _activeSafeH / curSy);
        const double pad = 8.0;

        double boxW = w + pad * 2;
        double boxH = h + pad * 2;
        double boxX = Math.Clamp(localX - pad, 6, Math.Max(6, canvasW - boxW - 6));
        double boxY = Math.Clamp(localY - pad, 6, Math.Max(6, canvasH - boxH - 6));

        SpotlightBox.Width = boxW;
        SpotlightBox.Height = boxH;
        Canvas.SetLeft(SpotlightBox, boxX);
        Canvas.SetTop(SpotlightBox, boxY);

        CalloutLabel.Text = _activeLabel;
        CalloutPill.Measure(new System.Windows.Size(440, 140));
        double pillW = Math.Clamp(CalloutPill.DesiredSize.Width, 140, 440);
        double pillH = Math.Clamp(CalloutPill.DesiredSize.Height, 44, 140);

        const double gap = 14.0;
        const double margin = 14.0;
        double pillX, pillY;

        // 4-side collision-free placement: Right -> Left -> Below -> Above -> Fallback
        double centeredY = Math.Clamp(boxY + (boxH - pillH) * 0.5, margin, Math.Max(margin, canvasH - pillH - margin));
        double centeredX = Math.Clamp(boxX + (boxW - pillW) * 0.5, margin, Math.Max(margin, canvasW - pillW - margin));

        if (boxX + boxW + gap + pillW <= canvasW - margin)
        {
            pillX = boxX + boxW + gap;
            pillY = centeredY;
        }
        else if (boxX - gap - pillW >= margin)
        {
            pillX = boxX - gap - pillW;
            pillY = centeredY;
        }
        else if (boxY + boxH + gap + pillH <= canvasH - margin)
        {
            pillX = centeredX;
            pillY = boxY + boxH + gap;
        }
        else if (boxY - gap - pillH >= margin)
        {
            pillX = centeredX;
            pillY = boxY - gap - pillH;
        }
        else
        {
            pillX = Math.Clamp((canvasW - pillW) * 0.5, margin, Math.Max(margin, canvasW - pillW - margin));
            pillY = Math.Min(margin + 52.0, Math.Max(margin, canvasH - pillH - margin));
        }

        Canvas.SetLeft(CalloutPill, pillX);
        Canvas.SetTop(CalloutPill, pillY);

        _activePillScreenRect = new Rect(
            mon.Left + pillX * curSx,
            mon.Top + pillY * curSy,
            pillW * curSx,
            pillH * curSy);
    }

    public void ClearHighlight()
    {
        _hasActiveHighlight = false;
        _showEndSec = -10.0;
        RootCanvas.Opacity = 0;
        StopRenderLoop();
        if (IsVisible) Hide();

        // Release full-monitor layered surface VRAM (20-33 MB on 4K/ultrawide) while hidden.
        Width = 1;
        Height = 1;
        if (_hwnd != IntPtr.Zero)
        {
            NativeMethods.SetWindowPos(
                _hwnd,
                NativeMethods.HWND_TOPMOST,
                0, 0, 1, 1,
                NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_NOZORDER);
        }
    }

    public void ShutdownCleanly()
    {
        _isShutdown = true;
        _hasActiveHighlight = false;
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

        // Optional non-intrusive dismiss on Escape or clicking the guide callout pill
        // (overlay stays 100% WS_EX_TRANSPARENT so clicking the highlighted target passes straight through).
        bool escDown = (NativeMethods.GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0;
        if (escDown && !_prevEscDown)
        {
            ClearHighlight();
            return;
        }
        _prevEscDown = escDown;

        bool lbtnDown = (NativeMethods.GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;
        if (lbtnDown && !_prevLButtonDown && NativeMethods.GetCursorPos(out var pt))
        {
            if (_activePillScreenRect.Contains(new System.Windows.Point(pt.X, pt.Y)))
            {
                ClearHighlight();
                return;
            }
        }
        _prevLButtonDown = lbtnDown;

        double age = Math.Max(0.0, now - _showStartSec);
        double fadeIn = Math.Clamp(age / 0.16, 0.0, 1.0);
        double fadeOut = now > _showEndSec ? Math.Clamp(1.0 - (now - _showEndSec) / 0.30, 0.0, 1.0) : 1.0;
        RootCanvas.Opacity = fadeIn * fadeOut;

        // Subtle scale-in acquisition lock-on (1.08 -> 1.00 cubic ease-out)
        double scaleT = Math.Clamp(age / 0.22, 0.0, 1.0);
        double easeOut = 1.0 - Math.Pow(1.0 - scaleT, 3.0);
        double scale = 1.08 - 0.08 * easeOut;
        SpotlightScale.ScaleX = scale;
        SpotlightScale.ScaleY = scale;

        double pulse = 0.82 + 0.18 * Math.Sin(age * 6.5);
        SpotlightBox.Opacity = pulse;
    }
}
