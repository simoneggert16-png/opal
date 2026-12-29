using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Windows.Media.Imaging;

namespace Opal.Services;

/// <summary>
/// Manages Opal's isolated Virtual Screen mode so AI agents &amp; Opal automations
/// can work in a background 1920x1080 workspace without stealing the user's
/// physical mouse cursor, keyboard focus, or primary monitors.
/// Supports:
///  1. Native Win32 Isolated Desktop (CreateDesktopW "OpalVirtualScreen") + Kill-on-Close Job Object
///  2. Ultra-fast Background Playwright Virtual Browser Screen (1920x1080, persistent profile)
/// </summary>
public sealed class VirtualScreenService : IDisposable
{
    public const string VirtualDesktopName = "OpalVirtualScreen";

    private const uint DESKTOP_READOBJECTS = 0x0001;
    private const uint DESKTOP_CREATEWINDOW = 0x0002;
    private const uint DESKTOP_CREATEMENU = 0x0004;
    private const uint DESKTOP_HOOKCONTROL = 0x0008;
    private const uint DESKTOP_JOURNALRECORD = 0x0010;
    private const uint DESKTOP_JOURNALPLAYBACK = 0x0020;
    private const uint DESKTOP_ENUMERATE = 0x0040;
    private const uint DESKTOP_WRITEOBJECTS = 0x0080;
    private const uint DESKTOP_SWITCHDESKTOP = 0x0100;
    private const uint GENERIC_ALL = 0x10000000;

    private const uint CREATE_SUSPENDED = 0x00000004;
    private const int JobObjectBasicAccountingInformation = 1;
    private const int JobObjectExtendedLimitInformation = 9;
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateDesktopW(
        string lpszDesktop, IntPtr lpszDevice, IntPtr pDevmode, uint dwFlags, uint dwDesiredAccess, IntPtr lpsa);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseDesktop(IntPtr hDesktop);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFO
    {
        public int cb;
        public string? lpReserved;
        public string? lpDesktop;
        public string? lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2;
        public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION
    {
        public IntPtr hProcess, hThread;
        public int dwProcessId, dwThreadId;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_ACCOUNTING_INFORMATION
    {
        public long TotalUserTime;
        public long TotalKernelTime;
        public long ThisPeriodTotalUserTime;
        public long ThisPeriodTotalKernelTime;
        public uint TotalPageFaultCount;
        public uint TotalProcesses;
        public uint ActiveProcesses;
        public uint TotalTerminatedProcesses;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateProcessW(
        string? lpApplicationName,
        StringBuilder? lpCommandLine,
        IntPtr lpProcessAttributes,
        IntPtr lpThreadAttributes,
        [MarshalAs(UnmanagedType.Bool)] bool bInheritHandles,
        uint dwCreationFlags,
        IntPtr lpEnvironment,
        string? lpCurrentDirectory,
        ref STARTUPINFO lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint ResumeThread(IntPtr hThread);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObjectW(IntPtr lpJobAttributes, string? lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetInformationJobObject(
        IntPtr hJob, int infoType, ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION lpJobObjectInfo, uint cbJobObjectInfoLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryInformationJobObject(
        IntPtr hJob, int infoType, out JOBOBJECT_BASIC_ACCOUNTING_INFORMATION lpJobObjectInfo, uint cbJobObjectInfoLength, out uint lpReturnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr hObject);

    private readonly object _desktopLock = new();
    private readonly object _frameCacheLock = new();
    private IntPtr _hVirtualDesktop = IntPtr.Zero;
    private IntPtr _hJob = IntPtr.Zero;
    private bool _disposed;
    private volatile bool _isVirtualMode;
    private volatile string _statusLine = "Idle · Ready to isolate background tasks";
    private volatile string _activeUrlOrApp = "No background app active";

    private DateTime _cachedFrameWriteUtc = DateTime.MinValue;
    private long _cachedFrameLength = -1;
    private BitmapSource? _cachedFrame;

    public static string ModeConfigPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        ".config", "deskdive", "workspace_mode.json");

    public static string DataDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal", "VirtualScreen");

    public static string LiveFramePath => Path.Combine(DataDir, "live_frame.jpg");
    public static string StatusJsonPath => Path.Combine(DataDir, "status.json");

    public bool IsVirtualMode => _isVirtualMode;
    public bool IsNativeDesktopReady
    {
        get
        {
            lock (_desktopLock)
            {
                return _hVirtualDesktop != IntPtr.Zero;
            }
        }
    }
    public string StatusLine => _statusLine;
    public string ActiveTarget => _activeUrlOrApp;

    public VirtualScreenService()
    {
        if (!OpalSecurity.HardenUserDirectory(DataDir))
            Directory.CreateDirectory(DataDir);
        _isVirtualMode = LoadPersistedMode();
        if (_isVirtualMode) EnsureVirtualDesktop();
    }

    public static bool LoadPersistedMode()
    {
        try
        {
            if (!File.Exists(ModeConfigPath)) return false;
            using var fs = new FileStream(ModeConfigPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var doc = JsonDocument.Parse(fs);
            if (doc.RootElement.TryGetProperty("mode", out var m) && m.ValueKind == JsonValueKind.String)
                return string.Equals(m.GetString(), "virtual", StringComparison.OrdinalIgnoreCase);
        }
        catch { }
        return false;
    }

    public void SetVirtualMode(bool enabled)
    {
        _isVirtualMode = enabled;
        if (enabled)
        {
            EnsureVirtualDesktop();
            _statusLine = IsNativeDesktopReady
                ? "Virtual Screen active · Your mouse & screen stay 100% free"
                : "Virtual Browser workspace active · Background mode";
        }
        else
        {
            _statusLine = "Live Screen Co-Pilot · Acting directly on your monitors";
            CloseDesktopIfIdle();
        }

        PersistMode(enabled);
    }

    public bool EnsureVirtualDesktop()
    {
        lock (_desktopLock)
        {
            if (_disposed) return false;
            if (_hVirtualDesktop != IntPtr.Zero) return true;
            uint access = DESKTOP_READOBJECTS | DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU |
                          DESKTOP_HOOKCONTROL | DESKTOP_JOURNALRECORD | DESKTOP_JOURNALPLAYBACK |
                          DESKTOP_ENUMERATE | DESKTOP_WRITEOBJECTS | DESKTOP_SWITCHDESKTOP | GENERIC_ALL;
            _hVirtualDesktop = CreateDesktopW(VirtualDesktopName, IntPtr.Zero, IntPtr.Zero, 0, access, IntPtr.Zero);
            return _hVirtualDesktop != IntPtr.Zero;
        }
    }

    private IntPtr EnsureJobObjectUnlocked()
    {
        if (_hJob != IntPtr.Zero) return _hJob;
        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job == IntPtr.Zero) return IntPtr.Zero;

        var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, ref info, (uint)Marshal.SizeOf<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()))
        {
            CloseHandle(job);
            return IntPtr.Zero;
        }
        _hJob = job;
        return _hJob;
    }

    private bool HasActiveDesktopProcessesUnlocked()
    {
        if (_hJob == IntPtr.Zero) return false;
        if (QueryInformationJobObject(
            _hJob,
            JobObjectBasicAccountingInformation,
            out var acct,
            (uint)Marshal.SizeOf<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>(),
            out _))
        {
            return acct.ActiveProcesses > 0;
        }
        return false;
    }

    private void CloseDesktopIfIdle()
    {
        lock (_desktopLock)
        {
            if (_hVirtualDesktop == IntPtr.Zero) return;
            if (HasActiveDesktopProcessesUnlocked()) return;
            try { CloseDesktop(_hVirtualDesktop); } catch { }
            _hVirtualDesktop = IntPtr.Zero;
        }
    }

    /// <summary>
    /// Launches any Windows executable directly inside the isolated Win32 Virtual Desktop
    /// attached to a kill-on-close Job Object so it never steals focus or orphans background processes.
    /// </summary>
    public bool LaunchOnVirtualDesktop(string commandLine)
    {
        if (string.IsNullOrWhiteSpace(commandLine)) return false;

        lock (_desktopLock)
        {
            if (_disposed) return false;
            if (_hVirtualDesktop == IntPtr.Zero && !EnsureVirtualDesktop()) return false;

            IntPtr hJob = EnsureJobObjectUnlocked();
            var si = new STARTUPINFO
            {
                cb = Marshal.SizeOf<STARTUPINFO>(),
                lpDesktop = $"WinSta0\\{VirtualDesktopName}"
            };
            var cmd = new StringBuilder(commandLine);
            bool ok = CreateProcessW(
                null, cmd, IntPtr.Zero, IntPtr.Zero, false, CREATE_SUSPENDED, IntPtr.Zero, null, ref si, out var pi);
            if (!ok) return false;

            try
            {
                if (hJob != IntPtr.Zero)
                    AssignProcessToJobObject(hJob, pi.hProcess);
                ResumeThread(pi.hThread);
                _activeUrlOrApp = commandLine;
                _statusLine = $"Running on {VirtualDesktopName} (PID {pi.dwProcessId})";
                return true;
            }
            finally
            {
                if (pi.hThread != IntPtr.Zero) CloseHandle(pi.hThread);
                if (pi.hProcess != IntPtr.Zero) CloseHandle(pi.hProcess);
            }
        }
    }

    /// <summary>
    /// Reads the latest frame rendered by Opal's Virtual Screen daemon (Playwright or Win32 PrintWindow).
    /// Safe to invoke from a background thread; caches unchanged frames and retains the last valid frame on transient file locks.
    /// </summary>
    public (BitmapSource? Frame, string Status, string Target, int Fps) ReadLatestFrame()
    {
        string status = _statusLine;
        string target = _activeUrlOrApp;
        int fps = 0;

        try
        {
            if (File.Exists(StatusJsonPath))
            {
                using var fs = new FileStream(StatusJsonPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                using var doc = JsonDocument.Parse(fs);
                var root = doc.RootElement;
                if (root.TryGetProperty("status", out var s) && s.ValueKind == JsonValueKind.String)
                    status = s.GetString() ?? status;
                if (root.TryGetProperty("target", out var t) && t.ValueKind == JsonValueKind.String)
                    target = t.GetString() ?? target;
                if (root.TryGetProperty("fps", out var f) && f.TryGetInt32(out int fv))
                    fps = fv;
            }
        }
        catch { }

        BitmapSource? bmp;
        lock (_frameCacheLock)
        {
            bmp = _cachedFrame;
            try
            {
                if (!File.Exists(LiveFramePath))
                {
                    _cachedFrame = null;
                    _cachedFrameWriteUtc = DateTime.MinValue;
                    _cachedFrameLength = -1;
                    return (null, status, target, fps);
                }

                var fi = new FileInfo(LiveFramePath);
                if (_cachedFrame is not null && fi.LastWriteTimeUtc == _cachedFrameWriteUtc && fi.Length == _cachedFrameLength)
                {
                    return (_cachedFrame, status, target, fps);
                }

                if (fi.Length > 256)
                {
                    using var fs = new FileStream(LiveFramePath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                    using var ms = new MemoryStream((int)Math.Min(fi.Length, 16 * 1024 * 1024));
                    fs.CopyTo(ms);
                    if (ms.Length > 256)
                    {
                        ms.Position = 0;
                        var bi = new BitmapImage();
                        bi.BeginInit();
                        bi.CacheOption = BitmapCacheOption.OnLoad;
                        bi.StreamSource = ms;
                        bi.EndInit();
                        bi.Freeze();

                        _cachedFrame = bi;
                        _cachedFrameWriteUtc = fi.LastWriteTimeUtc;
                        _cachedFrameLength = fi.Length;
                        bmp = bi;
                    }
                }
            }
            catch
            {
                // Transient write/replace race — retain previous cached frame to prevent placeholder flicker
                bmp = _cachedFrame;
            }
        }

        return (bmp, status, target, fps);
    }

    private static void PersistMode(bool virtualMode)
    {
        string tmp = $"{ModeConfigPath}.{Guid.NewGuid():N}.tmp";
        try
        {
            string? dir = Path.GetDirectoryName(ModeConfigPath);
            if (!string.IsNullOrEmpty(dir))
            {
                if (!OpalSecurity.HardenUserDirectory(dir))
                    Directory.CreateDirectory(dir);
            }
            var payload = new
            {
                mode = virtualMode ? "virtual" : "live",
                virtual_desktop = VirtualDesktopName,
                live_frame = LiveFramePath,
                updated_utc = DateTime.UtcNow.ToString("O")
            };
            string json = JsonSerializer.Serialize(payload, new JsonSerializerOptions { WriteIndented = true });
            File.WriteAllText(tmp, json + "\n", new UTF8Encoding(false));
            OpalSecurity.HardenUserFile(tmp);
            File.Move(tmp, ModeConfigPath, overwrite: true);
            OpalSecurity.HardenUserFile(ModeConfigPath);
        }
        catch
        {
            try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
        }
    }

    public void Dispose()
    {
        lock (_desktopLock)
        {
            if (_disposed) return;
            _disposed = true;
            if (_hJob != IntPtr.Zero)
            {
                try { CloseHandle(_hJob); } catch { }
                _hJob = IntPtr.Zero;
            }
            if (_hVirtualDesktop != IntPtr.Zero)
            {
                try { CloseDesktop(_hVirtualDesktop); } catch { }
                _hVirtualDesktop = IntPtr.Zero;
            }
        }
        lock (_frameCacheLock)
        {
            _cachedFrame = null;
        }
    }
}
