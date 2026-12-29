using System.Diagnostics;
using System.IO;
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
    private const int HotkeyToggleIsland = 0x5201;  // Default: Ctrl + Shift + Space
    private const int HotkeyToggleVoice = 0x5202;   // Default: Ctrl + Alt + Space
    private const int HotkeyToggleFlow = 0x5203;    // Default: Ctrl + Shift + D
    private const int HotkeyToggleCursor = 0x5204;  // Default: Ctrl + Alt + C
    private const int HotkeyToggleVScreen = 0x5205; // Default: Ctrl + Alt + V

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
    private readonly LiquidBackdropSampler _backdropSampler = new();
    private MouseButtonHook? _mouseHook;

    private readonly DispatcherTimer _localTimer;
    private readonly DispatcherTimer _hoverExpandTimer;
    private readonly DispatcherTimer _collapseTimer;
    private readonly DispatcherTimer _subAnimTimer;
    private readonly Stopwatch _animClock = Stopwatch.StartNew();
    private CancellationTokenSource? _mediaLoopCts;
    private bool _renderLoopActive;

    private IntPtr _hwnd;
    private HwndSource? _hwndSource;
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
    private string _lastClockText = string.Empty;
    private string _lastMorphKey = string.Empty;
    private bool _uiDirty = true;

    private MediaSnapshot _media = MediaMonitor.Empty;
    private AntigravitySnapshot _ag = AntigravityMonitor.Empty;
    private VoiceSnapshot _voiceSnap = new(false, VoicePhase.Stopped, "Opal ready", "Gemini 4 Live · DeskDive Core (@lymvista)", "");
    private FlowSnapshot _flowSnap = new(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Speak into any Windows app", "", "");

    private bool _isExpanded;
    private bool _manualHidden;
    private volatile bool _fullscreenHidden;
    private bool _fullscreenOverridePeek;
    private bool _allowTemporaryActivation;
    private bool _previewMode;
    private readonly bool _showcaseMode;
    private BitmapSource? _showcaseArt;
    private int _agPollCounter;
    private int _backdropBusy;
    private volatile bool _autoHideOnFullscreen = true;
    private volatile bool _rearSideButtonForVoice = true;
    private volatile bool _forwardSideButtonForFlow = !IsStandaloneVoiceFlowRunning();
    private IdlePillStyle _idleStyle = LoadPersistedIdleStyle();

    private static bool IsStandaloneVoiceFlowRunning()
    {
        try { return Process.GetProcessesByName("MXVoiceFlow").Length > 0; }
        catch { return false; }
    }
    private bool _autoHideIdleHoverPeek;
    private string _lastIdleVitalsText = string.Empty;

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
        try
        {
            string? dir = Path.GetDirectoryName(HudPrefsPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            File.WriteAllText(HudPrefsPath, $"{{\"idle_style\":\"{style}\"}}");
        }
        catch { }
    }

    public IdlePillStyle IdleStyle => _idleStyle;

    public void SetIdleStyle(IdlePillStyle style)
    {
        _idleStyle = style;
        _autoHideIdleHoverPeek = false;
        SavePersistedIdleStyle(style);
        ApplyStateToUi();
        RecomputeTargets();
    }

    private static readonly SolidColorBrush BrushGreen = Freeze(Color.FromRgb(48, 209, 88));
    private static readonly SolidColorBrush BrushCyan = Freeze(Color.FromRgb(56, 189, 248));
    private static readonly SolidColorBrush BrushCyanSoft = Freeze(Color.FromRgb(125, 211, 252));
    private static readonly SolidColorBrush BrushPurple = Freeze(Color.FromRgb(167, 139, 250));
    private static readonly SolidColorBrush BrushPurpleSoft = Freeze(Color.FromRgb(196, 181, 253));
    private static readonly SolidColorBrush BrushAmber = Freeze(Color.FromArgb(230, 255, 159, 10));
    private static readonly SolidColorBrush BrushRed = Freeze(Color.FromArgb(224, 255, 69, 58));
    private static readonly SolidColorBrush BrushWhite = Freeze(Color.FromArgb(238, 255, 255, 255));
    private static readonly SolidColorBrush BrushPureWhite = Freeze(Color.FromRgb(255, 255, 255));
    private static readonly SolidColorBrush BrushObsidian = Freeze(Color.FromRgb(10, 12, 18));
    private static readonly SolidColorBrush BrushMutedLight = Freeze(Color.FromArgb(215, 255, 255, 255));
    private static readonly SolidColorBrush BrushMutedMid = Freeze(Color.FromArgb(185, 255, 255, 255));

    private static SolidColorBrush Freeze(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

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
    private SpringValue _opacitySpring = new(1);
    private SpringValue _splitSpring = new(0);
    private SpringValue _expandBlendSpring = new(0);

    public MainWindow(bool showcaseMode = false)
    {
        _showcaseMode = showcaseMode;
        InitializeComponent();

        _localTimer = new DispatcherTimer(DispatcherPriority.Normal) { Interval = TimeSpan.FromMilliseconds(_showcaseMode ? 50 : 220) };
        _localTimer.Tick += OnLocalTick;

        _webcam.PreviewFrameReady += bmp =>
        {
            Dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
            {
                if (_webcam.IsRunning) LiveCameraImage.Source = bmp;
            });
        };
        _webcam.StreamJpegReady += b64 => _voice.SendCameraFrame(b64);

        _flow.StateChanged += snap =>
        {
            Dispatcher.BeginInvoke(DispatcherPriority.Send, () =>
            {
                _flowSnap = snap;
                if (snap.Phase != FlowPhase.Idle)
                {
                    _manualHidden = false;
                    EnsureTopmostNoActivate();
                }
                ApplyStateToUi();
                RecomputeTargets();
            });
        };

        _hoverExpandTimer = new DispatcherTimer(DispatcherPriority.Send) { Interval = TimeSpan.FromMilliseconds(12) };
        _hoverExpandTimer.Tick += (_, _) =>
        {
            _hoverExpandTimer.Stop();
            if (!_showcaseMode && IsRealCursorOverIsland(padPx: 6) && !IsCurrentlyHidden())
            {
                _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
                SetExpanded(true);
            }
        };

        _collapseTimer = new DispatcherTimer(DispatcherPriority.Send) { Interval = TimeSpan.FromMilliseconds(16) };
        _collapseTimer.Tick += (_, _) =>
        {
            if (_showcaseMode || !_isExpanded) { _collapseTimer.Stop(); return; }
            double nowSec = _animClock.Elapsed.TotalSeconds;
            if (IsRealCursorOverIsland(padPx: 2))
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
            if (!_allowTemporaryActivation && _forceExpandedUntilSec <= nowSec && (nowSec - _lastCursorInsideSec) >= 0.020)
            {
                _collapseTimer.Stop();
                SetExpanded(false);
            }
        };

        _subAnimTimer = new DispatcherTimer(DispatcherPriority.Render) { Interval = TimeSpan.FromMilliseconds(33) };
        _subAnimTimer.Tick += (_, _) =>
        {
            if (_renderLoopActive || _previewMode) return;
            if (!NeedsContinuousSubAnim()) { _subAnimTimer.Stop(); return; }
            double t = _animClock.Elapsed.TotalSeconds;
            _lastSubAnimSec = t;
            AnimateEqualizer(t);
            AnimateVoiceWave(t);
            AnimateAntigravityRings(t);
        };

        SourceInitialized += OnSourceInitialized;
        Loaded += OnLoaded;
        Deactivated += OnWindowDeactivated;
        DpiChanged += (_, _) => Dispatcher.BeginInvoke(() => { PositionTopCenter(); RefreshLiquidBackdrop(true); });
        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        if (_previewMode) return;

        _hwnd = new WindowInteropHelper(this).Handle;
        _hwndSource = HwndSource.FromHwnd(_hwnd);
        _hwndSource?.AddHook(WndProc);

        IntPtr exStylePtr = NativeMethods.GetWindowLongPtrSafe(_hwnd, NativeMethods.GWL_EXSTYLE);
        long exStyle = exStylePtr.ToInt64() | NativeMethods.WS_EX_TOOLWINDOW | NativeMethods.WS_EX_NOACTIVATE | NativeMethods.WS_EX_TOPMOST;
        NativeMethods.SetWindowLongPtrSafe(_hwnd, NativeMethods.GWL_EXSTYLE, new IntPtr(exStyle));

        if (!_showcaseMode)
        {
            RegisterConfiguredHotkeys();

            _mouseHook = new MouseButtonHook(
                Dispatcher,
                shouldIntercept: () => RearSideButtonForVoice && !(AutoHideOnFullscreen && _fullscreenHidden),
                onRearSideButtonTap: ToggleVoiceFromHotkey,
                shouldInterceptForwardForFlow: () => ForwardSideButtonForFlow && !(AutoHideOnFullscreen && _fullscreenHidden) && !IsStandaloneVoiceFlowRunning(),
                onForwardFlowDown: () => _flow.OnHybridButtonDown(),
                onForwardFlowUp: () => _flow.OnHybridButtonUp(),
                isFlowRecording: () => _flow.IsRecording,
                onEscapeCancelFlow: () => _flow.Cancel(),
                bindings: _inputBindings);
            _mouseHook.Install();
        }
    }

    private void RegisterConfiguredHotkeys()
    {
        if (_hwnd == IntPtr.Zero || _showcaseMode) return;
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleIsland);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVoice);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleFlow);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleCursor);
        NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVScreen);

        if (OpalInputBindings.TryParseHotkey(_inputBindings.ToggleIslandHotkey, out uint m1, out uint vk1))
            NativeMethods.RegisterHotKey(_hwnd, HotkeyToggleIsland, m1, vk1);
        if (OpalInputBindings.TryParseHotkey(_inputBindings.ToggleVoiceHotkey, out uint m2, out uint vk2))
            NativeMethods.RegisterHotKey(_hwnd, HotkeyToggleVoice, m2, vk2);
        if (OpalInputBindings.TryParseHotkey(_inputBindings.ToggleFlowHotkey, out uint m3, out uint vk3))
            NativeMethods.RegisterHotKey(_hwnd, HotkeyToggleFlow, m3, vk3);
        if (OpalInputBindings.TryParseHotkey(_inputBindings.ToggleCursorHotkey, out uint m4, out uint vk4))
            NativeMethods.RegisterHotKey(_hwnd, HotkeyToggleCursor, m4, vk4);
        if (OpalInputBindings.TryParseHotkey(_inputBindings.ToggleVirtualScreenHotkey, out uint m5, out uint vk5))
            NativeMethods.RegisterHotKey(_hwnd, HotkeyToggleVScreen, m5, vk5);
    }

    public OpalInputBindings CurrentInputBindings => _inputBindings;
    public MouseButtonHook? InputMouseHook => _mouseHook;

    public void ApplyInputBindings(OpalInputBindings updated)
    {
        _inputBindings = updated;
        _inputBindings.Save();
        RegisterConfiguredHotkeys();
        _mouseHook?.UpdateBindings(_inputBindings);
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
            StartBackgroundMediaLoop();
        }

        OnLocalTick(null, EventArgs.Empty);
    }

    private void RefreshLiquidBackdrop(bool force = false)
    {
        double now = _animClock.Elapsed.TotalSeconds;
        // Never trigger PrintWindow during an active morph animation (prevents mid-animation DWM stalls!)
        if (!force && (IsMorphing() || (now - _lastBackdropSec) < 1.80)) return;
        if (Interlocked.Exchange(ref _backdropBusy, 1) != 0) return;
        _lastBackdropSec = now;

        IntPtr hwnd = _hwnd;
        var dpi = VisualTreeHelper.GetDpi(this);
        double scaleX = dpi.DpiScaleX > 0.1 ? dpi.DpiScaleX : 1.0;
        double scaleY = dpi.DpiScaleY > 0.1 ? dpi.DpiScaleY : 1.0;
        int winLeft = (int)Math.Round(Left * scaleX);
        int winTop = (int)Math.Round(Top * scaleY);
        int winW = Math.Max(32, (int)Math.Round(Width * scaleX));
        int winH = Math.Max(32, (int)Math.Round(Height * scaleY));
        int monW = Math.Max(1, (int)Math.Round(SystemParameters.PrimaryScreenWidth * scaleX));
        int monH = Math.Max(1, (int)Math.Round(SystemParameters.PrimaryScreenHeight * scaleY));
        double dpiX = dpi.PixelsPerInchX;
        double dpiY = dpi.PixelsPerInchY;

        _ = Task.Run(() =>
        {
            try
            {
                var (backdrop, lum) = _backdropSampler.CaptureBackdrop(
                    hwnd, winLeft, winTop, winW, winH,
                    wallpaperOnly: false, monitorWidth: monW, monitorHeight: monH,
                    dpiX: dpiX, dpiY: dpiY, preBlur: true);
                _ = Dispatcher.BeginInvoke(() =>
                {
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

    private void SyncBackdropOffsets(double capsuleW, double splitW, double splitMargin)
    {
        double totalAssemblyW = capsuleW + (splitW > 0.5 ? splitW + splitMargin : 0.0);
        double mainLeftInWin = (Width - totalAssemblyW) * 0.5;
        double topInWin = 10.0 + IslandSlideTransform.Y;

        MainBackdropOffset.X = -mainLeftInWin;
        MainBackdropOffset.Y = -topInWin;

        if (splitW > 0.5)
        {
            double splitLeftInWin = mainLeftInWin + capsuleW + splitMargin;
            SplitBackdropOffset.X = -splitLeftInWin;
            SplitBackdropOffset.Y = -topInWin;
        }
    }

    private void StartBackgroundMediaLoop()
    {
        _mediaLoopCts?.Cancel();
        _mediaLoopCts = new CancellationTokenSource();
        var ct = _mediaLoopCts.Token;

        // 1. Media Session monitor loop (background thread)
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
                            if (!Equals(_media, snap))
                            {
                                _media = snap;
                                _uiDirty = true;
                                ApplyStateToUi();
                                RecomputeTargets();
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
                            if (!Equals(_ag, snap))
                            {
                                _ag = snap;
                                _uiDirty = true;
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

        // 3. Opal voice bridge + local inbox watcher loop (background thread — ZERO File I/O on WPF UI thread!)
        _ = Task.Run(async () =>
        {
            VoiceSnapshot? lastVoice = null;
            while (!ct.IsCancellationRequested)
            {
                try
                {
                    var newVoice = _voice.Poll();
                    string[]? inboxLines = null;
                    if (File.Exists(InboxPath))
                    {
                        try
                        {
                            inboxLines = File.ReadAllLines(InboxPath);
                            File.Delete(InboxPath);
                        }
                        catch { inboxLines = null; }
                    }

                    bool voiceChanged = lastVoice is null || !Equals(lastVoice, newVoice);
                    if (voiceChanged || (inboxLines is not null && inboxLines.Length > 0))
                    {
                        lastVoice = newVoice;
                        var linesCopy = inboxLines;
                        _ = Dispatcher.BeginInvoke(() =>
                        {
                            bool dirty = false;
                            if (!Equals(_voiceSnap, newVoice))
                            {
                                _voiceSnap = newVoice;
                                dirty = true;
                            }
                            if (!_voiceSnap.IsRunning && _webcam.IsRunning)
                            {
                                _ = StopCameraCleanlyAsync();
                            }
                            if (linesCopy is not null && linesCopy.Length > 0)
                            {
                                ApplyCommandInboxLines(linesCopy, _animClock.Elapsed.TotalSeconds);
                                dirty = true;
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
                            if (!fsNow) _fullscreenOverridePeek = false;
                            else if (!_fullscreenOverridePeek) SetExpanded(false);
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

        // 5. Ultra-lean working-set RAM trimmer (keeps Opal.exe footprint minimal at idle without UI stalls)
        _ = Task.Run(async () =>
        {
            try { await Task.Delay(3200, ct).ConfigureAwait(false); }
            catch (OperationCanceledException) { return; }
            NativeMethods.TrimProcessMemory();

            while (!ct.IsCancellationRequested)
            {
                try { await Task.Delay(25000, ct).ConfigureAwait(false); }
                catch (OperationCanceledException) { break; }

                if (!_isExpanded && _flowSnap.Phase == FlowPhase.Idle && !_voiceSnap.IsRunning)
                {
                    NativeMethods.TrimProcessMemory();
                }
            }
        }, ct);
    }

    private void OnWindowDeactivated(object? sender, EventArgs e)
    {
        if (_allowTemporaryActivation)
        {
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            if (!IsRealCursorOverIsland(padPx: 12)) SetExpanded(false);
        }
    }

    private void OnDisplaySettingsChanged(object? sender, EventArgs e) => Dispatcher.BeginInvoke(() => { PositionTopCenter(); RefreshLiquidBackdrop(true); });

    private void PositionTopCenter()
    {
        double screenWidth = SystemParameters.PrimaryScreenWidth;
        Left = Math.Round((screenWidth - Width) / 2.0);
        Top = Math.Max(0.0, Math.Round(SystemParameters.WorkArea.Top));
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
            int id = wParam.ToInt32();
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
        }
        return IntPtr.Zero;
    }

    public void ToggleManualVisibility()
    {
        if (IsCurrentlyHidden())
        {
            _manualHidden = false;
            if (_fullscreenHidden) _fullscreenOverridePeek = true;
            EnsureTopmostNoActivate();
        }
        else
        {
            _manualHidden = true;
            _fullscreenOverridePeek = false;
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            _isExpanded = false;
        }
        ApplyStateToUi();
        RecomputeTargets();
    }

    public void ToggleVoiceFromHotkey()
    {
        _voice.InterruptOrToggle();
        _voiceSnap = _voice.Poll();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        ApplyStateToUi();
        RecomputeTargets();
    }

    public void ForceToggleVoiceFromButton()
    {
        _voice.Toggle();
        _voiceSnap = _voice.Poll();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        else { _ = StopCameraCleanlyAsync(); }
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
        if (_renderLoopActive)
        {
            CompositionTarget.Rendering -= OnRenderFrame;
            _renderLoopActive = false;
        }
        _localTimer.Stop();
        _hoverExpandTimer.Stop();
        _collapseTimer.Stop();
        _subAnimTimer.Stop();
        _mediaLoopCts?.Cancel();
        SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;

        if (_hwnd != IntPtr.Zero && !_showcaseMode)
        {
            NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleIsland);
            NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVoice);
            NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleFlow);
            NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleCursor);
            NativeMethods.UnregisterHotKey(_hwnd, HotkeyToggleVScreen);
        }
        _hwndSource?.RemoveHook(WndProc);
        _mouseHook?.Dispose(); _mouseHook = null;
        _agMonitor.Dispose();
        _webcam.Dispose();
        _flow.Dispose();
        _voice.Dispose();
        _flowStudioWin?.Close();
        _spotlightOverlay?.ShutdownCleanly();
        _spotlightOverlay = null;
        _cursorOverlay?.ShutdownCleanly();
        _cursorOverlay = null;
        _virtualScreenWin?.Close();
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

    // ==================== LOCAL COMMAND INBOX ====================
    // Lets local tools (Antigravity, scripts, CLI agents) prompt Opal without opening any window:
    // write a line into %LOCALAPPDATA%\Opal\inbox.txt. Lines: plain text = task, !start, !stop, !expand <sec>, !collapse.
    private double _forceExpandedUntilSec = -1;
    private static readonly string InboxPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "inbox.txt");

    private void ApplyCommandInboxLines(string[] lines, double nowSec)
    {
        try
        {
            foreach (var raw in lines)
            {
                string cmd = OpalSecurity.SanitizeInboxLine(raw);
                if (cmd.Length == 0) continue;
                if (cmd.Equals("!start", StringComparison.OrdinalIgnoreCase)) { _voice.Start(); _manualHidden = false; }
                else if (cmd.Equals("!stop", StringComparison.OrdinalIgnoreCase)) { _voice.Stop(); }
                else if (cmd.Equals("!flow", StringComparison.OrdinalIgnoreCase)) { ToggleFlowDictation(); }
                else if (cmd.Equals("!mute", StringComparison.OrdinalIgnoreCase)) { _voice.SetMuted(true); }
                else if (cmd.Equals("!unmute", StringComparison.OrdinalIgnoreCase)) { _voice.SetMuted(false); }
                else if (cmd.StartsWith("!highlight ", StringComparison.OrdinalIgnoreCase))
                {
                    var parts = cmd.Split(' ', 6, StringSplitOptions.RemoveEmptyEntries);
                    if (parts.Length >= 5
                        && int.TryParse(parts[1], out int hx)
                        && int.TryParse(parts[2], out int hy)
                        && int.TryParse(parts[3], out int hw)
                        && int.TryParse(parts[4], out int hh))
                    {
                        string lbl = parts.Length >= 6 ? parts[5] : "Here";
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
                    if (parts.Length > 1) double.TryParse(parts[1], System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out secs);
                    _forceExpandedUntilSec = nowSec + secs;
                    SetExpanded(true);
                }
                else if (cmd.Equals("!collapse", StringComparison.OrdinalIgnoreCase)) { _forceExpandedUntilSec = -1; SetExpanded(false); }
                else { _voice.SendTextCommand(cmd); _manualHidden = false; }
            }
            _voiceSnap = _voice.Poll();
            _uiDirty = true;
        }
        catch { }
    }

    private void EnsureTopmostNoActivate()
    {
        if (_hwnd == IntPtr.Zero) return;
        NativeMethods.SetWindowPos(_hwnd, NativeMethods.HWND_TOPMOST, 0, 0, 0, 0,
            NativeMethods.SWP_NOMOVE | NativeMethods.SWP_NOSIZE | NativeMethods.SWP_NOACTIVATE | NativeMethods.SWP_SHOWWINDOW);
    }

    private bool IsRealCursorOverIsland(double padPx)
    {
        if (_previewMode || !IsLoaded || !NativeMethods.GetCursorPos(out var pt)) return false;
        try
        {
            var screenPt = new Point(pt.X, pt.Y);
            if (MainCapsule.ActualWidth > 4 && MainCapsule.ActualHeight > 4)
            {
                var localMain = MainCapsule.PointFromScreen(screenPt);
                // Include top 12px screen-edge bridge so y=0 Fitts's Law hover stays active!
                if (localMain.X >= -padPx && localMain.X <= MainCapsule.ActualWidth + padPx &&
                    localMain.Y >= -(padPx + 12.0) && localMain.Y <= MainCapsule.ActualHeight + padPx)
                    return true;
            }
            if (SplitCapsule.Visibility == Visibility.Visible && SplitCapsule.ActualWidth > 4)
            {
                var localSplit = SplitCapsule.PointFromScreen(screenPt);
                if (localSplit.X >= -padPx && localSplit.X <= SplitCapsule.ActualWidth + padPx &&
                    localSplit.Y >= -padPx && localSplit.Y <= SplitCapsule.ActualHeight + padPx)
                    return true;
            }
        }
        catch { }
        return false;
    }

    private void StepShowcaseChoreography(double t)
    {
        // Silky 17.8s live real-WPF choreography on Simon's actual desktop for 60 FPS TikTok/Reels recording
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
                Keyboard.ClearFocus();
            }
            if (_isExpanded && !_allowTemporaryActivation && _forceExpandedUntilSec <= nowSec && (nowSec - _lastCursorInsideSec) >= 0.032)
            {
                SetExpanded(false);
            }
        }

        if (_forceExpandedUntilSec > nowSec && !_isExpanded) SetExpanded(true);

        if (_lastLiveScreenUi != _voice.IsLiveScreenEnabled || _lastLiveCameraUi != _webcam.IsRunning || _lastMutedUi != _voice.IsMuted)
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
        string now = DateTime.Now.ToString("HH:mm");
        if (now != _lastClockText)
        {
            _lastClockText = now;
            HeaderClockText.Text = now;
            if (_idleStyle == IdlePillStyle.Clock) IdleInfoText.Text = now;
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

    private void SetExpanded(bool expanded)
    {
        if (_isExpanded == expanded) { RecomputeTargets(); return; }
        _isExpanded = expanded;
        if (!expanded) { _allowTemporaryActivation = false; Keyboard.ClearFocus(); }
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
    private bool HasActiveAntigravity => _ag.Phase == AntigravityPhase.Working || _ag.Phase == AntigravityPhase.Done;
    private bool HasActiveMedia => _media.HasSession && _media.IsPlaying;
    private bool HasAnyMedia => _media.HasSession;
    private bool ShowDualSplit => !_isExpanded && (_voiceSnap.IsRunning || HasActiveFlow || HasActiveAntigravity) && HasActiveMedia;

    private void ApplyStateToUi()
    {
        bool showFlowCompact = HasActiveFlow;
        bool showVoiceCompact = !showFlowCompact && _voiceSnap.IsRunning;
        bool showAgCompact = !showFlowCompact && !showVoiceCompact && HasActiveAntigravity;
        bool showMediaCompact = !showFlowCompact && !showVoiceCompact && !showAgCompact && HasAnyMedia;
        bool showIdleCompact = !showFlowCompact && !showVoiceCompact && !showAgCompact && !showMediaCompact;

        string morphKey = $"{_isExpanded}|{showFlowCompact}|{showVoiceCompact}|{showAgCompact}|{showMediaCompact}|{ShowDualSplit}";
        if (morphKey != _lastMorphKey)
        {
            _lastMorphKey = morphKey;
            _sheenTriggerSec = _animClock.Elapsed.TotalSeconds;
        }

        if (!_previewMode && _cursorOverlay is not null)
        {
            _cursorOverlay.SetAgentExecuting(_voiceSnap.Phase == VoicePhase.Executing, _voiceSnap.StatusText);
        }

        CompactFlowView.Visibility = showFlowCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactVoiceView.Visibility = showVoiceCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactAgView.Visibility = showAgCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactMediaView.Visibility = showMediaCompact ? Visibility.Visible : Visibility.Collapsed;
        CompactIdleView.Visibility = showIdleCompact ? Visibility.Visible : Visibility.Collapsed;

        if (showFlowCompact)
        {
            CompactFlowText.Text = _flowSnap.StatusText;
            // Pure Monochrome Black & White Opal Dynamic Island palette (zero blue/cyan in Flow pill!)
            CompactFlowDot.Fill = _flowSnap.Phase switch
            {
                FlowPhase.Error => BrushRed,
                _ => BrushPureWhite
            };
            FV0.Background = FV4.Background = BrushMutedMid;
            FV1.Background = FV3.Background = BrushMutedLight;
            FV2.Background = BrushPureWhite;
            if (CompactFlowActionBtn is not null)
            {
                CompactFlowActionBtn.Background = Freeze(Color.FromArgb(36, 255, 255, 255));
                CompactFlowActionBtn.BorderBrush = Freeze(Color.FromArgb(92, 255, 255, 255));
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
                    IdleInfoText.Text = DateTime.Now.ToString("HH:mm");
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

            var accentBrush = Freeze(_media.AccentColor);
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
            CompactAgCounter.Foreground = isDone ? BrushGreen : BrushMutedLight;
            ExpandedAgPhaseText.Text = isDone ? "Done" : (string.IsNullOrEmpty(_ag.ModelLabel) ? "Working" : _ag.ModelLabel);
            ExpandedAgPhaseText.Foreground = isDone ? BrushGreen : BrushMutedMid;

            ExpandedAgStepCount.Text = _ag.TotalSteps > 0 ? $"{_ag.DoneSteps} / {_ag.TotalSteps}" : (isDone ? "100%" : "");
            ExpandedAgProgressScale.ScaleX = _ag.TotalSteps > 0 ? _ag.Progress : (isDone ? 1.0 : 0.35);
            ExpandedAgProgressFill.Background = isDone ? BrushGreen : BrushPureWhite;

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
        if (hasReply) LiveReplyText.Text = _voiceSnap.LastReplyText;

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

        HeaderStatusDot.Fill = HasActiveFlow
            ? ((_flowSnap.IsEditMode || _flowSnap.Phase == FlowPhase.EditingListening) ? BrushPurple : BrushCyan)
            : _webcam.IsRunning ? BrushRed
            : (_voiceSnap.IsRunning && _voice.IsMuted) ? BrushAmber
            : (_voice.IsLiveScreenEnabled && _voiceSnap.IsRunning) ? BrushGreen
            : _voiceSnap.IsRunning ? BrushPureWhite
            : HasActiveAntigravity ? (_ag.Phase == AntigravityPhase.Done ? BrushGreen : BrushPureWhite)
            : HasActiveMedia ? Freeze(_media.AccentColor)
            : BrushGreen;

        if (!string.IsNullOrWhiteSpace(_liveCameraError))
        {
            ExpandedVoiceDetail.Text = _liveCameraError;
        }
        RefreshLiveMediaUi();
        _expandedHeightDirty = true;
        // Dynamically grow window only when live webcam preview is open (keeps idle layered buffer 23% smaller!)
        double targetWinH = _webcam.IsRunning ? 720.0 : 590.0;
        if (!_previewMode && Math.Abs(Height - targetWinH) > 1.0)
        {
            Height = targetWinH;
            MainBackdropImage.Height = targetWinH;
            SplitBackdropImage.Height = targetWinH;
        }
        // Pre-measure expanded height right when content changes (never on hover!)
        if (!_previewMode) ComputeExpandedHeight();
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
            if (HasActiveFlow) { _widthSpring.Target = 352.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
            else if (_voiceSnap.IsRunning) { _widthSpring.Target = 364.0; _heightSpring.Target = 38.0; _radiusSpring.Target = 19.0; }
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
        ((HasAnyMedia && _media.IsPlaying) ||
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
        _cachedExpandedHeight = Math.Clamp(Math.Ceiling(measured), 160.0, 630.0);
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
        double h = Math.Max(32.0, _heightSpring.Step(dt, 820.0, 44.0));
        double r = Math.Clamp(_radiusSpring.Step(dt, 820.0, 44.0), 14.0, Math.Min(w, h) / 2.0);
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
                var bars = _flow.GetLiveBarsCopy();
                FV0.Height = 4.0 + Math.Max(bars[1] * 14.0, 2.0 + 3.0 * (0.5 + 0.5 * Math.Sin(t * 9.0)));
                FV1.Height = 5.0 + Math.Max(bars[2] * 16.0, 3.0 + 4.0 * (0.5 + 0.5 * Math.Sin(t * 10.5 + 1.0)));
                FV2.Height = 6.0 + Math.Max(bars[3] * 17.0, 4.0 + 5.0 * (0.5 + 0.5 * Math.Sin(t * 8.5 + 2.0)));
                FV3.Height = 5.0 + Math.Max(bars[4] * 16.0, 3.0 + 4.0 * (0.5 + 0.5 * Math.Sin(t * 11.2 + 3.0)));
                FV4.Height = 4.0 + Math.Max(bars[5] * 14.0, 2.0 + 3.0 * (0.5 + 0.5 * Math.Sin(t * 9.6 + 4.0)));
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
        var activeBg = Freeze(Color.FromArgb(46, 255, 255, 255));
        var activeBorder = Freeze(Color.FromArgb(88, 255, 255, 255));
        var idleBorder = Freeze(Color.FromArgb(28, 255, 255, 255));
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
            btn.Background = active ? activeBg : Brushes.Transparent;
            btn.BorderBrush = active ? activeBorder : idleBorder;
            btn.Foreground = active ? BrushPureWhite : BrushMutedMid;
        }
    }

    private void OnIslandMouseEnter(object sender, MouseEventArgs e)
    {
        _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
        _collapseTimer.Stop();
        _hoverExpandTimer.Stop();
        // 0 ms instant Dynamic Island expand right on cursor entry!
        if (!_showcaseMode && !_isExpanded && !IsCurrentlyHidden()) SetExpanded(true);
    }

    private void OnIslandMouseLeave(object sender, MouseEventArgs e)
    {
        _hoverExpandTimer.Stop();
        if (!_showcaseMode && _isExpanded)
        {
            _lastCursorInsideSec = _animClock.Elapsed.TotalSeconds;
            _collapseTimer.Start();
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
            CompactMuteBtn.Background = muted ? BrushAmber : Freeze(Color.FromArgb(36, 255, 255, 255));
            CompactMuteBtn.BorderBrush = muted ? Freeze(Color.FromArgb(140, 255, 255, 255)) : Freeze(Color.FromArgb(66, 255, 255, 255));
            CompactMuteBtn.ToolTip = muted
                ? "Mikrofon wieder aktivieren (Opal hört dir dann wieder zu)"
                : "Mikrofon stummschalten — Opal arbeitet weiter während du redest";
            CompactMuteIconOn.Visibility = muted ? Visibility.Collapsed : Visibility.Visible;
            CompactMuteIconOff.Visibility = muted ? Visibility.Visible : Visibility.Collapsed;
        }

        if (ExpandedMuteBtn is not null)
        {
            ExpandedMuteBtn.Visibility = _voiceSnap.IsRunning ? Visibility.Visible : Visibility.Collapsed;
            ExpandedMuteBtn.Background = muted ? BrushAmber : Freeze(Color.FromArgb(28, 255, 255, 255));
            ExpandedMuteBtn.BorderBrush = muted ? Freeze(Color.FromArgb(150, 255, 255, 255)) : Freeze(Color.FromArgb(54, 255, 255, 255));
            ExpandedMuteBtn.Foreground = muted ? BrushObsidian : BrushPureWhite;
            ExpandedMuteIconOn.Visibility = muted ? Visibility.Collapsed : Visibility.Visible;
            ExpandedMuteIconOff.Visibility = muted ? Visibility.Visible : Visibility.Collapsed;
            ExpandedMuteLabel.Text = muted ? "Muted" : "Mute";
            ExpandedMuteBtn.ToolTip = muted
                ? "Mikrofon wieder aktivieren (Opal hört dir dann wieder zu)"
                : "Mikrofon stummschalten — Opal arbeitet weiter während du redest";
        }

        if (CompactLiveMediaDot is not null)
        {
            CompactLiveMediaDot.Visibility = (liveScreen || liveCam || muted) ? Visibility.Visible : Visibility.Collapsed;
            CompactLiveMediaDot.Fill = liveCam ? BrushRed : (muted ? BrushAmber : BrushGreen);
        }

        if (BtnFlowDictation is not null)
        {
            bool flowOn = HasActiveFlow;
            bool isEdit = _flowSnap.IsEditMode || _flowSnap.Phase == FlowPhase.EditingListening;
            BtnFlowDictation.Background = flowOn
                ? Freeze(Color.FromArgb(48, 255, 255, 255))
                : Freeze(Color.FromArgb(24, 255, 255, 255));
            BtnFlowDictation.BorderBrush = flowOn
                ? Freeze(Color.FromArgb(145, 255, 255, 255))
                : Freeze(Color.FromArgb(46, 255, 255, 255));
            BtnFlowDictation.Foreground = flowOn ? BrushPureWhite : BrushMutedLight;
            FlowDictationDot.Visibility = flowOn ? Visibility.Visible : Visibility.Collapsed;
            FlowDictationDot.Fill = BrushPureWhite;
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
            BtnLiveScreenStream.Background = liveScreen ? Freeze(Color.FromArgb(46, 48, 209, 88)) : Freeze(Color.FromArgb(24, 255, 255, 255));
            BtnLiveScreenStream.BorderBrush = liveScreen ? Freeze(Color.FromArgb(120, 48, 209, 88)) : Freeze(Color.FromArgb(46, 255, 255, 255));
            BtnLiveScreenStream.Foreground = liveScreen ? BrushPureWhite : BrushMutedLight;
            LiveScreenStreamDot.Visibility = liveScreen ? Visibility.Visible : Visibility.Collapsed;
            LiveScreenStreamLabel.Text = liveScreen ? "Live 1 FPS" : "Live Screen";
        }

        if (BtnLiveCameraStream is not null)
        {
            BtnLiveCameraStream.Background = liveCam ? Freeze(Color.FromArgb(52, 255, 69, 58)) : Freeze(Color.FromArgb(24, 255, 255, 255));
            BtnLiveCameraStream.BorderBrush = liveCam ? Freeze(Color.FromArgb(140, 255, 69, 58)) : Freeze(Color.FromArgb(46, 255, 255, 255));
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
        await Dispatcher.BeginInvoke(() =>
        {
            LiveCameraImage.Source = null;
            _uiDirty = true;
            ApplyStateToUi();
            RecomputeTargets();
        });
    }

    private void OnMuteToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode || !_voiceSnap.IsRunning) return;
        _voice.ToggleMute();
        _voiceSnap = _voice.Poll();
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
        _voiceSnap = _voice.Poll();
        if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        ApplyStateToUi();
        RecomputeTargets();
    }

    private async void OnLiveCameraStreamToggleClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        if (_webcam.IsRunning)
        {
            _liveCameraError = null;
            await StopCameraCleanlyAsync();
            return;
        }
        _liveCameraError = null;
        LiveCameraStreamLabel.Text = "Startet...";
        bool ok = await _webcam.StartAsync();
        if (!ok)
        {
            _liveCameraError = _webcam.LastError ?? "Kamera nicht verfügbar";
            _voice.SetLiveCamera(false);
        }
        else
        {
            _voice.SetLiveCamera(true);
            _voiceSnap = _voice.Poll();
            if (_voiceSnap.IsRunning) { _manualHidden = false; EnsureTopmostNoActivate(); }
        }
        ApplyStateToUi();
        RecomputeTargets();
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
            BtnLiveScreenMode.BorderBrush = v ? Brushes.Transparent : Freeze(Color.FromArgb(128, 255, 255, 255));
            BtnLiveScreenMode.Foreground = v ? BrushMutedLight : BrushObsidian;

            BtnVirtualScreenMode.Background = v ? Freeze(Color.FromArgb(46, 48, 209, 88)) : Brushes.Transparent;
            BtnVirtualScreenMode.BorderBrush = v ? Freeze(Color.FromArgb(120, 48, 209, 88)) : Brushes.Transparent;
            BtnVirtualScreenMode.Foreground = v ? BrushPureWhite : BrushMutedLight;
            if (VScreenActiveDot is not null)
                VScreenActiveDot.Visibility = v ? Visibility.Visible : Visibility.Collapsed;
        }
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

    public void BringVirtualScreenToMonitor()
    {
        try
        {
            string script = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                ".gemini", "antigravity", "scratch", "OpalRepo", "scripts", "opal_vscreen_daemon.py");
            if (File.Exists(script))
            {
                string currentUrl = "https://opalbridge.ch";
                var (_, _, target, _) = _virtualScreen.ReadLatestFrame();
                if (!string.IsNullOrWhiteSpace(target) && target.StartsWith("http", StringComparison.OrdinalIgnoreCase))
                    currentUrl = target;

                Process.Start(new ProcessStartInfo
                {
                    FileName = "python",
                    Arguments = $"\"{script}\" login --url \"{currentUrl}\"",
                    UseShellExecute = false,
                    CreateNoWindow = true
                });
            }
        }
        catch { }
    }

    private void OnDismissClick(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (_showcaseMode) return;
        _manualHidden = true; _fullscreenOverridePeek = false; _allowTemporaryActivation = false;
        Keyboard.ClearFocus(); _isExpanded = false; ApplyStateToUi(); RecomputeTargets();
    }

    private void OnMediaPrevClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.PreviousAsync(); }
    private void OnMediaPlayPauseClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.TogglePlayPauseAsync(); }
    private void OnMediaNextClick(object sender, RoutedEventArgs e) { e.Handled = true; _ = _mediaMonitor.NextAsync(); }

    private void OnQuickCmdPreviewMouseDown(object sender, MouseButtonEventArgs e) { _allowTemporaryActivation = true; Activate(); QuickCmdBox.Focus(); }
    private void OnQuickCmdTextChanged(object sender, TextChangedEventArgs e) => QuickCmdPlaceholder.Visibility = string.IsNullOrEmpty(QuickCmdBox.Text) ? Visibility.Visible : Visibility.Collapsed;

    private void OnQuickCmdKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            string cmd = QuickCmdBox.Text.Trim();
            QuickCmdBox.Clear();
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
            if (!string.IsNullOrEmpty(cmd))
            {
                _voice.SendTextCommand(cmd);
                _voiceSnap = _voice.Poll();
                ApplyStateToUi();
                RecomputeTargets();
            }
            e.Handled = true;
        }
        else if (e.Key == Key.Escape)
        {
            _allowTemporaryActivation = false;
            Keyboard.ClearFocus();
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

        // Prepare center-cropped studio wallpaper strip matching Opal's backdrop coordinates
        var wpUri = new Uri(Path.GetFullPath(wallpaperPath));
        var wpSrc = new BitmapImage();
        wpSrc.BeginInit();
        wpSrc.UriSource = wpUri;
        wpSrc.CacheOption = BitmapCacheOption.OnLoad;
        wpSrc.EndInit();
        wpSrc.Freeze();

        // Render full 640x540 studio background bitmap once so MainBackdropImage & SplitBackdropImage refract exact pixels!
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

        var win = new MainWindow(false) { _previewMode = true };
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
        const int totalFrames = 780; // 13.0 seconds continuous 60 FPS real Opal morph choreography!
        for (int f = 0; f < totalFrames; f++)
        {
            double t = f / (double)fps;
            // Smooth 13.0s real-WPF-engine 2x Retina demo covering all non-chatbot states:
            // 0.0 - 1.2s: Compact Dark Liquid Glass Idle ("Opal")
            // 1.2 - 2.6s: Live Spotify SMTC morph ("Starboy")
            // 2.6 - 4.2s: Apple Dual-Island Split (Antigravity 3/5 + detached glass album pod!)
            // 4.2 - 5.7s: Headless CLI Agent Bridge ("Agent · Querying Obsidian & Git diff")
            // 5.7 - 7.1s: Ambient Room Shield ("Opal · Ignoring room talk")
            // 7.1 - 8.4s: 1-Tap Rear Mouse Interrupt ("Opal · Interrupted · Listening")
            // 8.4 - 9.7s: Instant Human Takeover ("Opal · Stopped · Listening · You took over")
            // 9.7 - 13.0s: Full Expanded Dark Liquid Glass Control Deck blooming over dark obsidian wallpaper!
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

            // Sync exact backdrop offset for 640px canvas width & 18px top margin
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

    // ==================== VISUAL QA RENDERER OVER REAL MACOS 27 WALLPAPER ====================
    public static void RenderVisualQaSnapshots(string outputDir)
    {
        using var sampler = new LiquidBackdropSampler();
        int screenW = (int)Math.Round(SystemParameters.PrimaryScreenWidth);
        int left = (screenW - 484) / 2;
        var (sharpWallpaper, _) = sampler.CaptureBackdrop(IntPtr.Zero, left, 0, 484, 590, wallpaperOnly: true, preBlur: false);
        var (glassBackdrop, _) = sampler.CaptureBackdrop(IntPtr.Zero, left, 0, 484, 590, wallpaperOnly: true, preBlur: true);
        var art = CreateRichEditorialArtwork();

        RenderOneQa(outputDir, "00_opal_compact_idle.png", sharpWallpaper, glassBackdrop, expanded: false, split: false, art, idleOnly: true);
        RenderOneQa(outputDir, "01_opal_dual_split.png", sharpWallpaper, glassBackdrop, expanded: false, split: true, art, idleOnly: false);
        RenderOneQa(outputDir, "02_opal_expanded_liquid_glass.png", sharpWallpaper, glassBackdrop, expanded: true, split: false, art, idleOnly: false);
    }

    private static void RenderOneQa(string outputDir, string fileName, BitmapSource? sharpWallpaper, BitmapSource? glassBackdrop, bool expanded, bool split, BitmapSource art, bool idleOnly = false)
    {
        var win = new MainWindow(false) { _previewMode = true };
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
            host.Children.Add(new System.Windows.Controls.Image { Source = sharpWallpaper, Width = 484, Height = 590, Stretch = Stretch.None, VerticalAlignment = VerticalAlignment.Top });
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

    // ==================== 1:1 TRANSPARENT RETINA FILM ASSETS EXPORTER ====================
    // Renders the ACTUAL shipping Opal.exe WPF UI + OpalCursorWindow + FlowSettingsWindow on pure
    // transparent alpha (NO desktop wallpaper bleed!) for 100% 1:1 product-accurate motion graphics.
    public static void RenderFilmAssets(string outputDir)
    {
        Directory.CreateDirectory(outputDir);
        var art = CreateRichEditorialArtwork();

        // 1. Compact Idle Pill (exact default Minimal pill!)
        RenderTransparentOpalState(outputDir, "opal_compact_idle.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        // 2. Compact Flow Dictation — Listening (Local Whisper)
        RenderTransparentOpalState(outputDir, "opal_compact_flow_listening.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Listening, "Flow · Local Whisper", "100% Offline", "", ""),
            expanded: false);

        // 3. Compact Flow Dictation — Pasted
        RenderTransparentOpalState(outputDir, "opal_compact_flow_pasted.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(false, VoicePhase.Stopped, "Opal ready", "", ""),
            new FlowSnapshot(FlowPhase.Pasted, "Pasted · Local Whisper", "100% Offline", "", ""),
            expanded: false);

        // 4. Compact Voice Active — Filling form
        RenderTransparentOpalState(outputDir, "opal_compact_voice_form.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Executing, "Filling expense form", "DeskDive Rust Control", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        // 5. Compact Voice Active — Organizing files
        RenderTransparentOpalState(outputDir, "opal_compact_voice_files.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Executing, "Organizing Downloads", "DeskDive Rust Control", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        // 6. Compact Voice Active — Live App Guide
        RenderTransparentOpalState(outputDir, "opal_compact_voice_guide.png",
            MediaMonitor.Empty, AntigravityMonitor.Empty,
            new VoiceSnapshot(true, VoicePhase.Speaking, "Live App Guide", "Gemini 4 Live", ""),
            new FlowSnapshot(FlowPhase.Idle, "Flow ready", "", "", ""),
            expanded: false);

        // 7. Expanded Liquid Glass Control Deck (Pure Monochrome Black & White Opal aesthetic!)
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

        // 8. Real shipping Opal Flow Studio window (FlowSettingsWindow — full shadow margin, ZERO clipping!)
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

        // 9. Exact Real Opal Signature Obsidian Cursor (Pure Monochrome Black & White 4x Retina vector!)
        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian.png"), accent: "Pure", badgeText: null);
        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian_clicking.png"), accent: "Pure", badgeText: "Opal · Clicking");
        OpalCursorWindow.RenderCursorAsset(Path.Combine(outputDir, "opal_cursor_obsidian_working.png"), accent: "Pure", badgeText: "Opal");
    }

    private static void RenderTransparentOpalState(
        string outputDir, string fileName,
        MediaSnapshot media, AntigravitySnapshot ag, VoiceSnapshot voice, FlowSnapshot flow,
        bool expanded)
    {
        var win = new MainWindow(false) { _previewMode = true };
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

        // Pure transparent host — ZERO desktop wallpaper rectangle outside the rounded obsidian capsule!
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

    private static BitmapSource CreateRichEditorialArtwork()
    {
        // Razor-sharp Monochrome Obsidian & Brushed Silver studio vinyl artwork (pure black & white!)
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
