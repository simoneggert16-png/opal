using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Threading;

namespace Opal.Services;

public sealed class MouseButtonHook : IDisposable
{
    private const int WH_MOUSE_LL = 14;
    private const int WH_KEYBOARD_LL = 13;

    private const int WM_XBUTTONDOWN = 0x020B;
    private const int WM_XBUTTONUP = 0x020C;
    private const ushort XBUTTON1 = 0x0001;

    private const int WM_KEYDOWN = 0x0100;
    private const int WM_KEYUP = 0x0101;
    private const int WM_SYSKEYDOWN = 0x0104;
    private const int WM_SYSKEYUP = 0x0105;
    private const uint VK_BROWSER_BACK = 0xA6;

    private static readonly IntPtr DeskDiveMarker = new(0x4444_5645);

    private delegate IntPtr LowLevelProc(int nCode, IntPtr wParam, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int x; public int y; }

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

    private readonly Dispatcher _dispatcher;
    private readonly Func<bool> _shouldIntercept;
    private readonly Action _onRearSideButtonTap;
    private readonly LowLevelProc _mouseProc;
    private readonly LowLevelProc _kbdProc;
    private readonly Stopwatch _debounceClock = Stopwatch.StartNew();

    private IntPtr _mouseHookId = IntPtr.Zero;
    private IntPtr _kbdHookId = IntPtr.Zero;
    private long _lastTapMs = -1000;
    private bool _swallowNextMouseUp;
    private bool _swallowNextKeyUp;

    public MouseButtonHook(Dispatcher dispatcher, Func<bool> shouldIntercept, Action onRearSideButtonTap)
    {
        _dispatcher = dispatcher;
        _shouldIntercept = shouldIntercept;
        _onRearSideButtonTap = onRearSideButtonTap;
        _mouseProc = MouseHookCallback;
        _kbdProc = KeyboardHookCallback;
    }

    public void Install()
    {
        if (_mouseHookId == IntPtr.Zero)
            _mouseHookId = SetWindowsHookEx(WH_MOUSE_LL, _mouseProc, IntPtr.Zero, 0);
        if (_kbdHookId == IntPtr.Zero)
            _kbdHookId = SetWindowsHookEx(WH_KEYBOARD_LL, _kbdProc, IntPtr.Zero, 0);

        try
        {
            string logDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal");
            Directory.CreateDirectory(logDir);
            File.WriteAllText(
                Path.Combine(logDir, "hook_status.txt"),
                $"MOUSE_HOOK={_mouseHookId != IntPtr.Zero} (err={Marshal.GetLastWin32Error()}) | KBD_HOOK={_kbdHookId != IntPtr.Zero} | TIME={DateTime.Now:O}\n");
        }
        catch { }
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
                if (info.dwExtraInfo != DeskDiveMarker && info.vkCode == VK_BROWSER_BACK)
                {
                    bool isDown = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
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
        if (_mouseHookId != IntPtr.Zero) { UnhookWindowsHookEx(_mouseHookId); _mouseHookId = IntPtr.Zero; }
        if (_kbdHookId != IntPtr.Zero) { UnhookWindowsHookEx(_kbdHookId); _kbdHookId = IntPtr.Zero; }
    }
}
