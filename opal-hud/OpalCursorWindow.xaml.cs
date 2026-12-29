using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Opal.Services;
using Color = System.Windows.Media.Color;
using Size = System.Windows.Size;

namespace Opal;

/// <summary>
/// Real-time click-through Obsidian Liquid Glass Signature Cursor overlay for Opal.
/// Tracks DeskDive/Opal live actions (clicks, moves, drags, typing) purely in Win32 physical pixels
/// via MonitorFromPoint + GetDpiForMonitor + SetWindowPos so mixed-DPI multi-monitor setups have
/// 0.0 px drift and zero idle DWM churn.
/// </summary>
public partial class OpalCursorWindow : Window
{
    private const double HotspotDipX = 32.0;
    private const double HotspotDipY = 32.0;
    private const double WindowDipW = 240.0;
    private const double WindowDipH = 96.0;

    private OpalCursorSettings _settings = OpalCursorSettings.Load();
    private readonly Stopwatch _clock = Stopwatch.StartNew();

    private IntPtr _hwnd;
    private HwndSource? _hwndSource;
    private bool _renderActive;
    private double _lastFrameSec;

    // Physical Win32 screen pixel springs (immune to mixed-DPI coordinate distortion)
    private SpringValue _xSpring = new(400.0);
    private SpringValue _ySpring = new(300.0);

    private double _curOpacity;
    private double _badgeOpacity;
    private double _lastActivitySec = -10.0;
    private double _lastClickSec = -10.0;
    private double _pinnedTargetUntilSec = -10.0;
    private bool _agentExecuting;
    private bool _isShutdown;

    // Last rendered state to avoid redundant SetWindowPos & WPF property writes at idle
    private int _lastPhysX = int.MinValue;
    private int _lastPhysY = int.MinValue;
    private int _lastPhysW = -1;
    private int _lastPhysH = -1;
    private double _lastRenderedOpacity = double.NaN;
    private double _lastRenderedBadgeOpacity = double.NaN;
    private bool _rippleWasActive;

    public OpalCursorSettings Settings => _settings;

    public OpalCursorWindow()
    {
        InitializeComponent();
        ApplyAccentColor();
        SourceInitialized += OnSourceInitialized;
    }

    private static SolidColorBrush Freeze(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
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

    protected override void OnClosed(EventArgs e)
    {
        _isShutdown = true;
        StopRenderLoop();
        _hwndSource?.RemoveHook(WndProc);
        _hwndSource = null;
        base.OnClosed(e);
    }

    public void UpdateSettings(Action<OpalCursorSettings> mutate)
    {
        mutate(_settings);
        _settings.Save();
        ApplyAccentColor();
        if (!_settings.Enabled)
        {
            _curOpacity = 0;
            _lastRenderedOpacity = 0;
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

        var accentBrush = Freeze(accent);
        PointerJewel.Fill = accentBrush;
        BadgeDot.Fill = accentBrush;
        RippleOuter.Stroke = accentBrush;
        RippleOuter.Fill = Freeze(Color.FromArgb(38, accent.R, accent.G, accent.B));
    }

    public void SetAgentExecuting(bool executing, string? label = null)
    {
        if (_isShutdown) return;
        _agentExecuting = executing;
        if (!_settings.Enabled) return;

        if (executing)
        {
            _lastActivitySec = _clock.Elapsed.TotalSeconds;
            BadgeText.Text = !string.IsNullOrWhiteSpace(label)
                ? (label.StartsWith("Opal", StringComparison.OrdinalIgnoreCase) ? label : $"Opal · {label}")
                : "Opal · Working";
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
            if (_curOpacity < 0.05)
            {
                _xSpring.Snap(ev.PixelX.Value);
                _ySpring.Snap(ev.PixelY.Value);
            }
            else
            {
                _xSpring.Target = ev.PixelX.Value;
                _ySpring.Target = ev.PixelY.Value;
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
            _xSpring.Snap(pt.X);
            _ySpring.Snap(pt.Y);
        }
    }

    private static (double ScaleX, double ScaleY) ResolveMonitorDpi(int physX, int physY)
    {
        IntPtr hMon = NativeMethods.MonitorFromPoint(
            new NativeMethods.POINT { X = physX, Y = physY },
            NativeMethods.MONITOR_DEFAULTTONEAREST);
        if (hMon != IntPtr.Zero)
        {
            try
            {
                if (NativeMethods.GetDpiForMonitor(hMon, 0 /* MDT_EFFECTIVE_DPI */, out uint dx, out uint dy) == 0 && dx >= 72 && dy >= 72)
                    return (dx / 96.0, dy / 96.0);
            }
            catch { }
        }
        return (1.0, 1.0);
    }

    private void ApplyPhysicalPositionIfChanged(bool forceShow = false)
    {
        if (_hwnd == IntPtr.Zero) return;

        int curPhysX = (int)Math.Round(_xSpring.Value);
        int curPhysY = (int)Math.Round(_ySpring.Value);
        var (sx, sy) = ResolveMonitorDpi(curPhysX, curPhysY);

        int physX = (int)Math.Round(_xSpring.Value - HotspotDipX * sx);
        int physY = (int)Math.Round(_ySpring.Value - HotspotDipY * sy);
        int physW = Math.Max(1, (int)Math.Round(WindowDipW * sx));
        int physH = Math.Max(1, (int)Math.Round(WindowDipH * sy));

        if (!forceShow && physX == _lastPhysX && physY == _lastPhysY && physW == _lastPhysW && physH == _lastPhysH)
            return;

        _lastPhysX = physX;
        _lastPhysY = physY;
        _lastPhysW = physW;
        _lastPhysH = physH;

        NativeMethods.SetWindowPos(
            _hwnd,
            NativeMethods.HWND_TOPMOST,
            physX,
            physY,
            physW,
            physH,
            NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
    }

    private void EnsureShownAndLooping()
    {
        if (_isShutdown) return;
        if (_hwnd == IntPtr.Zero)
            _hwnd = new WindowInteropHelper(this).EnsureHandle();

        if (!IsVisible)
        {
            _lastPhysX = int.MinValue;
            ApplyPhysicalPositionIfChanged(forceShow: true);
            Show();
            ApplyPhysicalPositionIfChanged(forceShow: true);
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

        // Track OS cursor in physical pixels (zero lag in Always mode, smooth tracking when Agent is moving)
        if ((alwaysMode || (_agentExecuting && now > _pinnedTargetUntilSec)) && NativeMethods.GetCursorPos(out var pt))
        {
            if (alwaysMode && !_agentExecuting)
            {
                _xSpring.Snap(pt.X);
                _ySpring.Snap(pt.Y);
            }
            else
            {
                _xSpring.Target = pt.X;
                _ySpring.Target = pt.Y;
            }
        }

        _xSpring.Step(dt, stiffness: 520, damping: 42);
        _ySpring.Step(dt, stiffness: 520, damping: 42);

        ApplyPhysicalPositionIfChanged();

        double targetOp = wantVisible ? 1.0 : 0.0;
        _curOpacity += (targetOp - _curOpacity) * Math.Min(1.0, dt * (wantVisible ? 16.0 : 7.0));
        if (Math.Abs(targetOp - _curOpacity) < 0.004) _curOpacity = targetOp;
        double clampedOp = Math.Clamp(_curOpacity, 0.0, 1.0);
        if (double.IsNaN(_lastRenderedOpacity) || Math.Abs(clampedOp - _lastRenderedOpacity) > 0.002)
        {
            _lastRenderedOpacity = clampedOp;
            RootCanvas.Opacity = clampedOp;
        }

        bool showBadge = _settings.ShowActionBadge && recentlyActive;
        double targetBadge = showBadge ? 1.0 : 0.0;
        _badgeOpacity += (targetBadge - _badgeOpacity) * Math.Min(1.0, dt * 14.0);
        if (Math.Abs(targetBadge - _badgeOpacity) < 0.004) _badgeOpacity = targetBadge;
        double clampedBadge = Math.Clamp(_badgeOpacity, 0.0, 1.0);
        if (double.IsNaN(_lastRenderedBadgeOpacity) || Math.Abs(clampedBadge - _lastRenderedBadgeOpacity) > 0.002)
        {
            _lastRenderedBadgeOpacity = clampedBadge;
            BadgePill.Opacity = clampedBadge;
        }

        // Click squash + expanding liquid glass ripple (zero property writes when idle)
        double clickAge = now - _lastClickSec;
        if (clickAge >= 0 && clickAge < 0.42)
        {
            _rippleWasActive = true;
            double rp = clickAge / 0.42;
            double ease = 1.0 - Math.Pow(1.0 - rp, 3.0);
            double outerSize = 10.0 + 38.0 * ease;
            RippleOuter.Width = outerSize;
            RippleOuter.Height = outerSize;
            Canvas.SetLeft(RippleOuter, HotspotDipX - outerSize * 0.5);
            Canvas.SetTop(RippleOuter, HotspotDipY - outerSize * 0.5);
            RippleOuter.Opacity = (1.0 - rp) * 0.92;

            double innerSize = 8.0 + 24.0 * ease;
            RippleInner.Width = innerSize;
            RippleInner.Height = innerSize;
            Canvas.SetLeft(RippleInner, HotspotDipX - innerSize * 0.5);
            Canvas.SetTop(RippleInner, HotspotDipY - innerSize * 0.5);
            RippleInner.Opacity = (1.0 - rp) * 0.85;

            double sq = clickAge < 0.14 ? 1.0 - 0.16 * Math.Sin((clickAge / 0.14) * Math.PI) : 1.0;
            PointerScale.ScaleX = sq;
            PointerScale.ScaleY = sq;
        }
        else if (_rippleWasActive)
        {
            _rippleWasActive = false;
            RippleOuter.Opacity = 0;
            RippleInner.Opacity = 0;
            PointerScale.ScaleX = 1.0;
            PointerScale.ScaleY = 1.0;
        }

        if (!wantVisible && clampedOp < 0.015)
        {
            _curOpacity = 0;
            _lastRenderedOpacity = 0;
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
        root.Measure(new Size(WindowDipW, WindowDipH));
        root.Arrange(new Rect(0, 0, WindowDipW, WindowDipH));
        root.UpdateLayout();

        const double dpi = 384.0; // 4x crisp vector!
        var rtb = new RenderTargetBitmap((int)(WindowDipW * dpi / 96.0), (int)(WindowDipH * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
        rtb.Render(root);

        var enc = new PngBitmapEncoder();
        enc.Frames.Add(BitmapFrame.Create(rtb));
        using var fs = File.Create(outPath);
        enc.Save(fs);
    }
}
