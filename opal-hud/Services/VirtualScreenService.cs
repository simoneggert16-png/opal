using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Windows.Media.Imaging;

namespace Opal.Services;

/// <summary>
/// Manages Opal's isolated Virtual Screen mode so AI agents & Opal automations
/// can work in a background 1920x1080 workspace without stealing the user's
/// physical mouse cursor, keyboard focus, or primary monitors.
/// Supports:
///  1. Native Win32 Isolated Desktop (CreateDesktopW "OpalVirtualScreen")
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

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateDesktopW(
        string lpszDesktop, IntPtr lpszDevice, IntPtr pDevmode, uint dwFlags, uint dwDesiredAccess, IntPtr lpsa);

    [DllImport("user32.dll", SetLastError = true)]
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

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateProcessW(
        string? lpApplicationName,
        StringBuilder? lpCommandLine,
        IntPtr lpProcessAttributes,
        IntPtr lpThreadAttributes,
        bool bInheritHandles,
        uint dwCreationFlags,
        IntPtr lpEnvironment,
        string? lpCurrentDirectory,
        ref STARTUPINFO lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private IntPtr _hVirtualDesktop = IntPtr.Zero;
    private bool _isVirtualMode;
    private string _statusLine = "Idle · Ready to isolate background tasks";
    private string _activeUrlOrApp = "No background app active";

    public static string ModeConfigPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        ".config", "deskdive", "workspace_mode.json");

    public static string DataDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal", "VirtualScreen");

    public static string LiveFramePath => Path.Combine(DataDir, "live_frame.jpg");
    public static string StatusJsonPath => Path.Combine(DataDir, "status.json");

    public bool IsVirtualMode => _isVirtualMode;
    public bool IsNativeDesktopReady => _hVirtualDesktop != IntPtr.Zero;
    public string StatusLine => _statusLine;
    public string ActiveTarget => _activeUrlOrApp;

    public VirtualScreenService()
    {
        Directory.CreateDirectory(DataDir);
        _isVirtualMode = LoadPersistedMode();
        if (_isVirtualMode) EnsureVirtualDesktop();
    }

    public static bool LoadPersistedMode()
    {
        try
        {
            if (!File.Exists(ModeConfigPath)) return false;
            using var doc = JsonDocument.Parse(File.ReadAllText(ModeConfigPath, Encoding.UTF8));
            if (doc.RootElement.TryGetProperty("mode", out var m))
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
        }

        PersistMode(enabled);
    }

    public bool EnsureVirtualDesktop()
    {
        if (_hVirtualDesktop != IntPtr.Zero) return true;
        uint access = DESKTOP_READOBJECTS | DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU |
                      DESKTOP_HOOKCONTROL | DESKTOP_JOURNALRECORD | DESKTOP_JOURNALPLAYBACK |
                      DESKTOP_ENUMERATE | DESKTOP_WRITEOBJECTS | DESKTOP_SWITCHDESKTOP | GENERIC_ALL;
        _hVirtualDesktop = CreateDesktopW(VirtualDesktopName, IntPtr.Zero, IntPtr.Zero, 0, access, IntPtr.Zero);
        return _hVirtualDesktop != IntPtr.Zero;
    }

    /// <summary>
    /// Launches any Windows executable directly inside the isolated Win32 Virtual Desktop
    /// so it never steals focus or appears on the user's physical monitors.
    /// </summary>
    public bool LaunchOnVirtualDesktop(string commandLine)
    {
        if (!EnsureVirtualDesktop()) return false;
        var si = new STARTUPINFO
        {
            cb = Marshal.SizeOf<STARTUPINFO>(),
            lpDesktop = $"WinSta0\\{VirtualDesktopName}"
        };
        var cmd = new StringBuilder(commandLine);
        bool ok = CreateProcessW(
            null, cmd, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref si, out var pi);
        if (ok)
        {
            _activeUrlOrApp = commandLine;
            _statusLine = $"Running on {VirtualDesktopName} (PID {pi.dwProcessId})";
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
        return ok;
    }

    /// <summary>
    /// Reads the latest frame rendered by Opal's Virtual Screen daemon (Playwright or Win32 PrintWindow).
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
                using var doc = JsonDocument.Parse(File.ReadAllText(StatusJsonPath, Encoding.UTF8));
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

        BitmapSource? bmp = null;
        try
        {
            if (File.Exists(LiveFramePath))
            {
                byte[] bytes = File.ReadAllBytes(LiveFramePath);
                if (bytes.Length > 256)
                {
                    using var ms = new MemoryStream(bytes);
                    var bi = new BitmapImage();
                    bi.BeginInit();
                    bi.CacheOption = BitmapCacheOption.OnLoad;
                    bi.StreamSource = ms;
                    bi.EndInit();
                    bi.Freeze();
                    bmp = bi;
                }
            }
        }
        catch { }

        return (bmp, status, target, fps);
    }

    private static void PersistMode(bool virtualMode)
    {
        try
        {
            string? dir = Path.GetDirectoryName(ModeConfigPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            var payload = new
            {
                mode = virtualMode ? "virtual" : "live",
                virtual_desktop = VirtualDesktopName,
                live_frame = LiveFramePath,
                updated_utc = DateTime.UtcNow.ToString("O")
            };
            string json = JsonSerializer.Serialize(payload, new JsonSerializerOptions { WriteIndented = true });
            string tmp = ModeConfigPath + ".tmp";
            File.WriteAllText(tmp, json + "\n", new UTF8Encoding(false));
            File.Move(tmp, ModeConfigPath, overwrite: true);
        }
        catch { }
    }

    public void Dispose()
    {
        if (_hVirtualDesktop != IntPtr.Zero)
        {
            try { CloseDesktop(_hVirtualDesktop); } catch { }
            _hVirtualDesktop = IntPtr.Zero;
        }
    }
}
