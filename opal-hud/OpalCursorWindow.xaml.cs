using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Opal.Services;
using Color = System.Windows.Media.Color;
using Point = System.Windows.Point;
using Size = System.Windows.Size;

namespace Opal;

/// <summary>
/// Real-time click-through Obsidian Liquid Glass Signature Cursor overlay for Opal.
/// Tracks DeskDive/Opal live actions (clicks, moves, drags, typing) in real time with spring-smoothed
/// positioning, expanding glass click ripples, and toggleable Auto/Always visibility.
/// </summary>
public partial class OpalCursorWindow : Window
{
    private const double HotspotX = 32.0;
    private const double HotspotY = 32.0;

    private OpalCursorSettings _settings = OpalCursorSettings.Load();
    private readonly Stopwatch _clock = Stopwatch.StartNew();

    private IntPtr _hwnd;
    private bool _renderActive;
    private double _lastFrameSec;

    private SpringValue _xSpring = new(400);
    private SpringValue _ySpring = new(300);
    private double _curOpacity;
    private double _badgeOpacity;
    private double _lastActivitySec = -10.0;
    private double _lastClickSec = -10.0;
    private double _pinnedTargetUntilSec = -10.0;
    private bool _agentExecuting;
    private bool _isShutdown;

    public OpalCursorSettings Settings => _settings;

    public OpalCursorWindow()
    {
        InitializeComponent();
        ApplyAccentColor();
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

    public void UpdateSettings(Action<OpalCursorSettings> mutate)
    {
        mutate(_settings);
        _settings.Save();
        ApplyAccentColor();
        if (!_settings.Enabled)
        {
            _curOpacity = 0;
            RootCanvas.Opacity = 0;
            if (IsVisible) Hide();
            StopRenderLoop();
            return;
        }
        if (string.Equals(_settings.Mode, "Always", StringComparison.OrdinalIgnoreCase))
        {
            SnapToLiveOsCursor();
            EnsureShownAndLooping();
        }
    }

    public void ApplyAccentColor()
    {
        var accent = _settings.GetAccentColor();
        RimAccentStop.Color = Color.FromArgb(210, accent.R, accent.G, accent.B);
        BadgeRimStop.Color = Color.FromArgb(110, accent.R, accent.G, accent.B);
        PointerJewel.Fill = new SolidColorBrush(accent);
        BadgeDot.Fill = new SolidColorBrush(accent);
        RippleOuter.Stroke = new SolidColorBrush(accent);
        RippleOuter.Fill = new SolidColorBrush(Color.FromArgb(38, accent.R, accent.G, accent.B));
    }

    public void SetAgentExecuting(bool executing, string? label = null)
    {
        if (_isShutdown) return;
        _agentExecuting = executing;
        if (!_settings.Enabled) return;

        if (executing)
        {
            _lastActivitySec = _clock.Elapsed.TotalSeconds;
            if (!string.IsNullOrWhiteSpace(label))
                BadgeText.Text = label.StartsWith("Opal", StringComparison.OrdinalIgnoreCase) ? label : $"Opal · {label}";
            else
                BadgeText.Text = "Opal · Working";
            EnsureShownAndLooping();
        }
    }

    public void NotifyCursorAction(OpalCursorActionEvent ev)
    {
        if (_isShutdown || !_settings.Enabled) return;
        double now = _clock.Elapsed.TotalSeconds;

        if (string.Equals(ev.Kind, "idle", StringComparison.OrdinalIgnoreCase))
        {
            _agentExecuting = false;
            return;
        }

        _lastActivitySec = now;
        if (!string.IsNullOrWhiteSpace(ev.Label))
            BadgeText.Text = ev.Label.StartsWith("Opal", StringComparison.OrdinalIgnoreCase) ? ev.Label : $"Opal · {ev.Label}";

        if (ev.PixelX.HasValue && ev.PixelY.HasValue)
        {
            var dip = PhysicalPixelToDip(ev.PixelX.Value, ev.PixelY.Value);
            if (_curOpacity < 0.05)
            {
                _xSpring.Snap(dip.X);
                _ySpring.Snap(dip.Y);
            }
            else
            {
                _xSpring.Target = dip.X;
                _ySpring.Target = dip.Y;
            }
            _pinnedTargetUntilSec = now + 0.55;
        }
        else if (_curOpacity < 0.05)
        {
            SnapToLiveOsCursor();
        }

        if (string.Equals(ev.Kind, "click", StringComparison.OrdinalIgnoreCase))
        {
            _lastClickSec = now;
        }

        EnsureShownAndLooping();
    }

    public void TriggerTestPreview()
    {
        if (_isShutdown) return;
        if (!_settings.Enabled)
        {
            _settings.Enabled = true;
            _settings.Save();
        }
        ApplyAccentColor();
        SnapToLiveOsCursor();
        double now = _clock.Elapsed.TotalSeconds;
        _lastActivitySec = now;
        _lastClickSec = now;
        BadgeText.Text = "Opal · Clicking";
        EnsureShownAndLooping();
    }

    public void ShutdownCleanly()
    {
        _isShutdown = true;
        StopRenderLoop();
        try { Close(); } catch { }
    }

    private void SnapToLiveOsCursor()
    {
        if (NativeMethods.GetCursorPos(out var pt))
        {
            var dip = PhysicalPixelToDip(pt.X, pt.Y);
            _xSpring.Snap(dip.X);
            _ySpring.Snap(dip.Y);
        }
    }

    private Point PhysicalPixelToDip(int px, int py)
    {
        try
        {
            var src = PresentationSource.FromVisual(this);
            if (src?.CompositionTarget is not null)
            {
                var pt = src.CompositionTarget.TransformFromDevice.Transform(new Point(px, py));
                return pt;
            }
        }
        catch { }
        var dpi = VisualTreeHelper.GetDpi(this);
        double sx = dpi.DpiScaleX > 0.1 ? dpi.DpiScaleX : 1.0;
        double sy = dpi.DpiScaleY > 0.1 ? dpi.DpiScaleY : 1.0;
        return new Point(px / sx, py / sy);
    }

    private void EnsureShownAndLooping()
    {
        if (_isShutdown) return;
        if (!IsVisible)
        {
            Show();
            if (_hwnd != IntPtr.Zero)
            {
                NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
                    NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
            }
        }
        if (!_renderActive)
        {
            _renderActive = true;
            _lastFrameSec = _clock.Elapsed.TotalSeconds;
            CompositionTarget.Rendering += OnRenderFrame;
        }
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
        if (_isShutdown || !_settings.Enabled)
        {
            StopRenderLoop();
            if (IsVisible) Hide();
            return;
        }

        double now = _clock.Elapsed.TotalSeconds;
        double dt = Math.Clamp(now - _lastFrameSec, 0.001, 0.040);
        _lastFrameSec = now;

        bool alwaysMode = string.Equals(_settings.Mode, "Always", StringComparison.OrdinalIgnoreCase);
        bool recentlyActive = _agentExecuting || (now - _lastActivitySec) < 2.2;
        bool wantVisible = alwaysMode || recentlyActive;

        // Track OS cursor in real time (zero lag in Always mode, smooth tracking when Agent is moving)
        if ((alwaysMode || (_agentExecuting && now > _pinnedTargetUntilSec)) && NativeMethods.GetCursorPos(out var pt))
        {
            var dip = PhysicalPixelToDip(pt.X, pt.Y);
            if (alwaysMode && !_agentExecuting)
            {
                _xSpring.Snap(dip.X);
                _ySpring.Snap(dip.Y);
            }
            else
            {
                _xSpring.Target = dip.X;
                _ySpring.Target = dip.Y;
            }
        }

        _xSpring.Step(dt, stiffness: 520, damping: 42);
        _ySpring.Step(dt, stiffness: 520, damping: 42);

        Left = _xSpring.Value - HotspotX;
        Top = _ySpring.Value - HotspotY;

        double targetOp = wantVisible ? 1.0 : 0.0;
        _curOpacity += (targetOp - _curOpacity) * Math.Min(1.0, dt * (wantVisible ? 16.0 : 7.0));
        RootCanvas.Opacity = Math.Clamp(_curOpacity, 0.0, 1.0);

        bool showBadge = _settings.ShowActionBadge && recentlyActive;
        double targetBadge = showBadge ? 1.0 : 0.0;
        _badgeOpacity += (targetBadge - _badgeOpacity) * Math.Min(1.0, dt * 14.0);
        BadgePill.Opacity = Math.Clamp(_badgeOpacity, 0.0, 1.0);

        // Click squash + expanding liquid glass ripple
        double clickAge = now - _lastClickSec;
        if (clickAge >= 0 && clickAge < 0.42)
        {
            double rp = clickAge / 0.42;
            double ease = 1.0 - Math.Pow(1.0 - rp, 3.0);
            double outerSize = 10.0 + 38.0 * ease;
            RippleOuter.Width = outerSize;
            RippleOuter.Height = outerSize;
            Canvas.SetLeft(RippleOuter, HotspotX - outerSize * 0.5);
            Canvas.SetTop(RippleOuter, HotspotY - outerSize * 0.5);
            RippleOuter.Opacity = (1.0 - rp) * 0.92;

            double innerSize = 8.0 + 24.0 * ease;
            RippleInner.Width = innerSize;
            RippleInner.Height = innerSize;
            Canvas.SetLeft(RippleInner, HotspotX - innerSize * 0.5);
            Canvas.SetTop(RippleInner, HotspotY - innerSize * 0.5);
            RippleInner.Opacity = (1.0 - rp) * 0.85;

            double sq = clickAge < 0.14 ? 1.0 - 0.16 * Math.Sin((clickAge / 0.14) * Math.PI) : 1.0;
            PointerScale.ScaleX = sq;
            PointerScale.ScaleY = sq;
        }
        else
        {
            RippleOuter.Opacity = 0;
            RippleInner.Opacity = 0;
            PointerScale.ScaleX = 1.0;
            PointerScale.ScaleY = 1.0;
        }

        if (!wantVisible && _curOpacity < 0.015)
        {
            RootCanvas.Opacity = 0;
            Hide();
            StopRenderLoop();
        }
    }

    /// <summary>
    /// Exports 1:1 4x Retina transparent PNGs of the exact shipping Opal Signature Obsidian Cursor for films/docs.
    /// </summary>
    public static void RenderCursorAsset(string outPath, string accent = "Ice", string? badgeText = null)
    {
        var win = new OpalCursorWindow();
        win._settings.Accent = accent;
        win.ApplyAccentColor();
        win.RootCanvas.Opacity = 1.0;
        if (!string.IsNullOrWhiteSpace(badgeText))
        {
            win.BadgeText.Text = badgeText;
            win.BadgePill.Opacity = 1.0;
        }
        else
        {
            win.BadgePill.Opacity = 0.0;
        }

        var root = win.RootCanvas;
        root.Measure(new Size(240, 96));
        root.Arrange(new Rect(0, 0, 240, 96));
        root.UpdateLayout();

        const double dpi = 384.0; // 4x crisp vector!
        var rtb = new RenderTargetBitmap((int)(240 * dpi / 96.0), (int)(96 * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
        rtb.Render(root);

        var enc = new PngBitmapEncoder();
        enc.Frames.Add(BitmapFrame.Create(rtb));
        using var fs = File.Create(outPath);
        enc.Save(fs);
    }
}
