using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Threading;

namespace Opal.Services;

/// <summary>
/// Universal low-level mouse &amp; keyboard hook running on a dedicated Win32 message-pump thread.
/// Works with EVERY mouse (standard XButton1/XButton2, Middle click, BrowserBack/Forward, AND custom
/// virtual keys emitted by Logitech Options+/G-Hub, Razer Synapse, Corsair iCUE, SteelSeries GG).
/// Includes 1-click live auto-detection via BeginCapture() so users simply press any button on their mouse.
/// </summary>
public sealed class MouseButtonHook : IDisposable
{
    private const int WH_MOUSE_LL = 14;
    private const int WH_KEYBOARD_LL = 13;

    private const uint WM_QUIT = 0x0012;
    private const uint PM_NOREMOVE = 0x0000;
    private const int WM_MBUTTONDOWN = 0x0207;
    private const int WM_MBUTTONUP = 0x0208;
    private const int WM_XBUTTONDOWN = 0x020B;
    private const int WM_XBUTTONUP = 0x020C;
    private const ushort XBUTTON1 = 0x0001;
    private const ushort XBUTTON2 = 0x0002;

    private const int WM_KEYDOWN = 0x0100;
    private const int WM_KEYUP = 0x0101;
    private const int WM_SYSKEYDOWN = 0x0104;
    private const int WM_SYSKEYUP = 0x0105;
    private const uint VK_BACK = 0x08;
    private const uint VK_TAB = 0x09;
    private const uint VK_RETURN = 0x0D;
    private const uint VK_ESCAPE = 0x1B;
    private const uint VK_SPACE = 0x20;
    private const uint VK_BROWSER_BACK = 0xA6;
    private const uint VK_BROWSER_FORWARD = 0xA7;

    private static readonly IntPtr DeskDiveMarker = new(0x4444_5645);

    private sealed record CaptureRequest(Action<string> OnCaptured, Action? OnCancelled);

    private delegate IntPtr LowLevelProc(int nCode, IntPtr wParam, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int x; public int y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MSG
    {
        public IntPtr hwnd;
        public uint message;
        public IntPtr wParam;
        public IntPtr lParam;
        public uint time;
        public POINT pt;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MSLLHOOKSTRUCT
    {
        public POINT pt;
        public uint mouseData;
        public uint flags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct KBDLLHOOKSTRUCT
    {
        public uint vkCode;
        public uint scanCode;
        public uint flags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr SetWindowsHookEx(int idHook, LowLevelProc lpfn, IntPtr hMod, uint dwThreadId);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnhookWindowsHookEx(IntPtr hhk);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern IntPtr CallNextHookEx(IntPtr hhk, int nCode, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PeekMessage(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax, uint wRemoveMsg);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetMessage(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TranslateMessage(ref MSG lpMsg);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr DispatchMessage(ref MSG lpMsg);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostThreadMessage(uint idThread, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("kernel32.dll")]
    private static extern uint GetCurrentThreadId();

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr GetModuleHandle(string? lpModuleName);

    private readonly Dispatcher _dispatcher;
    private readonly Func<bool> _shouldIntercept;
    private readonly Action _onRearSideButtonTap;
    private readonly Func<bool>? _shouldInterceptForwardForFlow;
    private readonly Action? _onForwardFlowDown;
    private readonly Action? _onForwardFlowUp;
    private readonly Func<bool>? _isFlowRecording;
    private readonly Action? _onEscapeCancelFlow;
    private readonly LowLevelProc _mouseProc;
    private readonly LowLevelProc _kbdProc;
    private readonly Stopwatch _debounceClock = Stopwatch.StartNew();

    private volatile string _voiceTrigger = "XButton1";
    private volatile string _flowTrigger = "XButton2";
    private CaptureRequest? _captureRequest;

    private Thread? _hookThread;
    private uint _hookThreadId;
    private IntPtr _mouseHookId = IntPtr.Zero;
    private IntPtr _kbdHookId = IntPtr.Zero;
    private long _lastTapMs = -1000;

    // Exact per-hook tracked swallow tokens/VKs (accessed solely on the dedicated hook thread)
    private string? _swallowedMouseVoice;
    private string? _swallowedMouseFlow;
    private string? _swallowedMouseCapture;
    private uint _swallowedKeyVoiceVk;
    private uint _swallowedKeyFlowVk;
    private uint _swallowedKeyCaptureVk;
    private uint _swallowedKeyEscapeVk;

    private int _disposed;

    public MouseButtonHook(
        Dispatcher dispatcher,
        Func<bool> shouldIntercept,
        Action onRearSideButtonTap,
        Func<bool>? shouldInterceptForwardForFlow = null,
        Action? onForwardFlowDown = null,
        Action? onForwardFlowUp = null,
        Func<bool>? isFlowRecording = null,
        Action? onEscapeCancelFlow = null,
        OpalInputBindings? bindings = null)
    {
        _dispatcher = dispatcher;
        _shouldIntercept = shouldIntercept;
        _onRearSideButtonTap = onRearSideButtonTap;
        _shouldInterceptForwardForFlow = shouldInterceptForwardForFlow;
        _onForwardFlowDown = onForwardFlowDown;
        _onForwardFlowUp = onForwardFlowUp;
        _isFlowRecording = isFlowRecording;
        _onEscapeCancelFlow = onEscapeCancelFlow;
        _mouseProc = MouseHookCallback;
        _kbdProc = KeyboardHookCallback;
        if (bindings is not null) UpdateBindings(bindings);
    }

    public void UpdateBindings(OpalInputBindings bindings)
    {
        _voiceTrigger = string.IsNullOrWhiteSpace(bindings.VoiceMouseTrigger) ? "None" : bindings.VoiceMouseTrigger.Trim();
        _flowTrigger = string.IsNullOrWhiteSpace(bindings.FlowMouseTrigger) ? "None" : bindings.FlowMouseTrigger.Trim();
    }

    /// <summary>
    /// Enters 1-shot universal capture mode: the next side/middle mouse button OR any non-typing key
    /// emitted by mouse vendor software (Logitech Options+, G-Hub, Razer Synapse, etc.) is auto-detected.
    /// Pressing Escape cancels capture and invokes <paramref name="onCancelled"/> when provided.
    /// </summary>
    public void BeginCapture(Action<string> onCaptured, Action? onCancelled = null)
    {
        Volatile.Write(ref _captureRequest, new CaptureRequest(onCaptured, onCancelled));
    }

    public void CancelCapture()
    {
        Interlocked.Exchange(ref _captureRequest, null);
    }

    public void Install()
    {
        if (_hookThread is not null || Volatile.Read(ref _disposed) != 0) return;

        var ready = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        _hookThread = new Thread(() => RunHookLoop(ready))
        {
            Name = "OpalInputHook",
            IsBackground = true,
            Priority = ThreadPriority.AboveNormal
        };
        _hookThread.Start();
        ready.Task.Wait(1500);
    }

    private void RunHookLoop(TaskCompletionSource<bool> ready)
    {
        try
        {
            // Force Win32 message queue creation BEFORE publishing thread ID and signaling ready,
            // preventing Dispose()'s PostThreadMessage(WM_QUIT) from racing ahead of queue creation.
            PeekMessage(out _, IntPtr.Zero, 0, 0, PM_NOREMOVE);

            uint tid = GetCurrentThreadId();
            Volatile.Write(ref _hookThreadId, tid);

            if (Volatile.Read(ref _disposed) != 0)
            {
                ready.TrySetResult(true);
                return;
            }

            IntPtr hMod = GetModuleHandle(null);
            IntPtr mouseHook = SetWindowsHookEx(WH_MOUSE_LL, _mouseProc, hMod, 0);
            int mouseErr = Marshal.GetLastWin32Error();
            IntPtr kbdHook = SetWindowsHookEx(WH_KEYBOARD_LL, _kbdProc, hMod, 0);

            _mouseHookId = mouseHook;
            _kbdHookId = kbdHook;
            ready.TrySetResult(true);

            bool mouseOk = mouseHook != IntPtr.Zero;
            bool kbdOk = kbdHook != IntPtr.Zero;
            _ = Task.Run(() =>
            {
                try
                {
                    string logDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal");
                    Directory.CreateDirectory(logDir);
                    File.WriteAllText(
                        Path.Combine(logDir, "hook_status.txt"),
                        $"MOUSE_HOOK={mouseOk} (err={mouseErr}) | KBD_HOOK={kbdOk} | UNIVERSAL=True | DEDICATED_THREAD=True (tid={tid}) | TIME={DateTime.Now:O}\n");
                }
                catch { }
            });

            while (Volatile.Read(ref _disposed) == 0 && GetMessage(out MSG msg, IntPtr.Zero, 0, 0) > 0)
            {
                TranslateMessage(ref msg);
                DispatchMessage(ref msg);
            }
        }
        finally
        {
            ready.TrySetResult(true);
            if (_mouseHookId != IntPtr.Zero) { UnhookWindowsHookEx(_mouseHookId); _mouseHookId = IntPtr.Zero; }
            if (_kbdHookId != IntPtr.Zero) { UnhookWindowsHookEx(_kbdHookId); _kbdHookId = IntPtr.Zero; }
            GC.KeepAlive(_mouseProc);
            GC.KeepAlive(_kbdProc);
        }
    }

    private void TriggerVoiceDebounced()
    {
        long nowMs = _debounceClock.ElapsedMilliseconds;
        if (nowMs - _lastTapMs > 280)
        {
            _lastTapMs = nowMs;
            _ = _dispatcher.BeginInvoke(_onRearSideButtonTap, DispatcherPriority.Send);
        }
    }

    private static bool MatchesMouseTrigger(string configured, string token) =>
        string.Equals(configured, token, StringComparison.OrdinalIgnoreCase);

    private static bool MatchesKeyTrigger(string configured, uint vk)
    {
        if (vk == VK_BROWSER_BACK && string.Equals(configured, "XButton1", StringComparison.OrdinalIgnoreCase))
            return true;
        if (vk == VK_BROWSER_FORWARD && string.Equals(configured, "XButton2", StringComparison.OrdinalIgnoreCase))
            return true;
        if (configured.StartsWith("Key:", StringComparison.OrdinalIgnoreCase) &&
            uint.TryParse(configured[4..], out uint targetVk))
            return targetVk == vk;
        return false;
    }

    private static bool IsPureModifierVk(uint vk) =>
        vk is 0x10 or 0x11 or 0x12 or 0xA0 or 0xA1 or 0xA2 or 0xA3 or 0xA4 or 0xA5 or 0x5B or 0x5C;

    private static bool IsBasicTypingKeyVk(uint vk) =>
        (vk is >= 0x41 and <= 0x5A) // A-Z
        || (vk is >= 0x30 and <= 0x39) // 0-9
        || vk is VK_SPACE or VK_RETURN or VK_TAB or VK_BACK;

    private IntPtr MouseHookCallback(int nCode, IntPtr wParam, IntPtr lParam)
    {
        try
        {
            if (nCode >= 0)
            {
                int msg = unchecked((int)wParam.ToInt64());
                bool isDown = msg == WM_XBUTTONDOWN || msg == WM_MBUTTONDOWN;
                bool isUp = msg == WM_XBUTTONUP || msg == WM_MBUTTONUP;
                if (isDown || isUp)
                {
                    var info = Marshal.PtrToStructure<MSLLHOOKSTRUCT>(lParam);
                    if (info.dwExtraInfo == DeskDiveMarker)
                        return CallNextHookEx(_mouseHookId, nCode, wParam, lParam);

                    string token;
                    if (msg == WM_MBUTTONDOWN || msg == WM_MBUTTONUP)
                    {
                        token = "Middle";
                    }
                    else
                    {
                        ushort xBtn = (ushort)((info.mouseData >> 16) & 0xFFFF);
                        token = xBtn == XBUTTON1 ? "XButton1" : (xBtn == XBUTTON2 ? "XButton2" : $"XButton{xBtn}");
                    }

                    // Always match UP against previously swallowed tokens BEFORE checking current triggers
                    // so changing bindings mid-press never leaves a mouse button logically stuck down.
                    if (isUp)
                    {
                        if (string.Equals(_swallowedMouseCapture, token, StringComparison.OrdinalIgnoreCase))
                        {
                            _swallowedMouseCapture = null;
                            return new IntPtr(1);
                        }
                        if (string.Equals(_swallowedMouseVoice, token, StringComparison.OrdinalIgnoreCase))
                        {
                            _swallowedMouseVoice = null;
                            return new IntPtr(1);
                        }
                        if (string.Equals(_swallowedMouseFlow, token, StringComparison.OrdinalIgnoreCase))
                        {
                            _swallowedMouseFlow = null;
                            if (_onForwardFlowUp is not null)
                                _ = _dispatcher.BeginInvoke(_onForwardFlowUp, DispatcherPriority.Send);
                            return new IntPtr(1);
                        }
                        return CallNextHookEx(_mouseHookId, nCode, wParam, lParam);
                    }

                    // 1-click Live Mouse Auto-Detect capture mode
                    var cap = Volatile.Read(ref _captureRequest);
                    if (cap is not null)
                    {
                        if (Interlocked.CompareExchange(ref _captureRequest, null, cap) == cap)
                        {
                            _swallowedMouseCapture = token;
                            string capturedToken = token;
                            _ = _dispatcher.BeginInvoke(() => cap.OnCaptured(capturedToken), DispatcherPriority.Send);
                            return new IntPtr(1);
                        }
                    }

                    // Voice trigger
                    if (MatchesMouseTrigger(_voiceTrigger, token) && _shouldIntercept())
                    {
                        if (string.Equals(_swallowedMouseVoice, token, StringComparison.OrdinalIgnoreCase))
                            return new IntPtr(1);
                        _swallowedMouseVoice = token;
                        TriggerVoiceDebounced();
                        return new IntPtr(1);
                    }

                    // Flow Dictation trigger
                    if (_onForwardFlowDown is not null
                        && MatchesMouseTrigger(_flowTrigger, token)
                        && (_shouldInterceptForwardForFlow?.Invoke() ?? false))
                    {
                        if (string.Equals(_swallowedMouseFlow, token, StringComparison.OrdinalIgnoreCase))
                            return new IntPtr(1);
                        _swallowedMouseFlow = token;
                        _ = _dispatcher.BeginInvoke(_onForwardFlowDown, DispatcherPriority.Send);
                        return new IntPtr(1);
                    }
                }
            }
        }
        catch { }
        return CallNextHookEx(_mouseHookId, nCode, wParam, lParam);
    }

    private IntPtr KeyboardHookCallback(int nCode, IntPtr wParam, IntPtr lParam)
    {
        try
        {
            if (nCode >= 0)
            {
                int msg = unchecked((int)wParam.ToInt64());
                if (msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP)
                {
                    var info = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);

                    // Never intercept DeskDive's own injected keystrokes (including Escape).
                    if (info.dwExtraInfo == DeskDiveMarker)
                        return CallNextHookEx(_kbdHookId, nCode, wParam, lParam);

                    bool isDown = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                    uint vk = info.vkCode;

                    // Always match UP against previously swallowed VKs BEFORE checking current triggers.
                    if (!isDown)
                    {
                        if (vk != 0 && vk == _swallowedKeyEscapeVk)
                        {
                            _swallowedKeyEscapeVk = 0;
                            return new IntPtr(1);
                        }
                        if (vk != 0 && vk == _swallowedKeyCaptureVk)
                        {
                            _swallowedKeyCaptureVk = 0;
                            return new IntPtr(1);
                        }
                        if (vk != 0 && vk == _swallowedKeyVoiceVk)
                        {
                            _swallowedKeyVoiceVk = 0;
                            return new IntPtr(1);
                        }
                        if (vk != 0 && vk == _swallowedKeyFlowVk)
                        {
                            _swallowedKeyFlowVk = 0;
                            if (_onForwardFlowUp is not null)
                                _ = _dispatcher.BeginInvoke(_onForwardFlowUp, DispatcherPriority.Send);
                            return new IntPtr(1);
                        }
                        return CallNextHookEx(_kbdHookId, nCode, wParam, lParam);
                    }

                    // Swallow OS keyboard auto-repeat events while a bound key is held down
                    // (fixes Hold-to-Talk being cut short by ~500ms repeat events).
                    if (vk != 0 && (vk == _swallowedKeyFlowVk || vk == _swallowedKeyVoiceVk
                                    || vk == _swallowedKeyCaptureVk || vk == _swallowedKeyEscapeVk))
                    {
                        return new IntPtr(1);
                    }

                    // Auto-detect mouse buttons remapped by vendor software to a non-typing virtual key
                    var cap = Volatile.Read(ref _captureRequest);
                    if (cap is not null)
                    {
                        if (vk == VK_ESCAPE)
                        {
                            if (Interlocked.CompareExchange(ref _captureRequest, null, cap) == cap)
                            {
                                _swallowedKeyEscapeVk = VK_ESCAPE;
                                if (cap.OnCancelled is not null)
                                    _ = _dispatcher.BeginInvoke(cap.OnCancelled, DispatcherPriority.Send);
                            }
                            return new IntPtr(1);
                        }
                        if (!IsPureModifierVk(vk) && !IsBasicTypingKeyVk(vk))
                        {
                            if (Interlocked.CompareExchange(ref _captureRequest, null, cap) == cap)
                            {
                                _swallowedKeyCaptureVk = vk;
                                string token = vk == VK_BROWSER_BACK ? "XButton1"
                                    : (vk == VK_BROWSER_FORWARD ? "XButton2" : $"Key:{vk}");
                                _ = _dispatcher.BeginInvoke(() => cap.OnCaptured(token), DispatcherPriority.Send);
                                return new IntPtr(1);
                            }
                        }
                        return CallNextHookEx(_kbdHookId, nCode, wParam, lParam);
                    }

                    // Cancel Flow recording on Escape and swallow its matching WM_KEYUP
                    if (vk == VK_ESCAPE && (_isFlowRecording?.Invoke() ?? false) && _onEscapeCancelFlow is not null)
                    {
                        _swallowedKeyEscapeVk = VK_ESCAPE;
                        _ = _dispatcher.BeginInvoke(_onEscapeCancelFlow, DispatcherPriority.Send);
                        return new IntPtr(1);
                    }

                    if (MatchesKeyTrigger(_voiceTrigger, vk) && _shouldIntercept())
                    {
                        _swallowedKeyVoiceVk = vk;
                        TriggerVoiceDebounced();
                        return new IntPtr(1);
                    }

                    if (_onForwardFlowDown is not null
                        && MatchesKeyTrigger(_flowTrigger, vk)
                        && (_shouldInterceptForwardForFlow?.Invoke() ?? false))
                    {
                        _swallowedKeyFlowVk = vk;
                        _ = _dispatcher.BeginInvoke(_onForwardFlowDown, DispatcherPriority.Send);
                        return new IntPtr(1);
                    }
                }
            }
        }
        catch { }
        return CallNextHookEx(_kbdHookId, nCode, wParam, lParam);
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        CancelCapture();
        uint tid = Volatile.Read(ref _hookThreadId);
        if (tid != 0)
        {
            PostThreadMessage(tid, WM_QUIT, IntPtr.Zero, IntPtr.Zero);
        }
        try { _hookThread?.Join(500); } catch { }
        _hookThread = null;
    }
}
