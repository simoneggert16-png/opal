using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;
using Opal.Services;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;
using KeyEventArgs = System.Windows.Input.KeyEventArgs;
using MouseEventArgs = System.Windows.Input.MouseEventArgs;
using Point = System.Windows.Point;
using Size = System.Windows.Size;

namespace Opal;

public enum IdlePillStyle
{
    Minimal,
    Blank,
    Vitals,
    Clock,
    AutoHide
}

public partial class MainWindow : Window
{
    internal const double BaseWindowWidthDip = 484.0;
    internal const double BaseWindowHeightDip = 590.0;

    private const int HotkeyToggleIsland = 0x5201;  // Default: Ctrl + Shift + Space
    private const int HotkeyToggleVoice = 0x5202;   // Default: Ctrl + Alt + Space
    private const int HotkeyToggleFlow = 0x5203;    // Default: Ctrl + Shift + D
    private const int HotkeyToggleCursor = 0x5204;  // Default: Ctrl + Alt + C
    private const int HotkeyToggleVScreen = 0x5205; // Default: Ctrl + Alt + V
    private const int HotkeyToggleMute = 0x5206;    // Default: Ctrl + Alt + M (mute without touching mouse!)

    private readonly MediaMonitor _mediaMonitor = new();
    private readonly AntigravityMonitor _agMonitor = new();
    private readonly FullscreenWatcher _fullscreenWatcher = new();
    private readonly OpalBridge _voice = new();
    private readonly FlowDictationService _flow = new();
    private readonly WebcamService _webcam = new();
    private readonly VirtualScreenService _virtualScreen = new();
    private VirtualScreenWindow? _virtualScreenWin;
    private FlowSettingsWindow? _flowStudioWin;
    private OpalCursorWindow? _cursorOverlay;
    private OpalSpotlightWindow? _spotlightOverlay;
    private OpalInputBindings _inputBindings = OpalInputBindings.Load();
    private OpalBehaviorSettings _behaviorSettings = OpalBehaviorSettings.Load();
    private readonly LiquidBackdropSampler _backdropSampler = new();
    private MouseButtonHook? _mouseHook;
    private FileSystemWatcher? _inboxWatcher;
    private long _voiceActionSeq;
    private ulong? _lastPendingReviewId;
    private double _activeConfirmTotalSec = 10.0;

    private readonly DispatcherTimer _localTimer;
    private readonly DispatcherTimer _hoverExpandTimer;
    private readonly DispatcherTimer _collapseTimer;
    private readonly DispatcherTimer _subAnimTimer;
    private readonly Stopwatch _animClock = Stopwatch.StartNew();
    private readonly float[] _barsScratch = new float[7];
    private CancellationTokenSource? _mediaLoopCts;
    private bool _renderLoopActive;
    private int _shutdownOnce;
    private int _cameraToggling;
    private int _inboxDrainQueued;
    private bool _hotkeysPaused;

    private IntPtr _hwnd;
    private HwndSource? _hwndSource;
    private IntPtr _prevForegroundHwnd;
    private NativeMethods.RECT _primaryMonRect;
    private double _lastFrameSec;
    private double _lastCursorInsideSec;
    private double _lastSubAnimSec;
    private double _lastBackdropSec = -10.0;
    private double _sheenTriggerSec = -10.0;
    private double _lastRenderedW = -1, _lastRenderedH = -1, _lastRenderedR = -1;
    private double _lastRenderedSlideY = double.NaN, _lastRenderedOpacity = double.NaN;
    private double _lastRenderedSplit = double.NaN, _lastRenderedExpBlend = double.NaN;
    private double _lastRenderedAgArcSweep = -1;
    private double _cachedExpandedHeight = 260.0;
    private bool _expandedHeightDirty = true;
    private int _lastClockMinuteKey = -1;
    private string _lastClockText = string.Empty;
    private string _lastMorphKey = string.Empty;
    private bool _uiDirty = true;

    private MediaSnapshot _media = MediaMonitor.Empty;
    private AntigravitySnapshot _ag = AntigravityMonitor.Empty;
    private VoiceSnapshot _voiceSnap = new(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
    private FlowSnapshot _flowSnap = new(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Speak into any Windows app", "", "");

    // Thread-safe volatile mirrors for background RAM trimmer (avoids torn UI-field reads)
    private volatile bool _isExpandedVolatile;
    private volatile bool _isFlowIdleVolatile = true;
    private volatile bool _isVoiceRunningVolatile;

    private bool _isExpanded;
    private bool _manualHidden;
    private volatile bool _fullscreenHidden;
    private bool _fullscreenOverridePeek;
    private bool _allowTemporaryActivation;
    private readonly bool _previewMode;
    private readonly bool _showcaseMode;
    private BitmapSource? _showcaseArt;
    private int _agPollCounter;
    private int _backdropBusy;
    private volatile bool _autoHideOnFullscreen = true;
    private volatile bool _rearSideButtonForVoice = true;
    private volatile bool _forwardSideButtonForFlow = true;
    private volatile bool _standaloneVoiceFlowRunning;
    private IdlePillStyle _idleStyle = LoadPersistedIdleStyle();
    private bool _autoHideIdleHoverPeek;
    private string _lastIdleVitalsText = string.Empty;

    private static bool CheckStandaloneVoiceFlowRunning()
    {
        try
        {
            var procs = Process.GetProcessesByName("MXVoiceFlow");
            bool running = procs.Length > 0;
            foreach (var p in procs)
            {
                try { p.Dispose(); } catch { }
            }
            return running;
        }
        catch { return false; }
    }

    private static string HudPrefsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "hud_prefs.json");

    public static IdlePillStyle LoadPersistedIdleStyle()
    {
        try
        {
            if (File.Exists(HudPrefsPath))
            {
                string raw = File.ReadAllText(HudPrefsPath);
                using var doc = System.Text.Json.JsonDocument.Parse(raw);
                if (doc.RootElement.TryGetProperty("idle_style", out var el) &&
                    Enum.TryParse<IdlePillStyle>(el.GetString(), ignoreCase: true, out var parsed))
                {
                    return parsed;
                }
            }
        }
        catch { }
        return IdlePillStyle.Minimal;
    }

    private static void SavePersistedIdleStyle(IdlePillStyle style)
    {
        string tmp = $"{HudPrefsPath}.{Guid.NewGuid():N}.tmp";
        try
        {
            string? dir = Path.GetDirectoryName(HudPrefsPath);
            if (!string.IsNullOrEmpty(dir))
            {
                if (!OpalSecurity.HardenUserDirectory(dir))
                    Directory.CreateDirectory(dir);
            }
            File.WriteAllText(tmp, $"{{\"idle_style\":\"{style}\"}}\n", new System.Text.UTF8Encoding(false));
            OpalSecurity.HardenUserFile(tmp);
            File.Move(tmp, HudPrefsPath, overwrite: true);
            OpalSecurity.HardenUserFile(HudPrefsPath);
        }
        catch
        {
            try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
        }
    }

    public IdlePillStyle IdleStyle => _idleStyle;

    public void SetIdleStyle(IdlePillStyle style)
    {
        _idleStyle = style;
        _autoHideIdleHoverPeek = false;
        SavePersistedIdleStyle(style);
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    // Strict Opal Monochrome Black & White + restrained Sky-Blue (#38BDF8) ONLY for active toggles/live indicators.
    // ZERO neon green (#30D158) and ZERO purple (#A78BFA).
    private static readonly SolidColorBrush BrushSkyBlue = Freeze(Color.FromRgb(56, 189, 248));
    private static readonly SolidColorBrush BrushSkyBlueBg = Freeze(Color.FromArgb(38, 56, 189, 248));
    private static readonly SolidColorBrush BrushSkyBlueBorder = Freeze(Color.FromArgb(108, 56, 189, 248));
    private static readonly SolidColorBrush BrushAmber = Freeze(Color.FromArgb(230, 255, 159, 10));
    private static readonly SolidColorBrush BrushRed = Freeze(Color.FromArgb(224, 255, 69, 58));
    private static readonly SolidColorBrush BrushRedBg = Freeze(Color.FromArgb(52, 255, 69, 58));
    private static readonly SolidColorBrush BrushRedBorder = Freeze(Color.FromArgb(140, 255, 69, 58));
    private static readonly SolidColorBrush BrushWhite = Freeze(Color.FromArgb(238, 255, 255, 255));
    private static readonly SolidColorBrush BrushPureWhite = Freeze(Color.FromRgb(255, 255, 255));
    private static readonly SolidColorBrush BrushObsidian = Freeze(Color.FromRgb(10, 12, 18));
    private static readonly SolidColorBrush BrushMutedLight = Freeze(Color.FromArgb(215, 255, 255, 255));
    private static readonly SolidColorBrush BrushMutedMid = Freeze(Color.FromArgb(185, 255, 255, 255));

    // Hoisted static frozen control chrome brushes (zero per-tick allocations!)
    private static readonly SolidColorBrush BrushGlassIdleBg = Freeze(Color.FromArgb(24, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassIdleBorder = Freeze(Color.FromArgb(46, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassCompactBg = Freeze(Color.FromArgb(36, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassCompactBorder = Freeze(Color.FromArgb(66, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassFlowActionBorder = Freeze(Color.FromArgb(92, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassFlowActiveBg = Freeze(Color.FromArgb(48, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassFlowActiveBorder = Freeze(Color.FromArgb(145, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassExpMuteBg = Freeze(Color.FromArgb(28, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassExpMuteBorder = Freeze(Color.FromArgb(54, 255, 255, 255));
    private static readonly SolidColorBrush BrushGlassMuteActiveBorder = Freeze(Color.FromArgb(148, 255, 255, 255));
    private static readonly SolidColorBrush BrushIdleTabActiveBg = Freeze(Color.FromArgb(46, 255, 255, 255));
    private static readonly SolidColorBrush BrushIdleTabActiveBorder = Freeze(Color.FromArgb(88, 255, 255, 255));
    private static readonly SolidColorBrush BrushIdleTabBorder = Freeze(Color.FromArgb(28, 255, 255, 255));
    private static readonly SolidColorBrush BrushLiveModeActiveBorder = Freeze(Color.FromArgb(128, 255, 255, 255));

    private Color _cachedMediaAccentColor;
    private SolidColorBrush _cachedMediaAccentBrush = BrushPureWhite;

    private static SolidColorBrush Freeze(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

    private SolidColorBrush GetCachedMediaAccentBrush(Color color)
    {
        if (color != _cachedMediaAccentColor)
        {
            _cachedMediaAccentColor = color;
            _cachedMediaAccentBrush = Freeze(color);
        }
        return _cachedMediaAccentBrush;
    }

    public bool AutoHideOnFullscreen
    {
        get => _autoHideOnFullscreen;
        set => _autoHideOnFullscreen = value;
    }

    public bool RearSideButtonForVoice
    {
        get => _rearSideButtonForVoice;
        set => _rearSideButtonForVoice = value;
    }

    public bool ForwardSideButtonForFlow
    {
        get => _forwardSideButtonForFlow;
        set => _forwardSideButtonForFlow = value;
    }

    private SpringValue _widthSpring = new(100);
    private SpringValue _heightSpring = new(30);
    private SpringValue _radiusSpring = new(15);
    private SpringValue _slideYSpring = new(0);
    private SpringValue _opacitySpring = new(1.0, 0.002, 0.02);
    private SpringValue _splitSpring = new(0.0, 0.002, 0.02);
    private SpringValue _expandBlendSpring = new(0.0, 0.002, 0.02);

    public MainWindow(bool showcaseMode = false, bool previewMode = false)
    {
        _showcaseMode = showcaseMode;
        _previewMode = previewMode;
        InitializeComponent();

        _localTimer = new DispatcherTimer(DispatcherPriority.Normal) { Interval = TimeSpan.FromMilliseconds(_showcaseMode ? 50 : 220) };
        _hoverExpandTimer = new DispatcherTimer(DispatcherPriority.Send) { Interval = TimeSpan.FromMilliseconds(70) };
        _collapseTimer = new DispatcherTimer(DispatcherPriority.Send) { Interval = TimeSpan.FromMilliseconds(180) };
        _subAnimTimer = new DispatcherTimer(DispatcherPriority.Render) { Interval = TimeSpan.FromMilliseconds(33) };

        if (_previewMode)
            return;

        _localTimer.Tick += OnLocalTick;

        _webcam.PreviewFrameReady += bmp =>
        {
            Dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
            {
                if (_webcam.IsRunning && Volatile.Read(ref _shutdownOnce) == 0)
                    LiveCameraImage.Source = bmp;
            });
        };
        _webcam.StreamJpegReady += b64 => _voice.SendCameraFrame(b64);

        _voice.BringConfirmationForwardRequested += () =>
            Dispatcher.BeginInvoke(DispatcherPriority.Send, BringConfirmationForward);

        _flow.StateChanged += snap =>
        {
            Dispatcher.BeginInvoke(DispatcherPriority.Send, () =>
            {
                if (Volatile.Read(ref _shutdownOnce) != 0) return;
                _flowSnap = snap;
                _isFlowIdleVolatile = snap.Phase == FlowPhase.Idle;
                if (snap.Phase != FlowPhase.Idle)
                {
                    _manualHidden = false;
                    EnsureTopmostNoActivate();
                }
                _uiDirty = false;
                ApplyStateToUi();
                RecomputeTargets();
            });
        };

        _hoverExpandTimer.Tick += (_, _) =>
        {
            _hoverExpandTimer.Stop();
            if (!_showcaseMode && IsRealCursorOverIsland(padPx: 6) && !IsCurrentlyHidden())
            {
                _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
                SetExpanded(true);
            }
        };

        _collapseTimer.Tick += (_, _) =>
        {
            if (_showcaseMode || !_isExpanded) { _collapseTimer.Stop(); return; }
            double nowSec = _animClock.Elapsed.TotalSeconds;
            if (IsRealCursorOverIsland(padPx: 4))
            {
                _lastCursorInsideSec = nowSec;
                _collapseTimer.Stop();
                return;
            }
            if (_allowTemporaryActivation && NativeMethods.GetForegroundWindow() != _hwnd)
            {
                _allowTemporaryActivation = false;
                Keyboard.ClearFocus();
            }
            if (!_allowTemporaryActivation && _forceExpandedUntilSec <= nowSec && (nowSec - _lastCursorInsideSec) >= 0.160)
            {
                _collapseTimer.Stop();
                SetExpanded(false);
            }
        };

        _subAnimTimer.Tick += (_, _) =>
        {
            if (_renderLoopActive || _previewMode) return;
            if (!NeedsContinuousSubAnim()) { _subAnimTimer.Stop(); return; }
            double t = _animClock.Elapsed.TotalSeconds;
            _lastSubAnimSec = t;
            if (HasPendingConfirm) UpdateConfirmCountdownUi();
            AnimateEqualizer(t);
            AnimateVoiceWave(t);
            AnimateAntigravityRings(t);
        };

        SourceInitialized += OnSourceInitialized;
        Loaded += OnLoaded;
        Deactivated += OnWindowDeactivated;
        DpiChanged += (_, _) => Dispatcher.BeginInvoke(() =>
        {
            PositionTopCenter();
            SyncCurrentBackdropOffsets();
            RefreshLiquidBackdrop(true);
        });
        SizeChanged += (_, _) =>
        {
            if (_previewMode) return;
            if (Math.Abs(Width - BaseWindowWidthDip) > 0.5)
            {
                Width = BaseWindowWidthDip;
                PositionTopCenter();
            }
            SyncCurrentBackdropOffsets();
        };
        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;

        // Pre-position on primary monitor BEFORE Show() creates the HWND so mixed-DPI systems
        // (e.g. 200% laptop internal + 100% external primary) never spawn a 2x-wide (968 px) HWND.
        PositionTopCenter();
    }

    protected override void OnClosing(CancelEventArgs e)
    {
        ShutdownCleanly();
        base.OnClosing(e);
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        if (_previewMode) return;

        _hwnd = new WindowInteropHelper(this).Handle;
        _hwndSource = HwndSource.FromHwnd(_hwnd);
        _hwndSource?.AddHook(WndProc);

        NativeMethods.AddWindowExStyle(
            _hwnd,
            NativeMethods.WS_EX_TOOLWINDOW | NativeMethods.WS_EX_NOACTIVATE | NativeMethods.WS_EX_TOPMOST,
            flushFrame: true);

        // Tag Opal's Dynamic Island HWND with DeskDive's overlay pill property so moving over
        // or clicking Opal's Mute/Camera/Peek buttons NEVER triggers mouse takeover!
        NativeMethods.SetPropW(_hwnd, "DeskDive.Pill", _hwnd);

        PositionTopCenter();

        if (!_showcaseMode)
        {
            _ = RegisterConfiguredHotkeys();

            _mouseHook = new MouseButtonHook(
                Dispatcher,
                shouldIntercept: () => RearSideButtonForVoice && !(AutoHideOnFullscreen && _fullscreenHidden),
                onRearSideButtonTap: ToggleVoiceFromHotkey,
                shouldInterceptForwardForFlow: () => ForwardSideButtonForFlow && !(AutoHideOnFullscreen && _fullscreenHidden) && !_standaloneVoiceFlowRunning,
                onForwardFlowDown: () => _flow.OnHybridButtonDown(),
                onForwardFlowUp: () => _flow.OnHybridButtonUp(),
                isFlowRecording: () => _flow.IsRecording,
                onEscapeCancelFlow: () => _flow.Cancel(),
                bindings: _inputBindings);
            _mouseHook.Install();
        }
    }

    private void UnregisterAllHotkeys()
    {
        if (_hwnd == IntPtr.Zero || _showcaseMode) return;
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleIsland);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVoice);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleFlow);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleCursor);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVScreen);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleMute);
    }

    private IReadOnlyList<string> RegisterConfiguredHotkeys()
    {
        if (_hwnd == IntPtr.Zero || _showcaseMode || _hotkeysPaused)
            return Array.Empty<string>();

        UnregisterAllHotkeys();

        var failed = new List<string>(6);
        TryRegister(HotkeyToggleIsland, "Show / Hide Opal", _inputBindings.ToggleIslandHotkey, failed);
        TryRegister(HotkeyToggleVoice, "Opal Voice", _inputBindings.ToggleVoiceHotkey, failed);
        TryRegister(HotkeyToggleFlow, "Flow Dictation", _inputBindings.ToggleFlowHotkey, failed);
        TryRegister(HotkeyToggleCursor, "Opal Cursor", _inputBindings.ToggleCursorHotkey, failed);
        TryRegister(HotkeyToggleVScreen, "Virtual Screen", _inputBindings.ToggleVirtualScreenHotkey, failed);
        TryRegister(HotkeyToggleMute, "Mute / Unmute Mic", _inputBindings.ToggleMuteHotkey, failed);
        return failed;
    }

    private void TryRegister(int id, string label, string? chord, List<string> failed)
    {
        if (string.IsNullOrWhiteSpace(chord) || chord.Trim().Equals("None", StringComparison.OrdinalIgnoreCase))
            return;

        if (!OpalInputBindings.TryParseHotkey(chord, out uint mods, out uint vk)
            || !NativeMethods.RegisterHotKey(_hwnd, id, mods, vk))
        {
            failed.Add($"{label} ({chord.Trim()})");
        }
    }

    public void PauseGlobalHotkeys()
    {
        if (_showcaseMode || _previewMode) return;
        _hotkeysPaused = true;
        UnregisterAllHotkeys();
    }

    public void ResumeGlobalHotkeys()
    {
        if (_showcaseMode || _previewMode) return;
        _hotkeysPaused = false;
        _ = RegisterConfiguredHotkeys();
    }

    public OpalInputBindings CurrentInputBindings => _inputBindings;
    public MouseButtonHook? InputMouseHook => _mouseHook;

    public IReadOnlyList<string> ApplyInputBindings(OpalInputBindings updated)
    {
        _inputBindings = updated;
        _inputBindings.Save();
        _hotkeysPaused = false;
        _flow.SetHotkeyLabel(_inputBindings.ToggleFlowHotkey);
        _mouseHook?.UpdateBindings(_inputBindings);
        return RegisterConfiguredHotkeys();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (_previewMode) return;

        PositionTopCenter();
        UpdateClockTexts();
        RefreshWorkspaceModeUi();
        RefreshLiquidBackdrop(force: true);
        EnsureRenderLoopActive();
        _localTimer.Start();

        if (_showcaseMode)
        {
            _showcaseArt = CreateRichEditorialArtwork();
            _animClock.Restart();
        }
        else
        {
            _cursorOverlay = new OpalCursorWindow();
            _spotlightOverlay = new OpalSpotlightWindow();
            _voice.CursorActionReceived += ev =>
                Dispatcher.BeginInvoke(DispatcherPriority.Send, () => _cursorOverlay?.NotifyCursorAction(ev));
            _voice.ScreenHighlightReceived += ev =>
                Dispatcher.BeginInvoke(DispatcherPriority.Send, () =>
                    _spotlightOverlay?.ShowHighlight(ev.PixelX, ev.PixelY, ev.Width, ev.Height, ev.Label, ev.DurationMs));
            _voice.ScreenHighlightCleared += () =>
                Dispatcher.BeginInvoke(DispatcherPriority.Send, () => _spotlightOverlay?.ClearHighlight());
            if (_cursorOverlay.Settings.Enabled &&
                string.Equals(_cursorOverlay.Settings.Mode, "Always", StringComparison.OrdinalIgnoreCase))
            {
                _cursorOverlay.UpdateSettings(_ => { });
            }
            _flow.SetHotkeyLabel(_inputBindings.ToggleFlowHotkey);
            StartInboxWatcher();
            StartBackgroundMediaLoop();
        }

        OnLocalTick(null, EventArgs.Empty);
    }

    private static (NativeMethods.RECT Monitor, NativeMethods.RECT Work, double ScaleX, double ScaleY, double DpiX, double DpiY)
        GetPrimaryMonitorGeometry()
    {
        IntPtr hMon = NativeMethods.MonitorFromPoint(
            new NativeMethods.POINT { X = 0, Y = 0 },
            NativeMethods.MONITOR_DEFAULTTONEAREST);

        var mi = new NativeMethods.MONITORINFO { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFO>() };
        if (hMon != IntPtr.Zero && NativeMethods.GetMonitorInfo(hMon, ref mi))
        {
            double dpiX = 96.0, dpiY = 96.0;
            try
            {
                if (NativeMethods.GetDpiForMonitor(hMon, 0 /* MDT_EFFECTIVE_DPI */, out uint dx, out uint dy) == 0 && dx >= 72 && dy >= 72)
                {
                    dpiX = dx;
                    dpiY = dy;
                }
            }
            catch { }
            return (mi.rcMonitor, mi.rcWork, dpiX / 96.0, dpiY / 96.0, dpiX, dpiY);
        }

        int fallbackW = Math.Max(640, (int)Math.Round(SystemParameters.PrimaryScreenWidth));
        int fallbackH = Math.Max(480, (int)Math.Round(SystemParameters.PrimaryScreenHeight));
        var rect = new NativeMethods.RECT { Left = 0, Top = 0, Right = fallbackW, Bottom = fallbackH };
        return (rect, rect, 1.0, 1.0, 96.0, 96.0);
    }

    private void RefreshLiquidBackdrop(bool force = false)
    {
        double now = _animClock.Elapsed.TotalSeconds;
        // Never trigger backdrop sampling during an active morph animation (prevents mid-animation DWM stalls!)
        if (!force && (IsMorphing() || (now - _lastBackdropSec) < 1.80)) return;
        if (Interlocked.Exchange(ref _backdropBusy, 1) != 0) return;
        _lastBackdropSec = now;

        IntPtr hwnd = _hwnd;
        var (rcMon, _, scaleX, scaleY, dpiX, dpiY) = GetPrimaryMonitorGeometry();
        double logicalW = ActualWidth > 1.0 ? ActualWidth : Width;
        double logicalH = ActualHeight > 1.0 ? ActualHeight : Height;
        int winLeft = (int)Math.Round(Left * scaleX);
        int winTop = (int)Math.Round(Top * scaleY);
        int winW = Math.Max(32, (int)Math.Round(logicalW * scaleX));
        int winH = Math.Max(32, (int)Math.Round(logicalH * scaleY));

        _ = Task.Run(() =>
        {
            try
            {
                var (backdrop, lum) = _backdropSampler.CaptureBackdrop(
                    hwnd, winLeft, winTop, winW, winH,
                    wallpaperOnly: false,
                    monitorWidth: rcMon.Width,
                    monitorHeight: rcMon.Height,
                    dpiX: dpiX,
                    dpiY: dpiY,
                    preBlur: true,
                    monitorLeft: rcMon.Left,
                    monitorTop: rcMon.Top);

                if (Volatile.Read(ref _shutdownOnce) != 0) return;

                _ = Dispatcher.BeginInvoke(() =>
                {
                    if (Volatile.Read(ref _shutdownOnce) != 0) return;
                    if (backdrop is not null)
                    {
                        MainBackdropImage.Source = backdrop;
                        SplitBackdropImage.Source = backdrop;
                    }

                    // Deep Apple Obsidian Dark Liquid Glass adaptive tint:
                    // Rich smoked black capsule (~80-88% obsidian) with subtle refracted depth & crisp Apple glass rim!
                    byte topA = (byte)Math.Clamp(Math.Round(196 + lum * 28), 192, 224);
                    byte midA = (byte)Math.Clamp(Math.Round(216 + lum * 24), 210, 240);
                    byte botA = (byte)Math.Clamp(Math.Round(228 + lum * 18), 222, 246);

                    TintStopTop.Color = Color.FromArgb(topA, 10, 11, 16);
                    TintStopMid.Color = Color.FromArgb(midA, 6, 7, 11);
                    TintStopBot.Color = Color.FromArgb(botA, 4, 5, 8);
                }, DispatcherPriority.Background);
            }
            catch { }
            finally
            {
                Interlocked.Exchange(ref _backdropBusy, 0);
            }
        });
    }

    public readonly record struct BackdropLayout(
        double BackdropWidth,
        double BackdropHeight,
        double MainOffsetX,
        double MainOffsetY,
        double SplitOffsetX,
        double SplitOffsetY);

    public static BackdropLayout ComputeBackdropLayout(
        double winWidth,
        double winHeight,
        double capsuleW,
        double splitW,
        double splitMargin,
        double slideY)
    {
        double totalAssemblyW = capsuleW + (splitW > 0.5 ? splitW + splitMargin : 0.0);
        double safeWinW = Math.Max(BaseWindowWidthDip, Math.Max(winWidth, totalAssemblyW));
        double safeWinH = Math.Max(BaseWindowHeightDip, winHeight);
        double mainLeftInWin = (safeWinW - totalAssemblyW) * 0.5;
        double topInWin = 10.0 + slideY;
        double splitLeftInWin = mainLeftInWin + capsuleW + splitMargin;
        return new BackdropLayout(
            safeWinW,
            safeWinH,
            -mainLeftInWin,
            -topInWin,
            -splitLeftInWin,
            -topInWin);
    }

    private void SyncCurrentBackdropOffsets()
    {
        double capsuleW = _lastRenderedW > 0 ? _lastRenderedW : MainCapsule.Width;
        bool hasSplit = SplitCapsule.Visibility == Visibility.Visible && SplitCapsule.Width > 0.5;
        SyncBackdropOffsets(capsuleW, hasSplit ? SplitCapsule.Width : 0.0, hasSplit ? SplitCapsule.Margin.Left : 0.0);
    }

    private void SyncBackdropOffsets(double capsuleW, double splitW, double splitMargin)
    {
        double winW = ActualWidth > 1.0 ? ActualWidth : Width;
        double winH = ActualHeight > 1.0 ? ActualHeight : Height;
        var layout = ComputeBackdropLayout(winW, winH, capsuleW, splitW, splitMargin, IslandSlideTransform.Y);

        if (Math.Abs(MainBackdropImage.Width - layout.BackdropWidth) > 0.5)
            MainBackdropImage.Width = layout.BackdropWidth;
        if (Math.Abs(MainBackdropImage.Height - layout.BackdropHeight) > 0.5)
            MainBackdropImage.Height = layout.BackdropHeight;

        MainBackdropOffset.X = layout.MainOffsetX;
        MainBackdropOffset.Y = layout.MainOffsetY;

        if (splitW > 0.5)
        {
            if (Math.Abs(SplitBackdropImage.Width - layout.BackdropWidth) > 0.5)
                SplitBackdropImage.Width = layout.BackdropWidth;
            if (Math.Abs(SplitBackdropImage.Height - layout.BackdropHeight) > 0.5)
                SplitBackdropImage.Height = layout.BackdropHeight;
            SplitBackdropOffset.X = layout.SplitOffsetX;
            SplitBackdropOffset.Y = layout.SplitOffsetY;
        }
    }

    private static bool IsMediaPositionOnlyChange(MediaSnapshot prev, MediaSnapshot next) =>
        prev.HasSession == next.HasSession
        && prev.IsPlaying == next.IsPlaying
        && prev.Duration == next.Duration
        && prev.AccentColor == next.AccentColor
        && ReferenceEquals(prev.AlbumArt, next.AlbumArt)
        && string.Equals(prev.Title, next.Title, StringComparison.Ordinal)
        && string.Equals(prev.Artist, next.Artist, StringComparison.Ordinal)
        && string.Equals(prev.SourceApp, next.SourceApp, StringComparison.Ordinal);

    private void UpdateMediaProgressFast(MediaSnapshot snap)
    {
        MediaPosText.Text = FormatTime(snap.Position);
        double mediaRatio = snap.Duration.TotalSeconds > 0.5
            ? Math.Clamp(snap.Position.TotalSeconds / snap.Duration.TotalSeconds, 0.0, 1.0)
            : 0.0;
        MediaProgressScale.ScaleX = mediaRatio;
    }

    private void StartBackgroundMediaLoop()
    {
        try { _mediaLoopCts?.Cancel(); } catch { }
        try { _mediaLoopCts?.Dispose(); } catch { }
        _mediaLoopCts = new CancellationTokenSource();
        var ct = _mediaLoopCts.Token;

        // 1. Media Session monitor loop (background thread, fast-path on position-only ticks)
        _ = Task.Run(async () =>
        {
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    var snap = await _mediaMonitor.PollAsync().ConfigureAwait(false);
                    if (!ct.IsCancellationRequested)
                    {
                        _ = Dispatcher.BeginInvoke(() =>
                        {
                            if (Volatile.Read(ref _shutdownOnce) != 0) return;
                            if (!Equals(_media, snap))
                            {
                                bool posOnly = IsMediaPositionOnlyChange(_media, snap);
                                _media = snap;
                                if (posOnly)
                                {
                                    UpdateMediaProgressFast(snap);
                                }
                                else
                                {
                                    _uiDirty = false;
                                    ApplyStateToUi();
                                    RecomputeTargets();
                                }
                            }
                        }, DispatcherPriority.Background);
                    }
                }
                catch { }
                try { await Task.Delay(750, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }, ct);

        // 2. Antigravity monitor loop (background thread — ZERO disk I/O on WPF UI thread!)
        _ = Task.Run(async () =>
        {
            AntigravitySnapshot lastAg = AntigravityMonitor.Empty;
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    var snap = _agMonitor.Poll();
                    if (!ct.IsCancellationRequested && !Equals(lastAg, snap))
                    {
                        lastAg = snap;
                        _ = Dispatcher.BeginInvoke(() =>
                        {
                            if (Volatile.Read(ref _shutdownOnce) != 0) return;
                            if (!Equals(_ag, snap))
                            {
                                _ag = snap;
                                _uiDirty = false;
                                ApplyStateToUi();
                                RecomputeTargets();
                            }
                        }, DispatcherPriority.Background);
                    }
                }
                catch { }
                try { await Task.Delay(650, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }, ct);

        // 3. Opal voice bridge polling loop (single Poll() per tick — snapshot passed directly to UI thread)
        _ = Task.Run(async () =>
        {
            VoiceSnapshot? lastVoice = null;
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    long seqBefore = Interlocked.Read(ref _voiceActionSeq);
                    var newVoice = _voice.Poll();
                    bool voiceChanged = lastVoice is null || !Equals(lastVoice, newVoice);
                    if (voiceChanged)
                    {
                        lastVoice = newVoice;
                        _ = Dispatcher.BeginInvoke(() =>
                        {
                            if (Volatile.Read(ref _shutdownOnce) != 0) return;
                            if (seqBefore != Interlocked.Read(ref _voiceActionSeq)) return;

                            bool dirty = false;
                            if (!Equals(_voiceSnap, newVoice))
                            {
                                _voiceSnap = newVoice;
                                _isVoiceRunningVolatile = newVoice.IsRunning;
                                if (_voiceSnap.Phase == VoicePhase.Stopped)
                                    _liveCameraError = null;
                                if (newVoice.PendingReviewId.HasValue && newVoice.PendingReviewId != _lastPendingReviewId)
                                {
                                    _lastPendingReviewId = newVoice.PendingReviewId;
                                    _activeConfirmTotalSec = newVoice.PendingReviewDeadlineUtc.HasValue
                                        ? Math.Clamp((newVoice.PendingReviewDeadlineUtc.Value - DateTime.UtcNow).TotalSeconds, 1.0, 120.0)
                                        : 10.0;
                                    BringConfirmationForwardCore();
                                }
                                else if (!newVoice.PendingReviewId.HasValue)
                                {
                                    _lastPendingReviewId = null;
                                }
                                dirty = true;
                            }
                            if (!_voiceSnap.IsRunning && _webcam.IsRunning && Volatile.Read(ref _cameraToggling) == 0)
                            {
                                _ = StopCameraCleanlyAsync();
                            }
                            if (dirty)
                            {
                                _uiDirty = false;
                                ApplyStateToUi();
                                RecomputeTargets();
                            }
                        }, DispatcherPriority.Background);
                    }
                }
                catch { }
                try { await Task.Delay(220, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }, ct);

        // 4. Fullscreen watcher loop (off UI thread — ZERO Process.GetProcessById / Win32 stalls on UI thread!)
        _ = Task.Run(async () =>
        {
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    IntPtr own = _hwnd;
                    bool fsNow = AutoHideOnFullscreen && own != IntPtr.Zero && _fullscreenWatcher.IsFullscreenActive(own);
                    if (fsNow != _fullscreenHidden)
                    {
                        _fullscreenHidden = fsNow;
                        _ = Dispatcher.BeginInvoke(() =>
                        {
                            if (Volatile.Read(ref _shutdownOnce) != 0) return;
                            if (!fsNow) _fullscreenOverridePeek = false;
                            else if (!_fullscreenOverridePeek) SetExpanded(false);
                            _uiDirty = false;
                            ApplyStateToUi();
                            RecomputeTargets();
                        }, DispatcherPriority.Background);
                    }
                }
                catch { }
                try { await Task.Delay(400, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }, ct);

        // 5. Off-thread MXVoiceFlow standalone detector (updates volatile flag every 5s; ZERO syscalls in mouse hook!)
        _ = Task.Run(async () =>
        {
            while (!ct.IsCancellationRequested)
            {
                _standaloneVoiceFlowRunning = CheckStandaloneVoiceFlowRunning();
                try { await Task.Delay(5000, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }
            }
        }, ct);

        // 6. Settled one-shot RAM trim: trims ONCE after 30s of continuous idle (re-arms only after real activity).
        // Avoids 25s repeating EmptyWorkingSet() hard page-fault thrashing!
        _ = Task.Run(async () =>
        {
            int continuousIdleSec = 0;
            bool trimmedForCurrentIdle = false;
            while (!ct.IsCancellationRequested)
            {
                try { await Task.Delay(5000, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }

                bool idleNow = !_isExpandedVolatile
                    && _isFlowIdleVolatile
                    && !_isVoiceRunningVolatile;

                if (idleNow)
                {
                    if (!trimmedForCurrentIdle)
                    {
                        continuousIdleSec += 5;
                        if (continuousIdleSec >= 30)
                        {
                            NativeMethods.TrimProcessMemory();
                            trimmedForCurrentIdle = true;
                        }
                    }
                }
                else
                {
                    continuousIdleSec = 0;
                    trimmedForCurrentIdle = false;
                }
            }
        }, ct);
    }

    private void OnWindowDeactivated(object? sender, EventArgs e)
    {
        if (_allowTemporaryActivation)
        {
            _allowTemporaryActivation = false;
            _prevForegroundHwnd = IntPtr.Zero;
            Keyboard.ClearFocus();
            if (!IsRealCursorOverIsland(padPx: 12)) SetExpanded(false);
        }
    }

    private void OnDisplaySettingsChanged(object? sender, EventArgs e) =>
        Dispatcher.BeginInvoke(() => { PositionTopCenter(); RefreshLiquidBackdrop(true); });

    private void PositionTopCenter()
    {
        var (rcMon, rcWork, sx, sy, _, _) = GetPrimaryMonitorGeometry();
        _primaryMonRect = rcMon;
        if (Math.Abs(Width - BaseWindowWidthDip) > 0.5)
        {
            Width = BaseWindowWidthDip;
        }
        double effectiveW = BaseWindowWidthDip;
        double monDipLeft = rcMon.Left / sx;
        double monDipW = rcMon.Width / sx;
        double workDipTop = rcWork.Top / sy;
        double targetLeft = Math.Round(monDipLeft + (monDipW - effectiveW) * 0.5);
        double targetTop = Math.Max(rcMon.Top / sy, Math.Round(workDipTop));
        Left = targetLeft;
        Top = targetTop;

        // Also enforce exact physical Win32 HWND width when already created so mixed-DPI WM_DPICHANGED
        // transitions (e.g. 200% system DPI -> 100% primary display) never leave a doubled 968px HWND.
        if (_hwnd != IntPtr.Zero)
        {
            int physX = (int)Math.Round(targetLeft * sx);
            int physY = (int)Math.Round(targetTop * sy);
            int physW = Math.Max(64, (int)Math.Round(effectiveW * sx));
            double logicalH = Height > 100.0 ? Height : BaseWindowHeightDip;
            int physH = Math.Max(100, (int)Math.Round(logicalH * sy));
            NativeMethods.SetWindowPos(
                _hwnd,
                NativeMethods.HWND_TOPMOST,
                physX,
                physY,
                physW,
                physH,
                NativeMethods.SWP_NOACTIVATE);
        }

        if (MainBackdropImage is not null && Math.Abs(MainBackdropImage.Width - effectiveW) > 0.5)
            MainBackdropImage.Width = effectiveW;
        if (SplitBackdropImage is not null && Math.Abs(SplitBackdropImage.Width - effectiveW) > 0.5)
            SplitBackdropImage.Width = effectiveW;
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_MOUSEACTIVATE && !_allowTemporaryActivation)
        {
            handled = true;
            return new IntPtr(NativeMethods.MA_NOACTIVATE);
        }
        if (msg == NativeMethods.WM_HOTKEY && !_showcaseMode)
        {
            int id = unchecked((int)wParam.ToInt64());
            if (id == HotkeyToggleIsland) { ToggleManualVisibility(); handled = true; }
            else if (id == HotkeyToggleVoice) { ToggleVoiceFromHotkey(); handled = true; }
            else if (id == HotkeyToggleFlow) { ToggleFlowDictation(); handled = true; }
            else if (id == HotkeyToggleCursor)
            {
                _cursorOverlay?.UpdateSettings(s => s.Enabled = !s.Enabled);
                handled = true;
            }
            else if (id == HotkeyToggleVScreen)
            {
                SetVirtualScreenMode(!VirtualScreenService.LoadPersistedMode());
                handled = true;
            }
            else if (id == HotkeyToggleMute)
            {
                if (_voiceSnap.IsRunning)
                {
                    _voice.ToggleMute();
                    SyncVoiceSnapshotFromUi();
                    _uiDirty = false;
                    ApplyStateToUi();
                    RecomputeTargets();
                }
                handled = true;
            }
        }
        return IntPtr.Zero;
    }

    public void ToggleManualVisibility()
    {
        if (IsCurrentlyHidden())
        {
            _manualHidden = false;
            if (_fullscreenHidden) _fullscreenOverridePeek = true;
            if (_idleStyle == IdlePillStyle.AutoHide)
            {
                _autoHideIdleHoverPeek = true;
                _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
            }
            EnsureTopmostNoActivate();
        }
        else
        {
            _manualHidden = true;
            _autoHideIdleHoverPeek = false;
            _fullscreenOverridePeek = false;
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            _isExpanded = false;
            _isExpandedVolatile = false;
        }
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    private void SyncVoiceSnapshotFromUi()
    {
        Interlocked.Increment(ref _voiceActionSeq);
        _voiceSnap = _voice.Poll();
        _isVoiceRunningVolatile = _voiceSnap.IsRunning;
        if (_voiceSnap.Phase == VoicePhase.Stopped)
            _liveCameraError = null;
        if (_voiceSnap.PendingReviewId.HasValue && _voiceSnap.PendingReviewId != _lastPendingReviewId)
        {
            _lastPendingReviewId = _voiceSnap.PendingReviewId;
            _activeConfirmTotalSec = _voiceSnap.PendingReviewDeadlineUtc.HasValue
                ? Math.Clamp((_voiceSnap.PendingReviewDeadlineUtc.Value - DateTime.UtcNow).TotalSeconds, 1.0, 120.0)
                : 10.0;
        }
        else if (!_voiceSnap.PendingReviewId.HasValue)
        {
            _lastPendingReviewId = null;
        }
    }

    private void BringConfirmationForwardCore()
    {
        _manualHidden = false;
        _fullscreenOverridePeek = true;
        _autoHideIdleHoverPeek = true;
        EnsureTopmostNoActivate();
    }

    private void BringConfirmationForward()
    {
        if (Volatile.Read(ref _shutdownOnce) != 0) return;
        BringConfirmationForwardCore();
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    public OpalBehaviorSettings BehaviorSettings => _behaviorSettings;

    public void SetKeepMouseFree(bool enabled)
    {
        _behaviorSettings.KeepMouseFree = enabled;
        _behaviorSettings.Save();
        _voice.SetKeepMouseFree(enabled);
        SyncVoiceSnapshotFromUi();
        RefreshBehaviorUi();
    }

    public void SetSilentReplies(bool enabled)
    {
        _behaviorSettings.SilentReplies = enabled;
        _behaviorSettings.Save();
        _voice.SetSilentReplies(enabled);
        SyncVoiceSnapshotFromUi();
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    public void SetAutoEscalate(bool enabled)
    {
        _behaviorSettings.AutoEscalateHardTasks = enabled;
        _behaviorSettings.Save();
        _voice.SetAutoEscalate(enabled);
        SyncVoiceSnapshotFromUi();
        RefreshBehaviorUi();
    }

    public void SetShowLatencyChip(bool enabled)
    {
        _behaviorSettings.ShowLatencyChip = enabled;
        _behaviorSettings.Save();
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    public void ToggleVoiceFromHotkey()
    {
        _voice.InterruptOrToggle();
        SyncVoiceSnapshotFromUi();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    public void ForceToggleVoiceFromButton()
    {
        _voice.Toggle();
        SyncVoiceSnapshotFromUi();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        else { _ = StopCameraCleanlyAsync(); }
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    public FlowDictationService Flow => _flow;
    public OpalCursorWindow? CursorOverlay => _cursorOverlay;

    public bool IsFlowVoiceEditEnabled => _flow.Settings.VoiceEditEnabled;

    public void SetFlowVoiceEditEnabled(bool enabled)
    {
        _flow.SetVoiceEditEnabled(enabled);
    }

    public void OpenFlowStudio(string initialTab = "General")
    {
        if (_flowStudioWin is not null && _flowStudioWin.IsLoaded)
        {
            _flowStudioWin.SelectTab(initialTab);
            _flowStudioWin.Show();
            _flowStudioWin.Activate();
            return;
        }
        _flowStudioWin = new FlowSettingsWindow(_flow, this, initialTab);
        _flowStudioWin.Closed += (_, _) => _flowStudioWin = null;
        _flowStudioWin.Show();
        _flowStudioWin.Activate();
    }

    public void ToggleFlowDictation()
    {
        if (_showcaseMode) return;
        _manualHidden = false;
        EnsureTopmostNoActivate();
        _flow.ToggleDictation();
    }

    public void ShutdownCleanly()
    {
        if (Interlocked.Exchange(ref _shutdownOnce, 1) != 0) return;

        if (_renderLoopActive)
        {
            CompositionTarget.Rendering -= OnRenderFrame;
            _renderLoopActive = false;
        }
        _localTimer.Stop();
        _hoverExpandTimer.Stop();
        _collapseTimer.Stop();
        _subAnimTimer.Stop();

        try { _mediaLoopCts?.Cancel(); } catch { }
        try { _mediaLoopCts?.Dispose(); } catch { }
        _mediaLoopCts = null;

        try
        {
            if (_inboxWatcher is not null)
            {
                _inboxWatcher.EnableRaisingEvents = false;
                _inboxWatcher.Dispose();
                _inboxWatcher = null;
            }
        }
        catch { }

        if (!_previewMode)
        {
            SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;
        }

        UnregisterAllHotkeys();
        if (_hwnd != IntPtr.Zero)
        {
            try { NativeMethods.RemovePropW(_hwnd, "DeskDive.Pill"); } catch { }
        }
        _hwndSource?.RemoveHook(WndProc);
        _hwndSource = null;
        _mouseHook?.Dispose(); _mouseHook = null;
        _agMonitor.Dispose();
        _webcam.Dispose();
        _flow.Dispose();
        _voice.Dispose();
        try { _flowStudioWin?.Close(); } catch { }
        _spotlightOverlay?.ShutdownCleanly();
        _spotlightOverlay = null;
        _cursorOverlay?.ShutdownCleanly();
        _cursorOverlay = null;
        try { _virtualScreenWin?.Close(); } catch { }
        _virtualScreen.Dispose();
        _backdropSampler.Dispose();
    }

    private bool IsCurrentlyHidden()
    {
        if (_manualHidden) return true;
        if (AutoHideOnFullscreen && _fullscreenHidden && !_fullscreenOverridePeek) return true;
        if (_idleStyle == IdlePillStyle.AutoHide
            && !_isExpanded
            && !_autoHideIdleHoverPeek
            && !_voiceSnap.IsRunning
            && _flowSnap.Phase == FlowPhase.Idle
            && !HasActiveAntigravity
            && !HasAnyMedia)
        {
            return true;
        }
        return false;
    }

    // ==================== HARDENED LOCAL COMMAND INBOX ====================
    // Lets local tools prompt Opal without opening any window via %LOCALAPPDATA%\Opal\inbox.txt.
    // Protected against symlink/reparse tricks, >8 KB payloads, partial reads (atomic move),
    // and internal slash-command injection. Uses FileSystemWatcher (zero 220ms polling).
    private double _forceExpandedUntilSec = -1;
    private static readonly string InboxPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "inbox.txt");

    private void StartInboxWatcher()
    {
        try
        {
            string? dir = Path.GetDirectoryName(InboxPath);
            string file = Path.GetFileName(InboxPath);
            if (string.IsNullOrEmpty(dir) || string.IsNullOrEmpty(file)) return;
            Directory.CreateDirectory(dir);

            var watcher = new FileSystemWatcher(dir, file)
            {
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size | NotifyFilters.CreationTime,
                IncludeSubdirectories = false,
                EnableRaisingEvents = true
            };
            FileSystemEventHandler onInbox = (_, _) => ScheduleInboxDrain();
            watcher.Created += onInbox;
            watcher.Changed += onInbox;
            watcher.Renamed += (_, _) => ScheduleInboxDrain();
            _inboxWatcher = watcher;

            // Drain any pre-existing inbox file left before startup
            ScheduleInboxDrain();
        }
        catch { }
    }

    private void ScheduleInboxDrain()
    {
        if (Volatile.Read(ref _shutdownOnce) != 0) return;
        if (Interlocked.Exchange(ref _inboxDrainQueued, 1) != 0) return;

        _ = Task.Run(async () =>
        {
            try
            {
                // Tiny settle delay so writers finishing File.WriteAllText flush completely before atomic move
                await Task.Delay(35).ConfigureAwait(false);
                var lines = TryConsumeInboxLines();
                if (lines is { Length: > 0 } && Volatile.Read(ref _shutdownOnce) == 0)
                {
                    _ = Dispatcher.BeginInvoke(() =>
                    {
                        if (Volatile.Read(ref _shutdownOnce) != 0) return;
                        ApplyCommandInboxLines(lines, _animClock.Elapsed.TotalSeconds);
                        _uiDirty = false;
                        ApplyStateToUi();
                        RecomputeTargets();
                    }, DispatcherPriority.Background);
                }
            }
            catch { }
            finally
            {
                Interlocked.Exchange(ref _inboxDrainQueued, 0);
            }
        });
    }

    private static string[]? TryConsumeInboxLines()
    {
        try
        {
            if (!File.Exists(InboxPath)) return null;
            var attrs = File.GetAttributes(InboxPath);
            if ((attrs & FileAttributes.ReparsePoint) != 0) return null;

            var fi = new FileInfo(InboxPath);
            if (fi.Length <= 0 || fi.Length > 8192)
            {
                if (fi.Length > 8192)
                    try { File.Delete(InboxPath); } catch { }
                return null;
            }

            string claimed = $"{InboxPath}.{Guid.NewGuid():N}";
            File.Move(InboxPath, claimed);
            try
            {
                if ((File.GetAttributes(claimed) & FileAttributes.ReparsePoint) != 0)
                    return null;
                var cfi = new FileInfo(claimed);
                if (cfi.Length <= 0 || cfi.Length > 8192)
                    return null;

                var list = new List<string>(8);
                using var sr = new StreamReader(claimed);
                while (list.Count < 8 && sr.ReadLine() is { } line)
                {
                    list.Add(line);
                }
                return list.Count > 0 ? list.ToArray() : null;
            }
            finally
            {
                try { File.Delete(claimed); } catch { }
            }
        }
        catch
        {
            return null;
        }
    }

    private void ApplyCommandInboxLines(string[] lines, double nowSec)
    {
        try
        {
            foreach (var raw in lines)
            {
                string cmd = OpalSecurity.SanitizeInboxLine(raw);
                if (cmd.Length == 0) continue;

                // Block raw DeskDive internal slash commands and bare "quit" from external inbox files.
                if (cmd.StartsWith('/') || cmd.Equals("quit", StringComparison.OrdinalIgnoreCase))
                    continue;

                if (cmd.Equals("!start", StringComparison.OrdinalIgnoreCase)) { _voice.Start(); _manualHidden = false; }
                else if (cmd.Equals("!stop", StringComparison.OrdinalIgnoreCase)) { _voice.Stop(); }
                else if (cmd.Equals("!flow", StringComparison.OrdinalIgnoreCase)) { ToggleFlowDictation(); }
                else if (cmd.Equals("!mute", StringComparison.OrdinalIgnoreCase)) { _voice.SetMuted(true); }
                else if (cmd.Equals("!unmute", StringComparison.OrdinalIgnoreCase)) { _voice.SetMuted(false); }
                else if (cmd.StartsWith("!highlight ", StringComparison.OrdinalIgnoreCase))
                {
                    var parts = cmd.Split(' ', 6, StringSplitOptions.RemoveEmptyEntries);
                    if (parts.Length >= 5
                        && int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out int hx)
                        && int.TryParse(parts[2], NumberStyles.Integer, CultureInfo.InvariantCulture, out int hy)
                        && int.TryParse(parts[3], NumberStyles.Integer, CultureInfo.InvariantCulture, out int hw)
                        && int.TryParse(parts[4], NumberStyles.Integer, CultureInfo.InvariantCulture, out int hh))
                    {
                        hx = Math.Clamp(hx, -16384, 32768);
                        hy = Math.Clamp(hy, -16384, 32768);
                        hw = Math.Clamp(hw, 36, 4096);
                        hh = Math.Clamp(hh, 28, 4096);
                        string lbl = parts.Length >= 6 ? parts[5].Trim() : "Here";
                        if (lbl.Length > 120) lbl = lbl[..120];
                        _spotlightOverlay?.ShowHighlight(hx, hy, hw, hh, lbl, 6500);
                        _cursorOverlay?.NotifyCursorAction(new OpalCursorActionEvent("locate", hx + hw / 2, hy + hh / 2, lbl, DateTime.UtcNow));
                    }
                }
                else if (cmd.Equals("!clearhighlight", StringComparison.OrdinalIgnoreCase))
                {
                    _spotlightOverlay?.ClearHighlight();
                }
                else if (cmd.StartsWith("!expand", StringComparison.OrdinalIgnoreCase))
                {
                    double secs = 4.0;
                    var parts = cmd.Split(' ', StringSplitOptions.RemoveEmptyEntries);
                    if (parts.Length > 1 &&
                        double.TryParse(parts[1], NumberStyles.Float, CultureInfo.InvariantCulture, out double parsedSecs) &&
                        double.IsFinite(parsedSecs))
                    {
                        secs = Math.Clamp(parsedSecs, 0.5, 60.0);
                    }
                    _forceExpandedUntilSec = nowSec + secs;
                    SetExpanded(true);
                }
                else if (cmd.Equals("!collapse", StringComparison.OrdinalIgnoreCase)) { _forceExpandedUntilSec = -1; SetExpanded(false); }
                else { _voice.SendTextCommand(cmd); _manualHidden = false; }
            }
            SyncVoiceSnapshotFromUi();
        }
        catch { }
    }

    private void EnsureTopmostNoActivate()
    {
        if (_hwnd == IntPtr.Zero) return;
        NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
            NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
    }

    private bool IsCursorInAutoHidePeekStrip()
    {
        if (_previewMode || !NativeMethods.GetCursorPos(out var pt)) return false;
        var rcMon = _primaryMonRect.Width > 0 ? _primaryMonRect : GetPrimaryMonitorGeometry().Monitor;
        int center = rcMon.Left + rcMon.Width / 2;
        int halfSpan = Math.Max(110, (int)Math.Round(rcMon.Width * 0.08));
        return pt.Y >= rcMon.Top && pt.Y <= rcMon.Top + 6
            && pt.X >= center - halfSpan && pt.X <= center + halfSpan;
    }

    private bool IsRealCursorOverIsland(double padPx)
    {
        if (_previewMode || !IsLoaded || !NativeMethods.GetCursorPos(out var pt)) return false;
        try
        {
            var screenPt = new Point(pt.X, pt.Y);
            bool splitVisible = SplitCapsule.Visibility == Visibility.Visible && SplitCapsule.ActualWidth > 4;

            if (MainCapsule.ActualWidth > 4 && MainCapsule.ActualHeight > 4)
            {
                var localMain = MainCapsule.PointFromScreen(screenPt);
                // Include top 12px screen-edge bridge AND the 9px horizontal bridge toward SplitCapsule when split is visible.
                double rightExtra = splitVisible ? padPx + 12.0 : padPx;
                if (localMain.X >= -padPx && localMain.X <= MainCapsule.ActualWidth + rightExtra &&
                    localMain.Y >= -(padPx + 12.0) && localMain.Y <= MainCapsule.ActualHeight + padPx)
                    return true;
            }
            if (splitVisible)
            {
                var localSplit = SplitCapsule.PointFromScreen(screenPt);
                if (localSplit.X >= -(padPx + 12.0) && localSplit.X <= SplitCapsule.ActualWidth + padPx &&
                    localSplit.Y >= -(padPx + 12.0) && localSplit.Y <= SplitCapsule.ActualHeight + padPx)
                    return true;
            }
        }
        catch { }
        return false;
    }

    private void StepShowcaseChoreography(double t)
    {
        var art = _showcaseArt;
        var mediaLive = new MediaSnapshot(true, true, "Starboy", "The Weeknd · Daft Punk", "Spotify", art,
            Color.FromRgb(120, 210, 255), TimeSpan.FromSeconds(84 + t), TimeSpan.FromSeconds(230), true, true);
        var agLive = new AntigravitySnapshot(
            AntigravityPhase.Working,
            "Liquid Glass Shader · 60 FPS",
            3, 5,
            new[] { new AntigravityStep("Optical Refraction", "done"), new AntigravityStep("Dual-Island Split", "in_progress"), new AntigravityStep("MCP Live Bridge", "pending") },
            "Gemini 4 Live",
            DateTime.UtcNow);
        var voiceLive = new VoiceSnapshot(
            true, VoicePhase.Speaking,
            "\"Audit the release build & sync notes\"",
            "Gemini 4 Live · 24 kHz Aoede",
            "Verified on 3440×1440 display. DeskDive Rust core active — 0.0 px drift.");

        if (t < 2.2)
        {
            _media = MediaMonitor.Empty; _ag = AntigravityMonitor.Empty;
            _voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
            _isExpanded = false;
        }
        else if (t < 5.4)
        {
            _media = mediaLive; _ag = AntigravityMonitor.Empty;
            _voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
            _isExpanded = false;
        }
        else if (t < 8.8)
        {
            _media = mediaLive; _ag = agLive;
            _voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
            _isExpanded = false;
        }
        else if (t < 11.8)
        {
            _media = mediaLive; _ag = agLive; _voiceSnap = voiceLive;
            _isExpanded = false;
        }
        else if (t < 16.0)
        {
            _media = mediaLive; _ag = agLive; _voiceSnap = voiceLive;
            _isExpanded = true;
        }
        else if (t < 17.8)
        {
            _media = mediaLive; _ag = AntigravityMonitor.Empty;
            _voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
            _isExpanded = false;
        }
        else
        {
            ShutdownCleanly();
            Close();
            return;
        }

        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    private void OnLocalTick(object? sender, EventArgs e)
    {
        UpdateClockTexts();
        double nowSec = _animClock.Elapsed.TotalSeconds;

        if (_showcaseMode)
        {
            StepShowcaseChoreography(nowSec);
            RefreshLiquidBackdrop();
            return;
        }

        // Support top-center 6px hover peek even when hidden by IdlePillStyle.AutoHide (eliminates AutoHide lockout!)
        if (_idleStyle == IdlePillStyle.AutoHide
            && !_manualHidden
            && !(AutoHideOnFullscreen && _fullscreenHidden && !_fullscreenOverridePeek))
        {
            bool peekEdge = IsCursorInAutoHidePeekStrip();
            if (!_autoHideIdleHoverPeek && peekEdge)
            {
                _autoHideIdleHoverPeek = true;
                _lastCursorInsideSec = nowSec;
                EnsureTopmostNoActivate();
                _uiDirty = true;
            }
            else if (_autoHideIdleHoverPeek && !_isExpanded && !peekEdge && !IsRealCursorOverIsland(padPx: 6)
                     && (nowSec - _lastCursorInsideSec) >= 0.45)
            {
                _autoHideIdleHoverPeek = false;
                RecomputeTargets();
            }
        }

        bool cursorInside = !IsCurrentlyHidden() && IsRealCursorOverIsland(padPx: 4);
        if (cursorInside)
        {
            _lastCursorInsideSec = nowSec;
            _collapseTimer.Stop();
        }
        else
        {
            _hoverExpandTimer.Stop();
            if (_allowTemporaryActivation && NativeMethods.GetForegroundWindow() != _hwnd)
            {
                _allowTemporaryActivation = false;
                _prevForegroundHwnd = IntPtr.Zero;
                Keyboard.ClearFocus();
            }
            if (_isExpanded && !_allowTemporaryActivation && _forceExpandedUntilSec <= nowSec && (nowSec - _lastCursorInsideSec) >= 0.160)
            {
                SetExpanded(false);
            }
        }

        if (_forceExpandedUntilSec > nowSec && !_isExpanded) SetExpanded(true);

        if (HasPendingConfirm)
            UpdateConfirmCountdownUi();

        if (_lastLiveScreenUi != (_voice.IsLiveScreenEnabled && _voiceSnap.IsRunning)
            || _lastLiveCameraUi != _webcam.IsRunning
            || _lastMutedUi != (_voiceSnap.IsRunning && _voice.IsMuted))
        {
            _uiDirty = true;
        }

        ++_agPollCounter;

        if (_uiDirty)
        {
            _uiDirty = false;
            ApplyStateToUi();
            RecomputeTargets();
        }

        if (!IsCurrentlyHidden())
        {
            RefreshLiquidBackdrop();
            if ((_agPollCounter % 10) == 0)
            {
                PositionTopCenter();
                EnsureTopmostNoActivate();
            }
        }
    }

    private void UpdateClockTexts()
    {
        var now = DateTime.Now;
        int minuteKey = now.Hour * 60 + now.Minute;
        if (minuteKey != _lastClockMinuteKey)
        {
            _lastClockMinuteKey = minuteKey;
            _lastClockText = now.ToString("HH:mm");
            HeaderClockText.Text = _lastClockText;
            if (_idleStyle == IdlePillStyle.Clock) IdleInfoText.Text = _lastClockText;
        }
        if (_idleStyle == IdlePillStyle.Vitals)
        {
            string vitals = ReadBatteryCompactText();
            if (vitals != _lastIdleVitalsText)
            {
                _lastIdleVitalsText = vitals;
                IdleInfoText.Text = vitals;
            }
        }
    }

    private static string ReadBatteryCompactText()
    {
        try
        {
            var ps = System.Windows.Forms.SystemInformation.PowerStatus;
            int pct = (int)Math.Round(Math.Clamp(ps.BatteryLifePercent, 0f, 1f) * 100.0);
            if (ps.BatteryChargeStatus != System.Windows.Forms.BatteryChargeStatus.NoSystemBattery && pct > 0)
            {
                bool charging = ps.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Online;
                return charging ? $"⚡ {pct}%" : $"{pct}%";
            }
        }
        catch { }
        return DateTime.Now.ToString("HH:mm");
    }

    private void RestorePreviousForegroundWindow()
    {
        IntPtr prev = _prevForegroundHwnd;
        _prevForegroundHwnd = IntPtr.Zero;
        if (prev != IntPtr.Zero && prev != _hwnd && NativeMethods.IsWindow(prev))
        {
            NativeMethods.SetForegroundWindow(prev);
        }
    }

    private void SetExpanded(bool expanded)
    {
        if (_isExpanded == expanded) { RecomputeTargets(); return; }
        _isExpanded = expanded;
        _isExpandedVolatile = expanded;
        if (!expanded)
        {
            bool wasActivated = _allowTemporaryActivation;
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            if (wasActivated) RestorePreviousForegroundWindow();
        }
        // ZERO-LAG FAST PATH: never call ApplyStateToUi() / Measure() on hover/collapse!
        // Only update sheen trigger and compute targets using the pre-cached expanded height.
        _sheenTriggerSec = _animClock.Elapsed.TotalSeconds;
        RecomputeTargets();
        // Immediate impulse frame so motion starts visibly on frame 0 with 0 ms dead frame!
        if (!_previewMode)
        {
            double now = _animClock.Elapsed.TotalSeconds;
            _lastFrameSec = now;
            StepVisualFrame(0.016, now);
        }
    }

    private bool HasActiveFlow => _flowSnap.Phase != FlowPhase.Idle;
    private bool HasPendingConfirm =>
        _voiceSnap.PendingReviewId.HasValue
        && (!_voiceSnap.PendingReviewDeadlineUtc.HasValue || DateTime.UtcNow < _voiceSnap.PendingReviewDeadlineUtc.Value);
    private bool HasActiveAntigravity => _ag.Phase == AntigravityPhase.Working || _ag.Phase == AntigravityPhase.Done;
    private bool HasActiveMedia => _media.HasSession && _media.IsPlaying;
    private bool HasAnyMedia => _media.HasSession;
    private bool ShowDualSplit => !_isExpanded && !HasPendingConfirm && (_voiceSnap.IsRunning || HasActiveFlow || HasActiveAntigravity) && HasActiveMedia;

    private void UpdateConfirmCountdownUi()
    {
        if (!_voiceSnap.PendingReviewId.HasValue) return;
        double remainingSec = _voiceSnap.PendingReviewDeadlineUtc.HasValue
            ? Math.Max(0.0, (_voiceSnap.PendingReviewDeadlineUtc.Value - DateTime.UtcNow).TotalSeconds)
            : 10.0;
        double total = Math.Max(1.0, _activeConfirmTotalSec);
        double ratio = Math.Clamp(remainingSec / total, 0.0, 1.0);
        string secsText = $"{Math.Max(0, (int)Math.Ceiling(remainingSec))}s";

        CompactConfirmCountdown.Text = secsText;
        CompactConfirmProgressScale.ScaleX = ratio;
        ExpandedConfirmCountdown.Text = secsText;
        ExpandedConfirmProgressScale.ScaleX = ratio;
    }

    private void ApplyStateToUi()
    {
        bool showConfirm = HasPendingConfirm;
        bool showFlowCompact = !showConfirm && HasActiveFlow;
        bool showVoiceCompact = !showConfirm && !showFlowCompact && _voiceSnap.IsRunning;
        bool showAgCompact = !showConfirm && !showFlowCompact && !showVoiceCompact && HasActiveAntigravity;
        bool showMediaCompact = !showConfirm && !showFlowCompact && !showVoiceCompact && !showAgCompact && HasAnyMedia;
        bool showIdleCompact = !showConfirm && !showFlowCompact && !showVoiceCompact && !showAgCompact && !showMediaCompact;

        string morphKey = $"{_isExpanded}|{showConfirm}|{showFlowCompact}|{showVoiceCompact}|{showAgCompact}|{showMediaCompact}|{ShowDualSplit}";
        if (morphKey != _lastMorphKey)
        {
            _lastMorphKey = morphKey;
            _sheenTriggerSec = _animClock.Elapsed.TotalSeconds;
        }

        if (!_previewMode && _cursorOverlay is not null)
        {
            _cursorOverlay.SetAgentExecuting(_voiceSnap.Phase == VoicePhase.Executing, _voiceSnap.StatusText);
        }

        CompactConfirmView.Visibility = showConfirm ? Visibility.Visible : Visibility.Collapsed;
        ExpandedConfirmBanner.Visibility = showConfirm ? Visibility.Visible : Visibility.Collapsed;
        if (showConfirm)
        {
            string summary = string.IsNullOrWhiteSpace(_voiceSnap.PendingReviewSummary)
                ? "Confirm desktop action"
                : _voiceSnap.PendingReviewSummary;
            CompactConfirmSummary.Text = summary;
            ExpandedConfirmSummary.Text = summary;
            UpdateConfirmCountdownUi();
        }

        CompactFlowView.Visibility = showFlowCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactVoiceView.Visibility = showVoiceCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactAgView.Visibility = showAgCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactMediaView.Visibility = showMediaCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactIdleView.Visibility = showIdleCompact ? Visibility.Visible : Visibility.Collapsed;

        if (showFlowCompact)
        {
            CompactFlowText.Text = _flowSnap.StatusText;
            CompactFlowDot.Fill = _flowSnap.Phase switch
            {
                FlowPhase.Error => BrushRed,
                FlowPhase.Listening or FlowPhase.EditingListening => BrushSkyBlue,
                _ => BrushPureWhite
            };
            FV0.Background = FV4.Background = BrushMutedMid;
            FV1.Background = FV3.Background = BrushMutedLight;
            FV2.Background = BrushPureWhite;
            if (CompactFlowActionBtn is not null)
            {
                CompactFlowActionBtn.Background = BrushGlassCompactBg;
                CompactFlowActionBtn.BorderBrush = BrushGlassFlowActionBorder;
            }
        }

        // Configure zero-self-glaze idle capsule content according to user's selected IdlePillStyle
        if (showIdleCompact)
        {
            switch (_idleStyle)
            {
                case IdlePillStyle.Blank:
                    IdlePulseDot.Visibility = Visibility.Collapsed;
                    IdleInfoText.Visibility = Visibility.Collapsed;
                    IdleMicBtn.Visibility = Visibility.Collapsed;
                    break;
                case IdlePillStyle.Vitals:
                    IdlePulseDot.Visibility = Visibility.Visible;
                    IdleInfoText.Text = ReadBatteryCompactText();
                    IdleInfoText.Visibility = Visibility.Visible;
                    IdleMicBtn.Visibility = Visibility.Visible;
                    break;
                case IdlePillStyle.Clock:
                    IdlePulseDot.Visibility = Visibility.Collapsed;
                    IdleInfoText.Text = string.IsNullOrEmpty(_lastClockText) ? DateTime.Now.ToString("HH:mm") : _lastClockText;
                    IdleInfoText.Visibility = Visibility.Visible;
                    IdleMicBtn.Visibility = Visibility.Visible;
                    break;
                default: // Minimal & AutoHide
                    IdlePulseDot.Visibility = Visibility.Visible;
                    IdleInfoText.Visibility = Visibility.Collapsed;
                    IdleMicBtn.Visibility = Visibility.Visible;
                    break;
            }
        }

        HeaderModeText.Text = HasActiveFlow
            ? (_flowSnap.IsEditMode || _flowSnap.Phase == FlowPhase.EditingListening ? "Flow Edit" : $"Flow · {_flowSnap.Phase}")
            : _voiceSnap.IsRunning
                ? (_voice.IsMuted ? "Muted" : _voiceSnap.Phase.ToString())
                : HasActiveAntigravity
                    ? (_ag.Phase == AntigravityPhase.Done ? "Done" : "Working")
                    : HasActiveMedia
                        ? "Playing"
                        : "Ready";

        RefreshIdleStyleButtons();

        if (HasAnyMedia)
        {
            CompactMediaTitle.Text = _media.Title;
            ExpandedMediaTitle.Text = _media.Title;
            ExpandedMediaSubtitle.Text = string.IsNullOrWhiteSpace(_media.Artist) ? _media.SourceApp : $"{_media.Artist} · {_media.SourceApp}";

            CompactArtImage.Source = _media.AlbumArt;
            ExpandedArtImage.Source = _media.AlbumArt;
            SplitArtImage.Source = _media.AlbumArt;

            bool hasArt = _media.AlbumArt is not null;
            CompactArtFallback.Visibility = hasArt ? Visibility.Collapsed : Visibility.Visible;
            ExpandedArtFallback.Visibility = hasArt ? Visibility.Collapsed : Visibility.Visible;
            SplitArtFallback.Visibility = hasArt ? Visibility.Collapsed : Visibility.Visible;

            var accentBrush = GetCachedMediaAccentBrush(_media.AccentColor);
            CEq0.Background = CEq1.Background = CEq2.Background = CEq3.Background = accentBrush;
            EEq0.Background = EEq1.Background = EEq2.Background = EEq3.Background = accentBrush;

            PlayGlyph.Visibility = _media.IsPlaying ? Visibility.Collapsed : Visibility.Visible;
            PauseGlyph.Visibility = _media.IsPlaying ? Visibility.Visible : Visibility.Collapsed;

            MediaPosText.Text = FormatTime(_media.Position);
            MediaDurText.Text = _media.Duration > TimeSpan.Zero ? FormatTime(_media.Duration) : "--:--";
            double mediaRatio = _media.Duration.TotalSeconds > 0.5 ? Math.Clamp(_media.Position.TotalSeconds / _media.Duration.TotalSeconds, 0.0, 1.0) : 0.0;
            MediaProgressScale.ScaleX = mediaRatio;
            MediaProgressFill.Background = _media.IsPlaying ? accentBrush : BrushMutedLight;
        }
        else if (CompactArtImage.Source is not null)
        {
            // Release old album art bitmap references once media session ends.
            CompactArtImage.Source = null;
            ExpandedArtImage.Source = null;
            SplitArtImage.Source = null;
            CompactArtFallback.Visibility = Visibility.Visible;
            ExpandedArtFallback.Visibility = Visibility.Visible;
            SplitArtFallback.Visibility = Visibility.Visible;
        }

        bool showExpandedAg = HasActiveAntigravity;
        if (showExpandedAg)
        {
            CompactAgFocus.Text = _ag.FocusText;
            ExpandedAgFocusText.Text = _ag.FocusText;
            bool isDone = _ag.Phase == AntigravityPhase.Done;

            CompactAgDoneCircle.Visibility = isDone ? Visibility.Visible : Visibility.Collapsed;
            CompactAgRingTrack.Visibility = isDone ? Visibility.Collapsed : Visibility.Visible;
            CompactAgRingArc.Visibility = isDone ? Visibility.Collapsed : Visibility.Visible;
            ExpandedAgDoneCircle.Visibility = isDone ? Visibility.Visible : Visibility.Collapsed;
            ExpandedAgRingTrack.Visibility = isDone ? Visibility.Collapsed : Visibility.Visible;
            ExpandedAgRingArc.Visibility = isDone ? Visibility.Collapsed : Visibility.Visible;

            CompactAgCounter.Text = isDone ? "Done" : (_ag.TotalSteps > 0 ? $"{_ag.DoneSteps}/{_ag.TotalSteps}" : "Active");
            CompactAgCounter.Foreground = isDone ? BrushPureWhite : BrushMutedLight;
            ExpandedAgPhaseText.Text = isDone ? "Done" : (string.IsNullOrEmpty(_ag.ModelLabel) ? "Working" : _ag.ModelLabel);
            ExpandedAgPhaseText.Foreground = isDone ? BrushPureWhite : BrushMutedMid;

            ExpandedAgStepCount.Text = _ag.TotalSteps > 0 ? $"{_ag.DoneSteps} / {_ag.TotalSteps}" : (isDone ? "100%" : "");
            ExpandedAgProgressScale.ScaleX = _ag.TotalSteps > 0 ? _ag.Progress : (isDone ? 1.0 : 0.35);
            ExpandedAgProgressFill.Background = BrushPureWhite;

            var activeStep = _ag.Steps.FirstOrDefault(s => string.Equals(s.Status, "in_progress", StringComparison.OrdinalIgnoreCase));
            var nextPending = _ag.Steps.FirstOrDefault(s => string.Equals(s.Status, "pending", StringComparison.OrdinalIgnoreCase));
            if (!isDone && activeStep is not null)
            {
                ExpandedAgNextStep.Text = nextPending is not null
                    ? $"Now: {activeStep.Title}  ·  Next: {nextPending.Title}"
                    : $"Now: {activeStep.Title}";
                ExpandedAgNextStep.Visibility = Visibility.Visible;
            }
            else ExpandedAgNextStep.Visibility = Visibility.Collapsed;
        }

        string compactPrefix = _voiceSnap.Phase == VoicePhase.Agent ? "Agent" : "Opal";
        bool isMuted = _voiceSnap.IsRunning && _voice.IsMuted;
        string compactStatus = isMuted && _voiceSnap.Phase != VoicePhase.Listening
            ? $"{_voiceSnap.StatusText} · Muted"
            : _voiceSnap.StatusText;
        CompactVoiceText.Text = $"{compactPrefix} · {compactStatus}";
        ExpandedVoiceStatus.Text = isMuted && _voiceSnap.Phase != VoicePhase.Listening
            ? $"{_voiceSnap.StatusText} · Mic muted"
            : _voiceSnap.StatusText;
        ExpandedVoiceDetail.Text = isMuted && _voiceSnap.Phase is VoicePhase.Executing or VoicePhase.Agent
            ? "Mic muted — Opal keeps working while you talk"
            : (string.IsNullOrWhiteSpace(_voiceSnap.DetailText) ? "Gemini 4 Live · DeskDive Core (@lymvista)" : _voiceSnap.DetailText);

        bool hasReply = !string.IsNullOrWhiteSpace(_voiceSnap.LastReplyText);
        LiveReplyBorder.Visibility = hasReply ? Visibility.Visible : Visibility.Collapsed;
        LiveReplyText.Text = hasReply ? _voiceSnap.LastReplyText : string.Empty;

        bool isPaused = _voiceSnap.IsRunning && _voiceSnap.IsPaused;
        CompactPausedBadge.Visibility = isPaused ? Visibility.Visible : Visibility.Collapsed;
        PausedBadge.Visibility = isPaused ? Visibility.Visible : Visibility.Collapsed;

        bool showLatency = _behaviorSettings.ShowLatencyChip && _voiceSnap.LastToolLatencyMs.HasValue;
        LatencyChip.Visibility = showLatency ? Visibility.Visible : Visibility.Collapsed;
        if (showLatency)
        {
            LatencyChipText.Text = $"{_voiceSnap.LastToolLatencyMs!.Value} ms";
            LatencyChip.ToolTip = string.IsNullOrWhiteSpace(_voiceSnap.LastToolName)
                ? "Last tool latency"
                : $"{_voiceSnap.LastToolName} latency";
        }

        RefreshBehaviorUi();
        RefreshPrivacyBadges();

        if (_voiceSnap.IsRunning)
        {
            ExpandedVoiceBtn.Background = BrushRed;
            ExpandedVoiceBtn.Foreground = Brushes.White;
            ExpandedVoiceMicIcon.Visibility = Visibility.Collapsed;
            ExpandedVoiceStopIcon.Visibility = Visibility.Visible;
            ExpandedVoiceLabel.Text = "Stop";
        }
        else
        {
            ExpandedVoiceBtn.Background = BrushWhite;
            ExpandedVoiceBtn.Foreground = BrushObsidian;
            ExpandedVoiceMicIcon.Visibility = Visibility.Visible;
            ExpandedVoiceStopIcon.Visibility = Visibility.Collapsed;
            ExpandedVoiceLabel.Text = "Opal Voice";
        }

        ExpandedMediaSection.Visibility = HasAnyMedia ? Visibility.Visible : Visibility.Collapsed;
        ExpandedAgSection.Visibility = showExpandedAg ? Visibility.Visible : Visibility.Collapsed;
        MediaAgDivider.Visibility = (HasAnyMedia && showExpandedAg) ? Visibility.Visible : Visibility.Collapsed;
        ExpandedVoiceSection.Visibility = Visibility.Visible;

        HeaderStatusDot.Fill = HasActiveFlow ? BrushSkyBlue
            : _webcam.IsRunning ? BrushRed
            : (_voiceSnap.IsRunning && _voiceSnap.IsPaused) ? BrushAmber
            : (_voiceSnap.IsRunning && _voice.IsMuted) ? BrushAmber
            : (_voice.IsLiveScreenEnabled && _voiceSnap.IsRunning) ? BrushSkyBlue
            : _voiceSnap.IsRunning ? BrushPureWhite
            : HasActiveAntigravity ? BrushPureWhite
            : HasActiveMedia ? GetCachedMediaAccentBrush(_media.AccentColor)
            : BrushMutedLight;

        if (_voiceSnap.Phase == VoicePhase.Stopped)
        {
            _liveCameraError = null;
        }
        if (!string.IsNullOrWhiteSpace(_liveCameraError))
        {
            ExpandedVoiceDetail.Text = _liveCameraError;
        }
        RefreshLiveMediaUi();
        _expandedHeightDirty = true;

        // Pre-measure expanded height right when content changes (never on hover!) and size window dynamically
        double measuredExpanded = ComputeExpandedHeight();
        if (!_previewMode)
        {
            double targetWinH = Math.Clamp(Math.Ceiling(measuredExpanded + 96.0), 590.0, 740.0);
            if (_webcam.IsRunning) targetWinH = Math.Max(targetWinH, 720.0);
            if (Math.Abs(Height - targetWinH) > 1.0)
            {
                Height = targetWinH;
                MainBackdropImage.Height = targetWinH;
                SplitBackdropImage.Height = targetWinH;
            }
        }
    }

    private void RecomputeTargets()
    {
        bool hidden = IsCurrentlyHidden();
        _slideYSpring.Target = hidden ? -72.0 : 0.0;
        _opacitySpring.Target = hidden ? 0.0 : 1.0;

        if (_isExpanded && !hidden)
        {
            _widthSpring.Target = 436.0;
            _heightSpring.Target = ComputeExpandedHeight();
            _radiusSpring.Target = 34.0;
            _splitSpring.Target = 0.0;
            _expandBlendSpring.Target = 1.0;
        }
        else
        {
            _expandBlendSpring.Target = 0.0;
            if (HasPendingConfirm) { _widthSpring.Target = 416.0; _heightSpring.Target = 42.0; _radiusSpring.Target = 21.0; }
            else if (HasActiveFlow) { _widthSpring.Target = 352.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
            else if (_voiceSnap.IsRunning) { _widthSpring.Target = 396.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
            else if (HasActiveAntigravity) { _widthSpring.Target = 316.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
            else if (HasAnyMedia) { _widthSpring.Target = 294.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
            else
            {
                (_widthSpring.Target, _heightSpring.Target, _radiusSpring.Target) = _idleStyle switch
                {
                    IdlePillStyle.Blank => (88.0, 26.0, 13.0),
                    IdlePillStyle.Vitals => (124.0, 30.0, 15.0),
                    IdlePillStyle.Clock => (108.0, 30.0, 15.0),
                    _ => (96.0, 30.0, 15.0), // Minimal / AutoHide: sleek Apple sleeping notch!
                };
            }
            _splitSpring.Target = ShowDualSplit ? 1.0 : 0.0;
        }
        EnsureRenderLoopActive();
    }

    private bool IsMorphing() =>
        !_widthSpring.IsSettled ||
        !_heightSpring.IsSettled ||
        !_radiusSpring.IsSettled ||
        !_slideYSpring.IsSettled ||
        !_opacitySpring.IsSettled ||
        !_splitSpring.IsSettled ||
        !_expandBlendSpring.IsSettled;

    private bool NeedsContinuousSubAnim() =>
        !IsCurrentlyHidden() &&
        (HasPendingConfirm ||
         (HasAnyMedia && _media.IsPlaying) ||
         HasActiveFlow ||
         (_voiceSnap.IsRunning && !(_voice.IsMuted && _voiceSnap.Phase is not (VoicePhase.Executing or VoicePhase.Agent or VoicePhase.Speaking))) ||
         _ag.Phase == AntigravityPhase.Working);

    private void EnsureRenderLoopActive()
    {
        if (_previewMode) return;
        if (!_renderLoopActive)
        {
            _renderLoopActive = true;
            _lastFrameSec = _animClock.Elapsed.TotalSeconds;
            CompositionTarget.Rendering += OnRenderFrame;
        }
    }

    private double ComputeExpandedHeight()
    {
        if (!_expandedHeightDirty && !_previewMode)
            return _cachedExpandedHeight;
        var prevVis = ExpandedLayer.Visibility;
        ExpandedLayer.Visibility = Visibility.Visible;
        ExpandedLayer.Measure(new Size(396.0, double.PositiveInfinity));
        double measured = ExpandedLayer.DesiredSize.Height + 6.0;
        ExpandedLayer.Visibility = prevVis;
        _cachedExpandedHeight = Math.Clamp(Math.Ceiling(measured), 160.0, 640.0);
        _expandedHeightDirty = false;
        return _cachedExpandedHeight;
    }

    private void OnRenderFrame(object? sender, EventArgs e)
    {
        double now = _animClock.Elapsed.TotalSeconds;
        double dt = _lastFrameSec > 0 ? now - _lastFrameSec : 0.008;
        _lastFrameSec = now;
        StepVisualFrame(dt, now);

        // Detach full-refresh CompositionTarget.Rendering as soon as springs & sheen settle -> 0% idle GPU!
        double sheenAge = now - _sheenTriggerSec;
        bool sheenRunning = sheenAge >= 0 && sheenAge < 0.36;
        if (!_showcaseMode && !IsMorphing() && !sheenRunning)
        {
            CompositionTarget.Rendering -= OnRenderFrame;
            _renderLoopActive = false;
            if (NeedsContinuousSubAnim())
            {
                if (!_subAnimTimer.IsEnabled) _subAnimTimer.Start();
            }
            else if (_subAnimTimer.IsEnabled)
            {
                _subAnimTimer.Stop();
            }
        }
        else if (_subAnimTimer.IsEnabled)
        {
            _subAnimTimer.Stop();
        }
    }

    private void StepVisualFrame(double dt, double t)
    {
        double w = Math.Max(44.0, _widthSpring.Step(dt, 820.0, 44.0));
        double h = Math.Max(22.0, _heightSpring.Step(dt, 820.0, 44.0));
        double r = Math.Clamp(_radiusSpring.Step(dt, 820.0, 44.0), 10.0, Math.Min(w, h) / 2.0);
        double slideY = _slideYSpring.Step(dt, 680.0, 42.0);
        double masterOpacity = Math.Clamp(_opacitySpring.Step(dt, 680.0, 42.0), 0.0, 1.0);
        double split = Math.Clamp(_splitSpring.Step(dt, 740.0, 40.0), 0.0, 1.0);
        double expBlend = Math.Clamp(_expandBlendSpring.Step(dt, 980.0, 52.0), 0.0, 1.0);

        bool geomChanged = false;
        if (Math.Abs(w - _lastRenderedW) > 0.05 || Math.Abs(h - _lastRenderedH) > 0.05 || Math.Abs(r - _lastRenderedR) > 0.05)
        {
            _lastRenderedW = w; _lastRenderedH = h; _lastRenderedR = r;
            MainCapsule.Width = w;
            MainCapsule.Height = h;
            MainCapsule.CornerRadius = new CornerRadius(r);
            MainShadowContact.CornerRadius = new CornerRadius(r);

            double innerW = Math.Max(1.0, w - 2.5);
            double innerH = Math.Max(1.0, h - 2.5);
            double innerR = Math.Max(0.0, r - 1.25);
            MainInnerClip.Rect = new Rect(0, 0, innerW, innerH);
            MainInnerClip.RadiusX = innerR;
            MainInnerClip.RadiusY = innerR;
            MainInnerBevel.CornerRadius = new CornerRadius(innerR);
            geomChanged = true;
        }

        if (double.IsNaN(_lastRenderedSlideY) || Math.Abs(slideY - _lastRenderedSlideY) > 0.05)
        {
            _lastRenderedSlideY = slideY;
            IslandSlideTransform.Y = slideY;
            geomChanged = true;
        }

        if (double.IsNaN(_lastRenderedOpacity) || Math.Abs(masterOpacity - _lastRenderedOpacity) > 0.005)
        {
            _lastRenderedOpacity = masterOpacity;
            IslandAssembly.Opacity = masterOpacity;
            IslandAssembly.IsHitTestVisible = masterOpacity > 0.15;
        }

        if (double.IsNaN(_lastRenderedExpBlend) || Math.Abs(expBlend - _lastRenderedExpBlend) > 0.004)
        {
            _lastRenderedExpBlend = expBlend;
            double compactOp = Math.Clamp(1.0 - expBlend * 2.8, 0.0, 1.0);
            double expandedOp = Math.Clamp((expBlend - 0.05) / 0.70, 0.0, 1.0);
            double expScale = 0.95 + 0.05 * expBlend;
            CompactLayer.Opacity = compactOp;
            CompactLayer.Visibility = compactOp > 0.02 ? Visibility.Visible : Visibility.Collapsed;
            ExpandedLayer.Opacity = expandedOp;
            ExpandedLayer.Visibility = expandedOp > 0.02 ? Visibility.Visible : Visibility.Collapsed;
            ExpandedScaleTransform.ScaleX = expScale;
            ExpandedScaleTransform.ScaleY = expScale;
        }

        double splitW = 0, splitM = 0;
        if (double.IsNaN(_lastRenderedSplit) || Math.Abs(split - _lastRenderedSplit) > 0.005)
        {
            _lastRenderedSplit = split;
            if (split > 0.01)
            {
                splitW = Math.Round(38.0 * split);
                splitM = Math.Round(9.0 * split);
                SplitCapsule.Visibility = Visibility.Visible;
                SplitCapsule.Width = splitW;
                SplitCapsule.Margin = new Thickness(splitM, 0, 0, 0);
                SplitCapsule.Opacity = split;
                SplitTopHitBridge.Visibility = Visibility.Visible;
                SplitTopHitBridge.Width = splitW + splitM;
                SplitShadowGlow.Visibility = Visibility.Visible;
                SplitShadowGlow.Width = splitW + 20.0;
                SplitShadowGlow.Margin = new Thickness(splitM - 10.0, -2.0, -10.0, -14.0);
                SplitShadowGlow.Opacity = split;
            }
            else
            {
                SplitCapsule.Visibility = Visibility.Collapsed;
                SplitCapsule.Width = 0;
                SplitCapsule.Margin = new Thickness(0);
                SplitCapsule.Opacity = 0;
                SplitTopHitBridge.Visibility = Visibility.Collapsed;
                SplitTopHitBridge.Width = 0;
                SplitShadowGlow.Visibility = Visibility.Collapsed;
                SplitShadowGlow.Width = 0;
                SplitShadowGlow.Opacity = 0;
            }
            geomChanged = true;
        }
        else if (split > 0.01)
        {
            splitW = SplitCapsule.Width;
            splitM = SplitCapsule.Margin.Left;
        }

        if (geomChanged)
        {
            SyncBackdropOffsets(w, splitW, splitM);
        }

        // Dynamic glass specular glint sweep on every morph (crisp 360 ms to match snappy spring)
        double sheenAge = t - _sheenTriggerSec;
        if (sheenAge >= 0 && sheenAge < 0.36)
        {
            double p = sheenAge / 0.36;
            MainSpecularSweep.Opacity = Math.Sin(p * Math.PI) * 0.72;
            MainSheenX.X = -160.0 + (w + 300.0) * p;
        }
        else if (MainSpecularSweep.Opacity > 0)
        {
            MainSpecularSweep.Opacity = 0;
        }

        if (masterOpacity > 0.05 && (_previewMode || (t - _lastSubAnimSec) >= 0.030))
        {
            _lastSubAnimSec = t;
            if (HasPendingConfirm) UpdateConfirmCountdownUi();
            AnimateEqualizer(t);
            AnimateVoiceWave(t);
            AnimateAntigravityRings(t);
        }
    }

    private void AnimateEqualizer(double t)
    {
        if (!HasAnyMedia) return;
        bool playing = _media.IsPlaying;
        double h0 = playing ? 5.0 + 9.0 * (0.5 + 0.5 * Math.Sin(t * 7.2 + 0.3)) : 4.0;
        double h1 = playing ? 6.0 + 10.5 * (0.5 + 0.5 * Math.Sin(t * 9.1 + 1.9)) : 4.0;
        double h2 = playing ? 5.0 + 9.5 * (0.5 + 0.5 * Math.Sin(t * 6.4 + 3.4)) : 4.0;
        double h3 = playing ? 4.0 + 8.0 * (0.5 + 0.5 * Math.Sin(t * 8.3 + 4.8)) : 4.0;
        CEq0.Height = h0; CEq1.Height = h1; CEq2.Height = h2; CEq3.Height = h3;
        EEq0.Height = h0 * 1.15; EEq1.Height = h1 * 1.15; EEq2.Height = h2 * 1.15; EEq3.Height = h3 * 1.15;
    }

    private void AnimateVoiceWave(double t)
    {
        if (HasActiveFlow)
        {
            if (_flowSnap.Phase is FlowPhase.Listening or FlowPhase.EditingListening)
            {
                _flow.FillLiveBars(_barsScratch);
                FV0.Height = 4.0 + Math.Max(_barsScratch[1] * 14.0, 2.0 + 3.0 * (0.5 + 0.5 * Math.Sin(t * 9.0)));
                FV1.Height = 5.0 + Math.Max(_barsScratch[2] * 16.0, 3.0 + 4.0 * (0.5 + 0.5 * Math.Sin(t * 10.5 + 1.0)));
                FV2.Height = 6.0 + Math.Max(_barsScratch[3] * 17.0, 4.0 + 5.0 * (0.5 + 0.5 * Math.Sin(t * 8.5 + 2.0)));
                FV3.Height = 5.0 + Math.Max(_barsScratch[4] * 16.0, 3.0 + 4.0 * (0.5 + 0.5 * Math.Sin(t * 11.2 + 3.0)));
                FV4.Height = 4.0 + Math.Max(_barsScratch[5] * 14.0, 2.0 + 3.0 * (0.5 + 0.5 * Math.Sin(t * 9.6 + 4.0)));
            }
            else if (_flowSnap.Phase == FlowPhase.Processing)
            {
                FV0.Height = 5.0 + 6.0 * (0.5 + 0.5 * Math.Sin(t * 12.0 + 0.0));
                FV1.Height = 5.0 + 8.0 * (0.5 + 0.5 * Math.Sin(t * 12.0 + 0.9));
                FV2.Height = 5.0 + 9.0 * (0.5 + 0.5 * Math.Sin(t * 12.0 + 1.8));
                FV3.Height = 5.0 + 8.0 * (0.5 + 0.5 * Math.Sin(t * 12.0 + 2.7));
                FV4.Height = 5.0 + 6.0 * (0.5 + 0.5 * Math.Sin(t * 12.0 + 3.6));
            }
            else
            {
                FV0.Height = FV1.Height = FV2.Height = FV3.Height = FV4.Height = 5.0;
            }
        }
        if (!_voiceSnap.IsRunning) { ESV0.Height = 5; ESV1.Height = 10; ESV2.Height = 13; ESV3.Height = 7; return; }
        bool busy = _voiceSnap.Phase is VoicePhase.Executing or VoicePhase.Agent or VoicePhase.Speaking;
        bool mutedIdle = _voice.IsMuted && !busy;
        if (mutedIdle)
        {
            SV0.Height = 4.0; SV1.Height = 4.0; SV2.Height = 4.0; SV3.Height = 4.0; SV4.Height = 4.0;
            ESV0.Height = 4.0; ESV1.Height = 4.0; ESV2.Height = 4.0; ESV3.Height = 4.0;
            return;
        }
        double speed = busy ? 10.8 : 6.4;
        double amp = _voiceSnap.Phase == VoicePhase.Starting ? 0.55 : 1.0;

        double b0 = 4.5 + 8.5 * amp * (0.5 + 0.5 * Math.Sin(t * speed + 0.0));
        double b1 = 6.0 + 11.0 * amp * (0.5 + 0.5 * Math.Sin(t * (speed * 1.15) + 1.1));
        double b2 = 7.0 + 11.5 * amp * (0.5 + 0.5 * Math.Sin(t * (speed * 0.92) + 2.2));
        double b3 = 6.0 + 10.5 * amp * (0.5 + 0.5 * Math.Sin(t * (speed * 1.22) + 3.5));
        double b4 = 4.5 + 8.0 * amp * (0.5 + 0.5 * Math.Sin(t * (speed * 1.05) + 4.7));

        SV0.Height = b0; SV1.Height = b1; SV2.Height = b2; SV3.Height = b3; SV4.Height = b4;
        ESV0.Height = b0; ESV1.Height = b1; ESV2.Height = b2; ESV3.Height = b3;
    }

    private void AnimateAntigravityRings(double t)
    {
        if (_ag.Phase != AntigravityPhase.Working) return;
        double progress = _ag.TotalSteps > 0 ? Math.Max(0.18, _ag.Progress) : 0.35;
        double sweepDeg = Math.Clamp(progress * 330.0, 55.0, 330.0);

        if (Math.Abs(sweepDeg - _lastRenderedAgArcSweep) > 0.5)
        {
            _lastRenderedAgArcSweep = sweepDeg;
            CompactAgRingArc.Data = BuildArcGeometry(10.0, 10.0, 8.0, 0.0, sweepDeg);
            ExpandedAgRingArc.Data = BuildArcGeometry(9.0, 9.0, 7.0, 0.0, sweepDeg);
            CompactAgRingArc.RenderTransform = new RotateTransform(0, 10, 10);
            ExpandedAgRingArc.RenderTransform = new RotateTransform(0, 9, 9);
        }

        double angle = (t * 210.0) % 360.0;
        if (CompactAgRingArc.RenderTransform is RotateTransform rt1) rt1.Angle = angle;
        if (ExpandedAgRingArc.RenderTransform is RotateTransform rt2) rt2.Angle = angle;
    }

    private static Geometry BuildArcGeometry(double cx, double cy, double radius, double startAngleDeg, double sweepAngleDeg)
    {
        double startRad = (startAngleDeg - 90.0) * Math.PI / 180.0;
        double endRad = (startAngleDeg + sweepAngleDeg - 90.0) * Math.PI / 180.0;
        var startPt = new Point(cx + radius * Math.Cos(startRad), cy + radius * Math.Sin(startRad));
        var endPt = new Point(cx + radius * Math.Cos(endRad), cy + radius * Math.Sin(endRad));
        var fig = new PathFigure { StartPoint = startPt, IsClosed = false };
        fig.Segments.Add(new ArcSegment(endPt, new Size(radius, radius), 0, sweepAngleDeg > 180.0, SweepDirection.Clockwise, true));
        var geom = new PathGeometry();
        geom.Figures.Add(fig);
        geom.Freeze();
        return geom;
    }

    private static string FormatTime(TimeSpan ts)
    {
        if (ts < TimeSpan.Zero) ts = TimeSpan.Zero;
        return ts.TotalHours >= 1.0 ? $"{(int)ts.TotalHours}:{ts.Minutes:D2}:{ts.Seconds:D2}" : $"{(int)ts.TotalMinutes}:{ts.Seconds:D2}";
    }

    private void OnIdleStyleClick(object sender, RoutedEventArgs e)
    {
        if (sender is System.Windows.Controls.Button btn && btn.Tag is string tag &&
            Enum.TryParse<IdlePillStyle>(tag, ignoreCase: true, out var style))
        {
            SetIdleStyle(style);
        }
    }

    private void RefreshIdleStyleButtons()
    {
        (System.Windows.Controls.Button btn, IdlePillStyle st)[] buttons =
        {
            (BtnIdleMinimal, IdlePillStyle.Minimal),
            (BtnIdleBlank, IdlePillStyle.Blank),
            (BtnIdleVitals, IdlePillStyle.Vitals),
            (BtnIdleClock, IdlePillStyle.Clock),
            (BtnIdleAutoHide, IdlePillStyle.AutoHide)
        };
        foreach (var (btn, st) in buttons)
        {
            bool active = _idleStyle == st;
            btn.Background = active ? BrushIdleTabActiveBg : Brushes.Transparent;
            btn.BorderBrush = active ? BrushIdleTabActiveBorder : BrushIdleTabBorder;
            btn.Foreground = active ? BrushPureWhite : BrushMutedMid;
        }
    }

    private void OnIslandMouseEnter(object sender, MouseEventArgs e)
    {
        _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
        _collapseTimer.Stop();
        if (!_showcaseMode && !_isExpanded && !IsCurrentlyHidden())
        {
            // Smooth 70ms hover intent delay prevents accidental expand when brushing past the top edge.
            if (!_hoverExpandTimer.IsEnabled) _hoverExpandTimer.Start();
        }
    }

    private void OnIslandMouseLeave(object sender, MouseEventArgs e)
    {
        _hoverExpandTimer.Stop();
        if (!_showcaseMode && _isExpanded)
        {
            _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
            if (!_collapseTimer.IsEnabled) _collapseTimer.Start();
        }
    }

    private void OnMainCapsuleMouseDown(object sender, MouseButtonEventArgs e)
    {
        if (!_showcaseMode && !_isExpanded)
        {
            _hoverExpandTimer.Stop();
            _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
            SetExpanded(true);
        }
    }

    private bool _lastLiveScreenUi;
    private bool _lastLiveCameraUi;
    private bool _lastMutedUi;
    private string? _liveCameraError;

    private void RefreshLiveMediaUi()
    {
        bool liveScreen = _voice.IsLiveScreenEnabled && _voiceSnap.IsRunning;
        bool liveCam = _webcam.IsRunning;
        bool muted = _voiceSnap.IsRunning && _voice.IsMuted;
        _lastLiveScreenUi = liveScreen;
        _lastLiveCameraUi = liveCam;
        _lastMutedUi = muted;

        if (CompactMuteBtn is not null)
        {
            CompactMuteBtn.Background = muted ? BrushAmber : BrushGlassCompactBg;
            CompactMuteBtn.BorderBrush = muted ? BrushGlassMuteActiveBorder : BrushGlassCompactBorder;
            CompactMuteBtn.ToolTip = muted
                ? "Unmute microphone (Ctrl+Alt+M · Opal will listen again)"
                : "Mute microphone (Ctrl+Alt+M · Opal keeps working while you talk)";
            CompactMuteIconOn.Visibility = muted ? Visibility.Collapsed : Visibility.Visible;
            CompactMuteIconOff.Visibility = muted ? Visibility.Visible : Visibility.Collapsed;
        }

        if (ExpandedMuteBtn is not null)
        {
            ExpandedMuteBtn.Visibility = _voiceSnap.IsRunning ? Visibility.Visible : Visibility.Collapsed;
            ExpandedMuteBtn.Background = muted ? BrushAmber : BrushGlassExpMuteBg;
            ExpandedMuteBtn.BorderBrush = muted ? BrushGlassMuteActiveBorder : BrushGlassExpMuteBorder;
            ExpandedMuteBtn.Foreground = muted ? BrushObsidian : BrushPureWhite;
            ExpandedMuteIconOn.Visibility = muted ? Visibility.Collapsed : Visibility.Visible;
            ExpandedMuteIconOff.Visibility = muted ? Visibility.Visible : Visibility.Collapsed;
            ExpandedMuteLabel.Text = muted ? "Muted" : "Mute";
            ExpandedMuteBtn.ToolTip = muted
                ? "Unmute microphone (Ctrl+Alt+M · Opal will listen again)"
                : "Mute microphone (Ctrl+Alt+M · Opal keeps working while you talk)";
        }

        if (CompactLiveMediaDot is not null)
        {
            CompactLiveMediaDot.Visibility = (liveScreen || liveCam || muted) ? Visibility.Visible : Visibility.Collapsed;
            CompactLiveMediaDot.Fill = liveCam ? BrushRed : (muted ? BrushAmber : BrushSkyBlue);
        }

        if (BtnFlowDictation is not null)
        {
            bool flowOn = HasActiveFlow;
            bool isEdit = _flowSnap.IsEditMode || _flowSnap.Phase == FlowPhase.EditingListening;
            BtnFlowDictation.Background = flowOn ? BrushGlassFlowActiveBg : BrushGlassIdleBg;
            BtnFlowDictation.BorderBrush = flowOn ? BrushGlassFlowActiveBorder : BrushGlassIdleBorder;
            BtnFlowDictation.Foreground = flowOn ? BrushPureWhite : BrushMutedLight;
            FlowDictationDot.Visibility = flowOn ? Visibility.Visible : Visibility.Collapsed;
            FlowDictationDot.Fill = BrushSkyBlue;
            FlowDictationLabel.Text = _flowSnap.Phase switch
            {
                FlowPhase.EditingListening => "Flow Edit",
                FlowPhase.Listening => "Listening",
                FlowPhase.Processing => isEdit ? "Rewriting" : "Polishing",
                FlowPhase.Pasted => isEdit ? "Edited ✓" : "Pasted ✓",
                _ => "Flow"
            };
        }

        if (BtnLiveScreenStream is not null)
        {
            BtnLiveScreenStream.Background = liveScreen ? BrushSkyBlueBg : BrushGlassIdleBg;
            BtnLiveScreenStream.BorderBrush = liveScreen ? BrushSkyBlueBorder : BrushGlassIdleBorder;
            BtnLiveScreenStream.Foreground = liveScreen ? BrushPureWhite : BrushMutedLight;
            LiveScreenStreamDot.Visibility = liveScreen ? Visibility.Visible : Visibility.Collapsed;
            LiveScreenStreamDot.Fill = BrushSkyBlue;
            LiveScreenStreamLabel.Text = liveScreen ? "Live 1 FPS" : "Live Screen";
        }

        if (BtnLiveCameraStream is not null)
        {
            BtnLiveCameraStream.Background = liveCam ? BrushRedBg : BrushGlassIdleBg;
            BtnLiveCameraStream.BorderBrush = liveCam ? BrushRedBorder : BrushGlassIdleBorder;
            BtnLiveCameraStream.Foreground = liveCam ? BrushPureWhite : BrushMutedLight;
            LiveCameraStreamDot.Visibility = liveCam ? Visibility.Visible : Visibility.Collapsed;
            LiveCameraStreamLabel.Text = liveCam ? "Camera Live" : "Camera";
        }

        if (LiveCameraPreviewBorder is not null)
        {
            LiveCameraPreviewBorder.Visibility = liveCam ? Visibility.Visible : Visibility.Collapsed;
            if (liveCam)
            {
                LiveCameraNameText.Text = $"LIVE · 1 FPS · {_webcam.CameraName}";
            }
            else
            {
                LiveCameraImage.Source = null;
            }
        }
    }

    private async Task StopCameraCleanlyAsync()
    {
        _voice.SetLiveCamera(false);
        await _webcam.StopAsync().ConfigureAwait(false);
        if (Volatile.Read(ref _shutdownOnce) != 0) return;
        await Dispatcher.BeginInvoke(() =>
        {
            if (Volatile.Read(ref _shutdownOnce) != 0) return;
            LiveCameraImage.Source = null;
            _uiDirty = false;
            ApplyStateToUi();
            RecomputeTargets();
        });
    }

    private void RefreshPrivacyBadges()
    {
        if (CompactPrivacyBadge is null || HeaderPrivacyBadge is null) return;

        bool liveCam = _webcam.IsRunning;
        bool vScreen = _virtualScreen.IsVirtualMode;
        bool voiceRunning = _voiceSnap.IsRunning;
        bool liveScreen = _voice.IsLiveScreenEnabled && voiceRunning;

        if (liveCam)
        {
            CompactPrivacyDot.Fill = BrushRed;
            CompactPrivacyLabel.Text = "Cam";
            CompactPrivacyBadge.Visibility = Visibility.Visible;
            HeaderPrivacyDot.Fill = BrushRed;
            HeaderPrivacyLabel.Text = "Cam";
            HeaderPrivacyBadge.Visibility = Visibility.Visible;
        }
        else if (vScreen)
        {
            CompactPrivacyDot.Fill = BrushSkyBlue;
            CompactPrivacyLabel.Text = "VS";
            CompactPrivacyBadge.Visibility = Visibility.Visible;
            HeaderPrivacyDot.Fill = BrushSkyBlue;
            HeaderPrivacyLabel.Text = "Virtual";
            HeaderPrivacyBadge.Visibility = Visibility.Visible;
        }
        else if (voiceRunning)
        {
            var dotBrush = liveScreen ? BrushSkyBlue : BrushAmber;
            CompactPrivacyDot.Fill = dotBrush;
            CompactPrivacyLabel.Text = "Screen";
            CompactPrivacyBadge.Visibility = Visibility.Visible;
            HeaderPrivacyDot.Fill = dotBrush;
            HeaderPrivacyLabel.Text = "Screen";
            HeaderPrivacyBadge.Visibility = Visibility.Visible;
        }
        else
        {
            CompactPrivacyBadge.Visibility = Visibility.Collapsed;
            HeaderPrivacyBadge.Visibility = Visibility.Collapsed;
        }
    }

    private void RefreshBehaviorUi()
    {
        if (BtnToggleMouseFree is null || BtnToggleSilentReplies is null || BtnToggleAutoEscalate is null) return;

        bool mouseFree = _behaviorSettings.KeepMouseFree;
        BtnToggleMouseFree.Background = mouseFree ? BrushSkyBlueBg : BrushGlassIdleBg;
        BtnToggleMouseFree.BorderBrush = mouseFree ? BrushSkyBlueBorder : BrushGlassIdleBorder;
        BtnToggleMouseFree.Foreground = mouseFree ? BrushPureWhite : BrushMutedLight;

        bool silent = _behaviorSettings.SilentReplies;
        BtnToggleSilentReplies.Background = silent ? BrushSkyBlueBg : BrushGlassIdleBg;
        BtnToggleSilentReplies.BorderBrush = silent ? BrushSkyBlueBorder : BrushGlassIdleBorder;
        BtnToggleSilentReplies.Foreground = silent ? BrushPureWhite : BrushMutedLight;

        bool autoEsc = _behaviorSettings.AutoEscalateHardTasks;
        BtnToggleAutoEscalate.Background = autoEsc ? BrushSkyBlueBg : BrushGlassIdleBg;
        BtnToggleAutoEscalate.BorderBrush = autoEsc ? BrushSkyBlueBorder : BrushGlassIdleBorder;
        BtnToggleAutoEscalate.Foreground = autoEsc ? BrushPureWhite : BrushMutedLight;
    }

    private void OnConfirmPendingClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_voiceSnap.PendingReviewId is ulong id)
        {
            _voice.ConfirmPendingReview(id);
            SyncVoiceSnapshotFromUi();
            _uiDirty = false;
            ApplyStateToUi();
            RecomputeTargets();
        }
    }

    private void OnDenyPendingClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_voiceSnap.PendingReviewId is ulong id)
        {
            _voice.DenyPendingReview(id);
            SyncVoiceSnapshotFromUi();
            _uiDirty = false;
            ApplyStateToUi();
            RecomputeTargets();
        }
    }

    private void OnToggleMouseFreeClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetKeepMouseFree(!_behaviorSettings.KeepMouseFree);
    }

    private void OnToggleSilentRepliesClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetSilentReplies(!_behaviorSettings.SilentReplies);
    }

    private void OnToggleAutoEscalateClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetAutoEscalate(!_behaviorSettings.AutoEscalateHardTasks);
    }

    private void OnMuteToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode || !_voiceSnap.IsRunning) return;
        _voice.ToggleMute();
        SyncVoiceSnapshotFromUi();
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    private void OnFlowDictationToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        ToggleFlowDictation();
    }

    private void OnOpenFlowStudioClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        SetExpanded(false);
        OpenFlowStudio();
    }

    private void OnLiveScreenStreamToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        bool next = !(_voice.IsLiveScreenEnabled && _voiceSnap.IsRunning);
        _voice.SetLiveScreen(next);
        SyncVoiceSnapshotFromUi();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    private async void OnLiveCameraStreamToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode || Volatile.Read(ref _shutdownOnce) != 0) return;
        if (Interlocked.CompareExchange(ref _cameraToggling, 1, 0) != 0) return;

        try
        {
            if (_webcam.IsRunning)
            {
                _liveCameraError = null;
                await StopCameraCleanlyAsync();
                return;
            }

            _liveCameraError = null;
            LiveCameraStreamLabel.Text = "Starting...";
            bool ok = await _webcam.StartAsync();

            if (Volatile.Read(ref _shutdownOnce) != 0)
            {
                if (ok) await _webcam.StopAsync();
                return;
            }

            if (!ok)
            {
                _liveCameraError = _webcam.LastError ?? "Camera unavailable";
                _voice.SetLiveCamera(false);
            }
            else
            {
                _voice.SetLiveCamera(true);
                SyncVoiceSnapshotFromUi();
                if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
            }
        }
        catch (Exception ex)
        {
            _liveCameraError = string.IsNullOrWhiteSpace(ex.Message) ? "Camera unavailable" : ex.Message;
            _voice.SetLiveCamera(false);
        }
        finally
        {
            Interlocked.Exchange(ref _cameraToggling, 0);
            if (Volatile.Read(ref _shutdownOnce) == 0)
            {
                _uiDirty = false;
                ApplyStateToUi();
                RecomputeTargets();
            }
        }
    }

    private void OnVoiceToggleClick(object sender, RoutedEventArgs e) { e.Handled = true; if (!_showcaseMode) ForceToggleVoiceFromButton(); }

    public bool IsVirtualScreenMode => _virtualScreen.IsVirtualMode;

    public void SetVirtualScreenMode(bool enabled)
    {
        _virtualScreen.SetVirtualMode(enabled);
        RefreshWorkspaceModeUi();
    }

    public void ToggleVirtualScreenPreview()
    {
        if (_virtualScreenWin is null || !_virtualScreenWin.IsLoaded)
        {
            _virtualScreenWin = new VirtualScreenWindow(_virtualScreen);
            _virtualScreenWin.Closed += (_, _) => _virtualScreenWin = null;
        }
        if (_virtualScreenWin.IsVisible) _virtualScreenWin.Hide();
        else { _virtualScreenWin.Show(); _virtualScreenWin.Activate(); }
    }

    private void RefreshWorkspaceModeUi()
    {
        bool v = _virtualScreen.IsVirtualMode;
        if (BtnLiveScreenMode is not null && BtnVirtualScreenMode is not null)
        {
            BtnLiveScreenMode.Background = v ? Brushes.Transparent : BrushWhite;
            BtnLiveScreenMode.BorderBrush = v ? Brushes.Transparent : BrushLiveModeActiveBorder;
            BtnLiveScreenMode.Foreground = v ? BrushMutedLight : BrushObsidian;

            BtnVirtualScreenMode.Background = v ? BrushSkyBlueBg : Brushes.Transparent;
            BtnVirtualScreenMode.BorderBrush = v ? BrushSkyBlueBorder : Brushes.Transparent;
            BtnVirtualScreenMode.Foreground = v ? BrushPureWhite : BrushMutedLight;
            if (VScreenActiveDot is not null)
            {
                VScreenActiveDot.Fill = BrushSkyBlue;
                VScreenActiveDot.Visibility = v ? Visibility.Visible : Visibility.Collapsed;
            }
        }
        RefreshPrivacyBadges();
    }

    private void OnSelectLiveScreenClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetVirtualScreenMode(false);
    }

    private void OnSelectVirtualScreenClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetVirtualScreenMode(true);
    }

    private void OnPeekVirtualScreenClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        SetVirtualScreenMode(true);
        ToggleVirtualScreenPreview();
    }

    private void OnBringToScreenClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        BringVirtualScreenToMonitor();
    }

    private static string? ResolveVScreenDaemonScript()
    {
        string baseDir = AppContext.BaseDirectory;
        var dir = new DirectoryInfo(baseDir);
        for (int depth = 0; depth < 6 && dir is not null; depth++, dir = dir.Parent)
        {
            string candidate = Path.Combine(dir.FullName, "scripts", "opal_vscreen_daemon.py");
            if (File.Exists(candidate)) return candidate;
            string flatCandidate = Path.Combine(dir.FullName, "opal_vscreen_daemon.py");
            if (File.Exists(flatCandidate)) return flatCandidate;
        }

        string appDataCandidate = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Opal", "scripts", "opal_vscreen_daemon.py");
        return File.Exists(appDataCandidate) ? appDataCandidate : null;
    }

    private static string? ResolveRealPythonExe()
    {
        static bool IsUsablePython(string path) =>
            !string.IsNullOrWhiteSpace(path)
            && !path.Contains(@"\WindowsApps\", StringComparison.OrdinalIgnoreCase)
            && File.Exists(path);

        string? envPath = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrWhiteSpace(envPath))
        {
            foreach (string rawDir in envPath.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                string dir = rawDir.Trim().Trim('"');
                if (dir.Length == 0 || dir.Contains(@"\WindowsApps", StringComparison.OrdinalIgnoreCase)) continue;
                try
                {
                    string candidate = Path.Combine(dir, "python.exe");
                    if (IsUsablePython(candidate)) return candidate;
                }
                catch { }
            }
        }

        string localPrograms = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Python");
        if (Directory.Exists(localPrograms))
        {
            try
            {
                foreach (string sub in Directory.GetDirectories(localPrograms, "Python*").OrderByDescending(d => d, StringComparer.OrdinalIgnoreCase))
                {
                    string candidate = Path.Combine(sub, "python.exe");
                    if (IsUsablePython(candidate)) return candidate;
                }
            }
            catch { }
        }

        return null;
    }

    public void BringVirtualScreenToMonitor()
    {
        try
        {
            string? script = ResolveVScreenDaemonScript();
            string? pythonExe = ResolveRealPythonExe();
            if (script is null || pythonExe is null) return;

            string currentUrl = "https://opalbridge.ch";
            var (_, _, target, _) = _virtualScreen.ReadLatestFrame();
            if (!string.IsNullOrWhiteSpace(target)
                && Uri.TryCreate(target.Trim(), UriKind.Absolute, out var parsedUri)
                && (parsedUri.Scheme == Uri.UriSchemeHttp || parsedUri.Scheme == Uri.UriSchemeHttps))
            {
                currentUrl = parsedUri.AbsoluteUri;
            }

            var psi = new ProcessStartInfo
            {
                FileName = pythonExe,
                UseShellExecute = false,
                CreateNoWindow = true
            };
            psi.ArgumentList.Add(script);
            psi.ArgumentList.Add("login");
            psi.ArgumentList.Add("--url");
            psi.ArgumentList.Add(currentUrl);

            using var proc = Process.Start(psi);
        }
        catch { }
    }

    private void OnDismissClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        bool wasActivated = _allowTemporaryActivation;
        _manualHidden = true;
        _autoHideIdleHoverPeek = false;
        _fullscreenOverridePeek = false;
        _allowTemporaryActivation = false;
        Keyboard.ClearFocus();
        _isExpanded = false;
        _isExpandedVolatile = false;
        if (wasActivated) RestorePreviousForegroundWindow();
        _uiDirty = false;
        ApplyStateToUi();
        RecomputeTargets();
    }

    private void OnMediaPrevClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.PreviousAsync(); }
    private void OnMediaPlayPauseClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.TogglePlayPauseAsync(); }
    private void OnMediaNextClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.NextAsync(); }

    private void OnQuickCmdPreviewMouseDown(object sender, MouseButtonEventArgs e)
    {
        IntPtr fg = NativeMethods.GetForegroundWindow();
        if (fg != IntPtr.Zero && fg != _hwnd)
            _prevForegroundHwnd = fg;
        _allowTemporaryActivation = true;
        Activate();
        QuickCmdBox.Focus();
    }

    private void OnQuickCmdTextChanged(object sender, TextChangedEventArgs e) =>
        QuickCmdPlaceholder.Visibility = string.IsNullOrEmpty(QuickCmdBox.Text) ? Visibility.Visible : Visibility.Collapsed;

    private void OnQuickCmdKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            string cmd = QuickCmdBox.Text.Trim();
            QuickCmdBox.Clear();
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            RestorePreviousForegroundWindow();
            if (!string.IsNullOrEmpty(cmd))
            {
                _voice.SendTextCommand(cmd);
                SyncVoiceSnapshotFromUi();
                _uiDirty = false;
                ApplyStateToUi();
                RecomputeTargets();
            }
            e.Handled = true;
        }
        else if (e.Key == Key.Escape)
        {
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            RestorePreviousForegroundWindow();
            SetExpanded(false);
            e.Handled = true;
        }
    }

    // ==================== CLEAN DARK STUDIO DEMO-SCREEN 60 FPS SEQUENCE RENDERER ====================
    // Renders the ACTUAL real Opal.exe WPF Liquid Glass HUD + 60 FPS spring physics over a custom
    // dark studio wallpaper — ZERO touching the user's real screen, personal apps, or taskbar!
    public static void RenderDemoSequence(string outputDir, string wallpaperPath)
    {
        const int canvasW = 640;
        const int canvasH = 540;
        const double dpi = 192.0; // Crisp 2x Retina -> 1280x1080 output!

        var wpUri = new Uri(Path.GetFullPath(wallpaperPath));
        var wpSrc = new BitmapImage();
        wpSrc.BeginInit();
        wpSrc.UriSource = wpUri;
        wpSrc.CacheOption = BitmapCacheOption.OnLoad;
        wpSrc.EndInit();
        wpSrc.Freeze();

        var bgVisual = new DrawingVisual();
        using (var dc = bgVisual.RenderOpen())
        {
            double scale = Math.Max(canvasW / wpSrc.Width, canvasH / wpSrc.Height);
            double dw = wpSrc.Width * scale;
            double dh = wpSrc.Height * scale;
            dc.DrawImage(wpSrc, new Rect((canvasW - dw) * 0.5, (canvasH - dh) * 0.5, dw, dh));
        }
        var bgFull = new RenderTargetBitmap(canvasW, canvasH, 96, 96, PixelFormats.Pbgra32);
        bgFull.Render(bgVisual);
        bgFull.Freeze();

        var win = new MainWindow(showcaseMode: false, previewMode: true);
        try
        {
            win.Width = canvasW;
            win.Height = canvasH;
            win.MainBackdropImage.Width = canvasW;
            win.MainBackdropImage.Height = canvasH;
            win.MainBackdropImage.Source = bgFull;
            win.SplitBackdropImage.Width = canvasW;
            win.SplitBackdropImage.Height = canvasH;
            win.SplitBackdropImage.Source = bgFull;

            var art = CreateRichEditorialArtwork();
            var mediaLive = new MediaSnapshot(true, true, "Starboy", "The Weeknd · Daft Punk", "Spotify", art,
                Color.FromRgb(138, 206, 255), TimeSpan.FromSeconds(84), TimeSpan.FromSeconds(230), true, true);
            var agLive = new AntigravitySnapshot(
                AntigravityPhase.Working, "Headless Agent · Obsidian + Git", 3, 5,
                new[] { new AntigravityStep("Obsidian Vault Sync", "done"), new AntigravityStep("Deploy Build via MCP", "in_progress"), new AntigravityStep("Verify Live", "pending") },
                "Gemini 4 Live", DateTime.UtcNow);
            var voiceLive = new VoiceSnapshot(
                true, VoicePhase.Speaking,
                "\"Ask Claude & sync my vault notes\"",
                "Antigravity → Gemini 4 Live",
                "Delegated headlessly to Antigravity & Claude Code — 0 terminal tabs opened.");
            var voiceBridge = new VoiceSnapshot(
                true, VoicePhase.Agent,
                "Querying Obsidian & Git diff",
                "Antigravity · CREATE_NO_WINDOW",
                "");
            var voiceAmbient = new VoiceSnapshot(
                true, VoicePhase.Listening,
                "Ignoring room talk",
                "Ambient Shield active",
                "");
            var voiceInterrupt = new VoiceSnapshot(
                true, VoicePhase.Listening,
                "Interrupted · Listening",
                "Rear mouse button · 1-Tap",
                "");
            var voiceTakeover = new VoiceSnapshot(
                true, VoicePhase.Listening,
                "Stopped · Listening",
                "You took over · 10.7 ms",
                "");

            var rootGrid = (Grid)win.Content;
            var assembly = win.IslandAssembly;
            rootGrid.Children.Remove(assembly);
            assembly.Margin = new Thickness(0, 18, 0, 0);

            var host = new Grid { Width = canvasW, Height = canvasH };
            host.Children.Add(new System.Windows.Controls.Image { Source = bgFull, Width = canvasW, Height = canvasH, Stretch = Stretch.Fill });
            host.Children.Add(assembly);

            const int fps = 60;
            const int totalFrames = 780;
            for (int f = 0; f < totalFrames; f++)
            {
                double t = f / (double)fps;
                if (t < 1.2)
                {
                    win._media = MediaMonitor.Empty; win._ag = AntigravityMonitor.Empty;
                    win._voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
                    win._isExpanded = false;
                }
                else if (t < 2.6)
                {
                    win._media = mediaLive with { Position = TimeSpan.FromSeconds(84 + t) };
                    win._ag = AntigravityMonitor.Empty;
                    win._voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
                    win._isExpanded = false;
                }
                else if (t < 4.2)
                {
                    win._media = mediaLive with { Position = TimeSpan.FromSeconds(84 + t) };
                    win._ag = agLive;
                    win._voiceSnap = new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
                    win._isExpanded = false;
                }
                else if (t < 5.7)
                {
                    win._media = mediaLive with { Position = TimeSpan.FromSeconds(84 + t) };
                    win._ag = agLive;
                    win._voiceSnap = voiceBridge;
                    win._isExpanded = false;
                }
                else if (t < 7.1)
                {
                    win._media = MediaMonitor.Empty;
                    win._ag = AntigravityMonitor.Empty;
                    win._voiceSnap = voiceAmbient;
                    win._isExpanded = false;
                }
                else if (t < 8.4)
                {
                    win._media = MediaMonitor.Empty;
                    win._ag = AntigravityMonitor.Empty;
                    win._voiceSnap = voiceInterrupt;
                    win._isExpanded = false;
                }
                else if (t < 9.7)
                {
                    win._media = MediaMonitor.Empty;
                    win._ag = AntigravityMonitor.Empty;
                    win._voiceSnap = voiceTakeover;
                    win._isExpanded = false;
                }
                else
                {
                    win._media = mediaLive with { Position = TimeSpan.FromSeconds(84 + t) };
                    win._ag = agLive;
                    win._voiceSnap = voiceLive;
                    win._isExpanded = true;
                }

                win.HeaderClockText.Text = "22:30";
                win.ApplyStateToUi();
                win.RecomputeTargets();
                if (f == 0)
                {
                    win._widthSpring.Snap(win._widthSpring.Target);
                    win._heightSpring.Snap(win._heightSpring.Target);
                    win._radiusSpring.Snap(win._radiusSpring.Target);
                    win._slideYSpring.Snap(0);
                    win._opacitySpring.Snap(1);
                    win._splitSpring.Snap(0);
                    win._expandBlendSpring.Snap(0);
                }
                win.StepVisualFrame(1.0 / fps, t);

                double splitW = win.SplitCapsule.Visibility == Visibility.Visible ? win.SplitCapsule.Width : 0;
                double splitM = win.SplitCapsule.Visibility == Visibility.Visible ? win.SplitCapsule.Margin.Left : 0;
                double totalAssemblyW = win.MainCapsule.Width + (splitW > 0.5 ? splitW + splitM : 0.0);
                double mainLeft = (canvasW - totalAssemblyW) * 0.5;
                win.MainBackdropOffset.X = -mainLeft;
                win.MainBackdropOffset.Y = -18.0;
                if (splitW > 0.5)
                {
                    win.SplitBackdropOffset.X = -(mainLeft + win.MainCapsule.Width + splitM);
                    win.SplitBackdropOffset.Y = -18.0;
                }

                host.Measure(new Size(canvasW, canvasH));
                host.Arrange(new Rect(0, 0, canvasW, canvasH));
                host.UpdateLayout();

                var rtb = new RenderTargetBitmap((int)(canvasW * dpi / 96.0), (int)(canvasH * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
                rtb.Render(host);

                var enc = new JpegBitmapEncoder { QualityLevel = 95 };
                enc.Frames.Add(BitmapFrame.Create(rtb));
                using var fs = File.Create(Path.Combine(outputDir, $"d_{f:D5}.jpg"));
                enc.Save(fs);
            }
        }
        finally
        {
            win.ShutdownCleanly();
        }
    }

    // ==================== LIVE MORPH FPS BENCHMARK ====================
    public void StartMorphBenchmark(string outPath)
    {
        var frameDts = new List<double>(256);
        var sw = Stopwatch.StartNew();
        double lastMs = -1;
        int phase = 0;
        int cycles = 0;

        EventHandler? onRender = null;
        onRender = (_, _) =>
        {
            double nowMs = sw.Elapsed.TotalMilliseconds;
            if (lastMs >= 0 && IsMorphing())
            {
                frameDts.Add(nowMs - lastMs);
            }
            lastMs = nowMs;

            if (phase == 0 && nowMs > 250)
            {
                phase = 1;
                SetExpanded(true);
            }
            else if (phase == 1 && !IsMorphing())
            {
                phase = 2;
                SetExpanded(false);
            }
            else if (phase == 2 && !IsMorphing())
            {
                cycles++;
                if (cycles < 3) { phase = 1; SetExpanded(true); }
                else
                {
                    CompositionTarget.Rendering -= onRender;
                    frameDts.Sort();
                    double avg = frameDts.Count > 0 ? frameDts.Average() : 0;
                    double p50 = frameDts.Count > 0 ? frameDts[frameDts.Count / 2] : 0;
                    double p95 = frameDts.Count > 0 ? frameDts[(int)(frameDts.Count * 0.95)] : 0;
                    double max = frameDts.Count > 0 ? frameDts[^1] : 0;
                    double fps = avg > 0.001 ? 1000.0 / avg : 0;
                    int tier = RenderCapability.Tier >> 16;
                    var dpi = VisualTreeHelper.GetDpi(this);
                    File.WriteAllText(outPath,
                        $"Tier={tier} DPI={dpi.PixelsPerInchX:F0} Win={Width}x{Height} MorphFrames={frameDts.Count} AvgDt={avg:F2}ms P50={p50:F2}ms P95={p95:F2}ms Max={max:F2}ms EffectiveFPS={fps:F1}\n");
                    ShutdownCleanly();
                    Close();
                    System.Windows.Application.Current.Shutdown(0);
                }
            }
        };
        CompositionTarget.Rendering += onRender;
    }

    // ==================== VISUAL QA RENDERER OVER REAL WALLPAPER ====================
    public static void RenderVisualQaSnapshots(string outputDir)
    {
        using var sampler = new LiquidBackdropSampler();
        var (rcMon, _, _, _, dpiX, dpiY) = GetPrimaryMonitorGeometry();
        int left = rcMon.Left + (rcMon.Width - 484) / 2;
        var (sharpWallpaper, _) = sampler.CaptureBackdrop(
            IntPtr.Zero, left, rcMon.Top, 484, 590,
            wallpaperOnly: true, monitorWidth: rcMon.Width, monitorHeight: rcMon.Height,
            dpiX: dpiX, dpiY: dpiY, preBlur: false, monitorLeft: rcMon.Left, monitorTop: rcMon.Top);
        var (glassBackdrop, _) = sampler.CaptureBackdrop(
            IntPtr.Zero, left, rcMon.Top, 484, 590,
            wallpaperOnly: true, monitorWidth: rcMon.Width, monitorHeight: rcMon.Height,
            dpiX: dpiX, dpiY: dpiY, preBlur: true, monitorLeft: rcMon.Left, monitorTop: rcMon.Top);
        var art = CreateRichEditorialArtwork();

        RenderOneQa(outputDir, "00_opal_compact_idle.png", sharpWallpaper, glassBackdrop, expanded: false, split: false, art, idleOnly: true);
        RenderOneQa(outputDir, "01_opal_dual_split.png", sharpWallpaper, glassBackdrop, expanded: false, split: true, art, idleOnly: false);
        RenderOneQa(outputDir, "02_opal_expanded_liquid_glass.png", sharpWallpaper, glassBackdrop, expanded: true, split: false, art, idleOnly: false);
    }

    private static void RenderOneQa(string outputDir, string fileName, BitmapSource? sharpWallpaper, BitmapSource? glassBackdrop, bool expanded, bool split, BitmapSource art, bool idleOnly = false)
    {
        var win = new MainWindow(showcaseMode: false, previewMode: true);
        try
        {
            win.MainBackdropImage.Source = glassBackdrop;
            win.SplitBackdropImage.Source = glassBackdrop;
            win._media = idleOnly
                ? MediaMonitor.Empty
                : new MediaSnapshot(true, true, "Midnight City", "M83 · Hurry Up, We're Dreaming", "Spotify", art, Color.FromRgb(236, 238, 242), TimeSpan.FromSeconds(84), TimeSpan.FromSeconds(243), true, true);
            win._ag = idleOnly
                ? AntigravityMonitor.Empty
                : new AntigravitySnapshot(AntigravityPhase.Working, "Liquid Glass Shader · 60 FPS", 3, 5,
                    new[] { new AntigravityStep("Optical Refraction", "done"), new AntigravityStep("Dual-Island Split", "in_progress") }, "Gemini 4 Live", DateTime.UtcNow);
            win._voiceSnap = expanded
                ? new VoiceSnapshot(true, VoicePhase.Speaking, "\"Ask Claude & sync my vault notes\"", "Antigravity → Gemini 4 Live", "Delegated headlessly to Antigravity & Claude Code — 0 terminal tabs opened.")
                : new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
            win._isExpanded = expanded;
            win.UpdateClockTexts();
            win.ApplyStateToUi();
            win.RecomputeTargets();

            win._widthSpring.Snap(win._widthSpring.Target);
            win._heightSpring.Snap(win._heightSpring.Target);
            win._radiusSpring.Snap(win._radiusSpring.Target);
            win._slideYSpring.Snap(0);
            win._opacitySpring.Snap(1);
            win._splitSpring.Snap(split ? 1.0 : 0.0);
            win._expandBlendSpring.Snap(expanded ? 1.0 : 0.0);
            win.StepVisualFrame(0.016, 1.4);

            double canvasW = 484;
            double canvasH = expanded ? Math.Ceiling(win._heightSpring.Target + 54.0) : 112.0;

            var host = new Grid { Width = canvasW, Height = canvasH };
            if (sharpWallpaper is not null)
            {
                host.Children.Add(new System.Windows.Controls.Image { Source = sharpWallpaper, Width = 484, Height = 590, Stretch = Stretch.Fill, VerticalAlignment = VerticalAlignment.Top });
            }

            var rootGrid = (Grid)win.Content;
            var assembly = win.IslandAssembly;
            rootGrid.Children.Remove(assembly);
            assembly.Margin = new Thickness(0, 14, 0, 0);
            host.Children.Add(assembly);

            host.Measure(new Size(canvasW, canvasH));
            host.Arrange(new Rect(0, 0, canvasW, canvasH));
            host.UpdateLayout();

            const double dpi = 192.0;
            var rtb = new RenderTargetBitmap((int)(canvasW * dpi / 96.0), (int)(canvasH * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
            rtb.Render(host);

            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(rtb));
            using var fs = File.Create(Path.Combine(outputDir, fileName));
            enc.Save(fs);
        }
        finally
        {
            win.ShutdownCleanly();
        }
    }

    // ==================== 1:1 TRANSPARENT RETINA FILM ASSETS EXPORTER ====================
    public static void RenderFilmAssets(string outputDir)
    {
        Directory.CreateDirectory(outputDir);
        var art = CreateRichEditorialArtwork();

        RenderTransparentOpalState(outputDir, "opal_compact_idle.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_compact_flow_listening.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Listening, "Flow · Local Whisper", "100% Offline", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_compact_flow_pasted.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Pasted, "Pasted · Local Whisper", "100% Offline", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_compact_voice_form.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Executing, "Filling expense form", "DeskDive Rust Control", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_compact_voice_files.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Executing, "Organizing Downloads", "DeskDive Rust Control", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_compact_voice_guide.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Speaking, "Live App Guide", "Gemini 4 Live", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        RenderTransparentOpalState(outputDir, "opal_expanded_real.png",
            new MediaSnapshot(true, true, "Midnight City", "M83 · Hurry Up, We're Dreaming", "Spotify", art,
                Color.FromRgb(236, 238, 242), TimeSpan.FromSeconds(84), TimeSpan.FromSeconds(243), true, true),
            new AntigravitySnapshot(AntigravityPhase.Working, "Liquid Glass Shader · 60 FPS", 3, 5,
                new[] { new AntigravityStep("Optical Refraction", "done"), new AntigravityStep("Dual-Island Split", "in_progress") },
                "Gemini 4 Live", DateTime.UtcNow),
            new VoiceSnapshot(true, VoicePhase.Speaking, "\"Ask Claude & sync my vault notes\"",
                "Antigravity → Gemini 4 Live", "Delegated headlessly to Antigravity & Claude Code — 0 terminal tabs opened."),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: true);

        try
        {
            using var dummyFlow = new FlowDictationService();
            var studio = new FlowSettingsWindow(dummyFlow);
            var root = (FrameworkElement)studio.Content;
            root.Width = 720;
            root.Height = 860;
            var padHost = new Grid { Width = 768, Height = 908, Background = Brushes.Transparent };
            studio.Content = null;
            root.HorizontalAlignment = System.Windows.HorizontalAlignment.Center;
            root.VerticalAlignment = System.Windows.VerticalAlignment.Center;
            padHost.Children.Add(root);
            padHost.Measure(new Size(768, 908));
            padHost.Arrange(new Rect(0, 0, 768, 908));
            padHost.UpdateLayout();
            const double sdpi = 192.0;
            var srtb = new RenderTargetBitmap((int)(768 * sdpi / 96.0), (int)(908 * sdpi / 96.0), sdpi, sdpi, PixelFormats.Pbgra32);
            srtb.Render(padHost);
            var senc = new PngBitmapEncoder();
            senc.Frames.Add(BitmapFrame.Create(srtb));
            using var sfs = File.Create(Path.Combine(outputDir, "opal_flow_studio_real.png"));
            senc.Save(sfs);
        }
        catch { }

        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian.png"), accent: "Pure", badgeText: null);
        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian_clicking.png"), accent: "Pure", badgeText: "Opal · Clicking");
        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian_working.png"), accent: "Pure", badgeText: "Opal");
    }

    private static void RenderTransparentOpalState(
        string outputDir, string fileName,
        MediaSnapshot media, AntigravitySnapshot ag, VoiceSnapshot voice, FlowSnapshot flow,
        bool expanded)
    {
        var win = new MainWindow(showcaseMode: false, previewMode: true);
        try
        {
            win.MainBackdropImage.Source = null;
            win.SplitBackdropImage.Source = null;
            win._media = media;
            win._ag = ag;
            win._voiceSnap = voice;
            win._flowSnap = flow;
            win._isExpanded = expanded;
            win.UpdateClockTexts();
            win.ApplyStateToUi();
            win.RecomputeTargets();

            win._widthSpring.Snap(win._widthSpring.Target);
            win._heightSpring.Snap(win._heightSpring.Target);
            win._radiusSpring.Snap(win._radiusSpring.Target);
            win._slideYSpring.Snap(0);
            win._opacitySpring.Snap(1);
            win._splitSpring.Snap(0);
            win._expandBlendSpring.Snap(expanded ? 1.0 : 0.0);
            win.StepVisualFrame(0.016, 1.4);

            double canvasW = 484;
            double canvasH = expanded ? Math.Ceiling(win._heightSpring.Target + 64.0) : 92.0;

            var host = new Grid { Width = canvasW, Height = canvasH, Background = Brushes.Transparent };
            var rootGrid = (Grid)win.Content;
            var assembly = win.IslandAssembly;
            rootGrid.Children.Remove(assembly);
            assembly.Margin = new Thickness(0, 14, 0, 0);
            host.Children.Add(assembly);

            host.Measure(new Size(canvasW, canvasH));
            host.Arrange(new Rect(0, 0, canvasW, canvasH));
            host.UpdateLayout();

            const double dpi = 192.0;
            var rtb = new RenderTargetBitmap((int)(canvasW * dpi / 96.0), (int)(canvasH * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
            rtb.Render(host);

            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(rtb));
            using var fs = File.Create(Path.Combine(outputDir, fileName));
            enc.Save(fs);
        }
        finally
        {
            win.ShutdownCleanly();
        }
    }

    private static BitmapSource CreateRichEditorialArtwork()
    {
        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.DrawRectangle(new SolidColorBrush(Color.FromRgb(8, 9, 12)), null, new Rect(0, 0, 192, 192));
            var discFill = new LinearGradientBrush(Color.FromRgb(30, 32, 38), Color.FromRgb(10, 11, 15), new Point(0, 0), new Point(1, 1));
            dc.DrawEllipse(discFill, new System.Windows.Media.Pen(new SolidColorBrush(Color.FromArgb(190, 240, 242, 245)), 2.0), new Point(96, 96), 72, 72);
            var groovePen = new System.Windows.Media.Pen(new SolidColorBrush(Color.FromArgb(52, 255, 255, 255)), 1.0);
            foreach (double r in new[] { 60.0, 50.0, 40.0 })
                dc.DrawEllipse(null, groovePen, new Point(96, 96), r, r);
            var labelFill = new LinearGradientBrush(Color.FromRgb(235, 237, 240), Color.FromRgb(152, 156, 166), new Point(0, 0), new Point(1, 1));
            dc.DrawEllipse(labelFill, new System.Windows.Media.Pen(new SolidColorBrush(Color.FromArgb(220, 255, 255, 255)), 1.5), new Point(96, 96), 24, 24);
            dc.DrawEllipse(new SolidColorBrush(Color.FromRgb(8, 9, 12)), null, new Point(96, 96), 7, 7);
        }
        var rtb = new RenderTargetBitmap(192, 192, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }
}
