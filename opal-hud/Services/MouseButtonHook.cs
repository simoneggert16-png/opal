using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Threading;

namespace Opal.Services;

/// <summary>
/// Global low-level mouse/keyboard side-button hook running on its OWN dedicated
/// high-priority Win32 message-pump thread (NEVER on the WPF UI thread!) so
/// mouse movement packets complete in nanoseconds and Windows NEVER experiences
/// cursor stutter or freeze regardless of WPF UI or disk activity.
/// </summary>
public sealed class MouseButtonHook : IDisposable
{
    private const int WH_MOUSE_LL = 14;
    private const int WH_KEYBOARD_LL = 13;

    private const int WM_QUIT = 0x0012;
    private const int WM_XBUTTONDOWN = 0x020B;
    private const int WM_XBUTTONUP = 0x020C;
    private const ushort XBUTTON1 = 0x0001;
    private const ushort XBUTTON2 = 0x0002;

    private const int WM_KEYDOWN = 0x0100;
    private const int WM_KEYUP = 0x0101;
    private const int WM_SYSKEYDOWN = 0x0104;
    private const int WM_SYSKEYUP = 0x0105;
    private const uint VK_BROWSER_BACK = 0xA6;
    private const uint VK_ESCAPE = 0x1B;

    private static readonly IntPtr DeskDiveMarker = new(0x4444_5645);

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

    [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
    private static extern IntPtr SetWindowsHookEx(int idHook, LowLevelProc lpfn, IntPtr hMod, uint dwThreadId);

    [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnhookWindowsHookEx(IntPtr hhk);

    [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
    private static extern IntPtr CallNextHookEx(IntPtr hhk, int nCode, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetMessage(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool TranslateMessage(ref MSG lpMsg);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr DispatchMessage(ref MSG lpMsg);

    [DllImport("user32.dll", SetLastError = true)]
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

    private Thread? _hookThread;
    private uint _hookThreadId;
    private IntPtr _mouseHookId = IntPtr.Zero;
    private IntPtr _kbdHookId = IntPtr.Zero;
    private long _lastTapMs = -1000;
    private bool _swallowNextMouseUp;
    private bool _swallowNextForwardUp;
    private bool _swallowNextKeyUp;
    private int _disposed;

    public MouseButtonHook(
        Dispatcher dispatcher,
        Func<bool> shouldIntercept,
        Action onRearSideButtonTap,
        Func<bool>? shouldInterceptForwardForFlow = null,
        Action? onForwardFlowDown = null,
        Action? onForwardFlowUp = null,
        Func<bool>? isFlowRecording = null,
        Action? onEscapeCancelFlow = null)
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
    }

    public void Install()
    {
        if (_hookThread is not null || Volatile.Read(ref _disposed) != 0) return;

        using var ready = new ManualResetEventSlim(false);
        _hookThread = new Thread(() => RunHookLoop(ready))
        {
            Name = "OpalInputHook",
            IsBackground = true,
            Priority = ThreadPriority.AboveNormal
        };
        _hookThread.Start();
        ready.Wait(1500);
    }

    private void RunHookLoop(ManualResetEventSlim ready)
    {
        uint tid = GetCurrentThreadId();
        Volatile.Write(ref _hookThreadId, tid);

        IntPtr hMod = GetModuleHandle(null);
        IntPtr mouseHook = SetWindowsHookEx(WH_MOUSE_LL, _mouseProc, hMod, 0);
        int mouseErr = Marshal.GetLastWin32Error();
        IntPtr kbdHook = SetWindowsHookEx(WH_KEYBOARD_LL, _kbdProc, hMod, 0);

        _mouseHookId = mouseHook;
        _kbdHookId = kbdHook;
        ready.Set();

        // Log hook status asynchronously so the dedicated hook message pump never touches disk.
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
                    $"MOUSE_HOOK={mouseOk} (err={mouseErr}) | KBD_HOOK={kbdOk} | DEDICATED_THREAD=True (tid={tid}) | TIME={DateTime.Now:O}\n");
            }
            catch { }
        });

        try
        {
            while (Volatile.Read(ref _disposed) == 0 && GetMessage(out MSG msg, IntPtr.Zero, 0, 0) > 0)
            {
                TranslateMessage(ref msg);
                DispatchMessage(ref msg);
            }
        }
        finally
        {
            if (_mouseHookId != IntPtr.Zero) { UnhookWindowsHookEx(_mouseHookId); _mouseHookId = IntPtr.Zero; }
            if (_kbdHookId != IntPtr.Zero) { UnhookWindowsHookEx(_kbdHookId); _kbdHookId = IntPtr.Zero; }
            GC.KeepAlive(_mouseProc);
            GC.KeepAlive(_kbdProc);
        }
    }

    private void TriggerDebounced()
    {
        long nowMs = _debounceClock.ElapsedMilliseconds;
        if (nowMs - _lastTapMs > 280)
        {
            _lastTapMs = nowMs;
            _ = _dispatcher.BeginInvoke(_onRearSideButtonTap, DispatcherPriority.Send);
        }
    }

    private IntPtr MouseHookCallback(int nCode, IntPtr wParam, IntPtr lParam)
    {
        // Fast path: skip WM_MOUSEMOVE / wheel / normal clicks immediately in nanoseconds!
        if (nCode >= 0)
        {
            int msg = wParam.ToInt32();
            if (msg == WM_XBUTTONDOWN || msg == WM_XBUTTONUP)
            {
                var info = Marshal.PtrToStructure<MSLLHOOKSTRUCT>(lParam);
                ushort xButton = (ushort)((info.mouseData >> 16) & 0xFFFF);
                if (info.dwExtraInfo != DeskDiveMarker && xButton == XBUTTON1)
                {
                    if (msg == WM_XBUTTONDOWN && _shouldIntercept())
                    {
                        _swallowNextMouseUp = true;
                        TriggerDebounced();
                        return new IntPtr(1);
                    }
                    if (msg == WM_XBUTTONUP && _swallowNextMouseUp)
                    {
                        _swallowNextMouseUp = false;
                        return new IntPtr(1);
                    }
                }
                else if (info.dwExtraInfo != DeskDiveMarker && xButton == XBUTTON2 && _onForwardFlowDown is not null)
                {
                    if (msg == WM_XBUTTONDOWN && (_shouldInterceptForwardForFlow?.Invoke() ?? false))
                    {
                        _swallowNextForwardUp = true;
                        _ = _dispatcher.BeginInvoke(_onForwardFlowDown, DispatcherPriority.Send);
                        return new IntPtr(1);
                    }
                    if (msg == WM_XBUTTONUP && _swallowNextForwardUp)
                    {
                        _swallowNextForwardUp = false;
                        if (_onForwardFlowUp is not null)
                            _ = _dispatcher.BeginInvoke(_onForwardFlowUp, DispatcherPriority.Send);
                        return new IntPtr(1);
                    }
                }
            }
        }
        return CallNextHookEx(_mouseHookId, nCode, wParam, lParam);
    }

    private IntPtr KeyboardHookCallback(int nCode, IntPtr wParam, IntPtr lParam)
    {
        if (nCode >= 0)
        {
            int msg = wParam.ToInt32();
            if (msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP)
            {
                var info = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
                bool isDown = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                if (isDown && info.vkCode == VK_ESCAPE && (_isFlowRecording?.Invoke() ?? false) && _onEscapeCancelFlow is not null)
                {
                    _ = _dispatcher.BeginInvoke(_onEscapeCancelFlow, DispatcherPriority.Send);
                    return new IntPtr(1);
                }
                if (info.dwExtraInfo != DeskDiveMarker && info.vkCode == VK_BROWSER_BACK)
                {
                    if (isDown && _shouldIntercept())
                    {
                        _swallowNextKeyUp = true;
                        TriggerDebounced();
                        return new IntPtr(1);
                    }
                    if (!isDown && _swallowNextKeyUp)
                    {
                        _swallowNextKeyUp = false;
                        return new IntPtr(1);
                    }
                }
            }
        }
        return CallNextHookEx(_kbdHookId, nCode, wParam, lParam);
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        uint tid = Volatile.Read(ref _hookThreadId);
        if (tid != 0)
        {
            PostThreadMessage(tid, WM_QUIT, IntPtr.Zero, IntPtr.Zero);
        }
        try { _hookThread?.Join(500); } catch { }
        _hookThread = null;
    }
}
