using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace Opal.Services;

public sealed class FullscreenWatcher
{
    private static readonly HashSet<string> ShellOnlyClasses = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland",
        "Windows.UI.Core.CoreWindow", "Xaml_WindowedPopupClass"
    };

    private static readonly HashSet<string> IgnoredShellProcesses = new(StringComparer.OrdinalIgnoreCase)
    {
        "StartMenuExperienceHost",
        "SearchHost",
        "ShellExperienceHost",
        "ApplicationFrameHost",
        "explorer"
    };

    private readonly uint _ownPid = (uint)Environment.ProcessId;
    private readonly StringBuilder _classBuf = new(128);
    private uint _cachedPid;
    private bool _cachedIsIgnoredShell;

    private bool IsIgnoredShellProcess(uint pid)
    {
        if (pid == _cachedPid) return _cachedIsIgnoredShell;
        bool ignored = false;
        try
        {
            using var proc = Process.GetProcessById((int)pid);
            ignored = IgnoredShellProcesses.Contains(proc.ProcessName);
        }
        catch { }
        _cachedPid = pid;
        _cachedIsIgnoredShell = ignored;
        return ignored;
    }

    public bool IsFullscreenActive(IntPtr ownHwnd)
    {
        try
        {
            IntPtr fg = NativeMethods.GetForegroundWindow();
            if (fg == IntPtr.Zero || fg == ownHwnd || !NativeMethods.IsWindowVisible(fg) || NativeMethods.IsIconic(fg))
                return false;

            NativeMethods.GetWindowThreadProcessId(fg, out uint fgPid);
            if (fgPid == _ownPid || fgPid == 0) return false;

            _classBuf.Clear();
            NativeMethods.GetClassName(fg, _classBuf, _classBuf.Capacity);
            string cls = _classBuf.ToString();
            if (ShellOnlyClasses.Contains(cls)) return false;

            if (IsIgnoredShellProcess(fgPid)) return false;

            // Check primary monitor FIRST before honoring SHQueryUserNotificationState so
            // fullscreen games on a secondary monitor never hide the primary-monitor HUD.
            IntPtr monitor = NativeMethods.MonitorFromWindow(fg, NativeMethods.MONITOR_DEFAULTTONEAREST);
            if (monitor == IntPtr.Zero) return false;

            var mi = new NativeMethods.MONITORINFO { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFO>() };
            if (!NativeMethods.GetMonitorInfo(monitor, ref mi)) return false;
            if ((mi.dwFlags & NativeMethods.MONITORINFOF_PRIMARY) == 0) return false;

            if (NativeMethods.SHQueryUserNotificationState(out var state) == 0)
            {
                if (state == NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_RUNNING_D3D_FULL_SCREEN ||
                    state == NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_PRESENTATION_MODE)
                {
                    return true;
                }
            }

            NativeMethods.RECT rect;
            int hr = NativeMethods.DwmGetWindowAttribute(
                fg,
                NativeMethods.DWMWA_EXTENDED_FRAME_BOUNDS,
                out rect,
                Marshal.SizeOf<NativeMethods.RECT>());
            if (hr != 0 && !NativeMethods.GetWindowRect(fg, out rect))
                return false;

            const int tol = 4;

            // Exclude normal maximized bordered windows when the taskbar is auto-hidden (rcWork ~= rcMonitor).
            nint style = NativeMethods.GetWindowLongPtrSafe(fg, NativeMethods.GWL_STYLE);
            bool hasStandardFrame = (unchecked((uint)style) & (uint)(NativeMethods.WS_CAPTION | NativeMethods.WS_THICKFRAME)) != 0;
            bool workEqualsMonitor =
                Math.Abs(mi.rcWork.Left - mi.rcMonitor.Left) <= tol &&
                Math.Abs(mi.rcWork.Top - mi.rcMonitor.Top) <= tol &&
                Math.Abs(mi.rcWork.Right - mi.rcMonitor.Right) <= tol &&
                Math.Abs(mi.rcWork.Bottom - mi.rcMonitor.Bottom) <= tol;
            if (hasStandardFrame && workEqualsMonitor)
                return false;

            bool coversFullMonitor =
                rect.Left <= mi.rcMonitor.Left + tol &&
                rect.Top <= mi.rcMonitor.Top + tol &&
                rect.Right >= mi.rcMonitor.Right - tol &&
                rect.Bottom >= mi.rcMonitor.Bottom - tol;

            return coversFullMonitor;
        }
        catch
        {
            return false;
        }
    }
}
