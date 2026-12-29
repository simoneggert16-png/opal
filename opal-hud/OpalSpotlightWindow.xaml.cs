using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using Opal.Services;
using Point = System.Windows.Point;

namespace Opal;

/// <summary>
/// Click-through monochrome Liquid Glass spotlight overlay triggered in real time by DeskDive's
/// `highlight_on_screen` tool — draws a pulsing frame &amp; coach callout directly over any Windows UI element.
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

    public void ShowHighlight(int pixelX, int pixelY, int pixelW, int pixelH, string label, int durationMs = 6500)
    {
        if (_isShutdown) return;

        // Span full virtual desktop so multi-monitor coordinates map 1:1 cleanly
        Left = SystemParameters.VirtualScreenLeft;
        Top = SystemParameters.VirtualScreenTop;
        Width = Math.Max(640, SystemParameters.VirtualScreenWidth);
        Height = Math.Max(480, SystemParameters.VirtualScreenHeight);

        if (!IsVisible) Show();
        if (_hwnd != IntPtr.Zero)
        {
            NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
                NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
        }

        var topLeft = PhysicalToLocalDip(pixelX, pixelY);
        var botRight = PhysicalToLocalDip(pixelX + Math.Max(32, pixelW), pixelY + Math.Max(24, pixelH));
        double w = Math.Max(36, botRight.X - topLeft.X);
        double h = Math.Max(28, botRight.Y - topLeft.Y);
        double pad = 6;

        SpotlightBox.Width = w + pad * 2;
        SpotlightBox.Height = h + pad * 2;
        Canvas.SetLeft(SpotlightBox, topLeft.X - pad);
        Canvas.SetTop(SpotlightBox, topLeft.Y - pad);

        CalloutLabel.Text = string.IsNullOrWhiteSpace(label) ? "Click here" : label.Trim();
        CalloutPill.Measure(new System.Windows.Size(420, 120));
        double pillW = Math.Max(140, CalloutPill.DesiredSize.Width);
        double pillH = Math.Max(44, CalloutPill.DesiredSize.Height);

        double pillX = topLeft.X + w + 18;
        if (pillX + pillW > Width - 16)
            pillX = Math.Max(16, topLeft.X - pillW - 18);
        double pillY = Math.Clamp(topLeft.Y + (h - pillH) * 0.5, 16, Math.Max(16, Height - pillH - 16));

        Canvas.SetLeft(CalloutPill, pillX);
        Canvas.SetTop(CalloutPill, pillY);

        double now = _clock.Elapsed.TotalSeconds;
        _showStartSec = now;
        _showEndSec = now + Math.Clamp(durationMs, 1500, 15000) / 1000.0;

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

    private Point PhysicalToLocalDip(int px, int py)
    {
        try
        {
            var src = PresentationSource.FromVisual(this);
            if (src?.CompositionTarget is not null)
            {
                var dip = src.CompositionTarget.TransformFromDevice.Transform(new Point(px, py));
                return new Point(dip.X - Left, dip.Y - Top);
            }
        }
        catch { }
        var dpi = VisualTreeHelper.GetDpi(this);
        double sx = dpi.DpiScaleX > 0.1 ? dpi.DpiScaleX : 1.0;
        double sy = dpi.DpiScaleY > 0.1 ? dpi.DpiScaleY : 1.0;
        return new Point(px / sx - Left, py / sy - Top);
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
        double fadeIn = Math.Clamp((now - _showStartSec) / 0.22, 0.0, 1.0);
        double fadeOut = now > _showEndSec ? Math.Clamp(1.0 - (now - _showEndSec) / 0.30, 0.0, 1.0) : 1.0;
        RootCanvas.Opacity = fadeIn * fadeOut;

        double pulse = 0.72 + 0.28 * Math.Sin((now - _showStartSec) * 6.0);
        SpotlightBox.Opacity = pulse;
    }
}
