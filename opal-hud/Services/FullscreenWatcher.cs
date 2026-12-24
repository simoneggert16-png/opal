using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace Opal.Services;

public sealed class FullscreenWatcher
{
    private static readonly HashSet<string> IgnoredClasses = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd",
        "Windows.UI.Core.CoreWindow", "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland", "Xaml_WindowedPopupClass", "ApplicationFrameWindow"
    };

    private static readonly HashSet<string> ShellOnlyClasses = new(StringComparer.OrdinalIgnoreCase)
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland"
    };

    private readonly uint _ownPid = (uint)Environment.ProcessId;
    private uint _cachedPid;
    private bool _cachedIsExplorer;

    private bool IsExplorerPid(uint pid)
    {
        if (pid == _cachedPid) return _cachedIsExplorer;
        bool isExp = false;
        try
        {
            using var proc = Process.GetProcessById((int)pid);
            isExp = string.Equals(proc.ProcessName, "explorer", StringComparison.OrdinalIgnoreCase);
        }
        catch { }
        _cachedPid = pid;
        _cachedIsExplorer = isExp;
        return isExp;
    }

    public bool IsFullscreenActive(IntPtr ownHwnd)
    {
        try
        {
            if (NativeMethods.SHQueryUserNotificationState(out var state) == 0)
            {
                if (state == NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_RUNNING_D3D_FULL_SCREEN ||
                    state == NativeMethods.QUERY_USER_NOTIFICATION_STATE.QUNS_PRESENTATION_MODE)
                {
                    return true;
                }
            }

            IntPtr fg = NativeMethods.GetForegroundWindow();
            if (fg == IntPtr.Zero || fg == ownHwnd || !NativeMethods.IsWindowVisible(fg)) return false;

            NativeMethods.GetWindowThreadProcessId(fg, out uint fgPid);
            if (fgPid == _ownPid || fgPid == 0) return false;

            var classBuf = new StringBuilder(128);
            NativeMethods.GetClassName(fg, classBuf, classBuf.Capacity);
            string cls = classBuf.ToString();
            if (ShellOnlyClasses.Contains(cls)) return false;

            if (IgnoredClasses.Contains(cls) && IsExplorerPid(fgPid))
            {
                return false;
            }

            IntPtr monitor = NativeMethods.MonitorFromWindow(fg, NativeMethods.MONITOR_DEFAULTTONEAREST);
            if (monitor == IntPtr.Zero) return false;

            var mi = new NativeMethods.MONITORINFO { cbSize = Marshal.SizeOf<NativeMethods.MONITORINFO>() };
            if (!NativeMethods.GetMonitorInfo(monitor, ref mi)) return false;
            if ((mi.dwFlags & NativeMethods.MONITORINFOF_PRIMARY) == 0) return false;
            if (!NativeMethods.GetWindowRect(fg, out var rect)) return false;

            const int tol = 4;
            bool coversFullMonitor =
                rect.Left <= mi.rcMonitor.Left + tol &&
                rect.Top <= mi.rcMonitor.Top + tol &&
                rect.Right >= mi.rcMonitor.Right - tol &&
                rect.Bottom >= mi.rcMonitor.Bottom - tol;

            bool coversTaskbarArea = mi.rcWork.Bottom < mi.rcMonitor.Bottom
                ? rect.Bottom >= mi.rcMonitor.Bottom - tol
                : coversFullMonitor;

            return coversFullMonitor && coversTaskbarArea;
        }
        catch
        {
            return false;
        }
    }
}
