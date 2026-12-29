using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Input;
using System.Windows.Threading;
using Opal.Services;

namespace Opal;

public partial class VirtualScreenWindow : Window
{
    private const string DefaultLoginUrl = "https://opalbridge.ch";

    private readonly VirtualScreenService _service;
    private readonly DispatcherTimer _pollTimer;
    private readonly object _loginProcLock = new();
    private Process? _loginProcess;
    private int _pollInFlight;
    private bool _closed;

    public VirtualScreenWindow(VirtualScreenService service)
    {
        _service = service;
        InitializeComponent();

        _pollTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(180) };
        _pollTimer.Tick += OnPollTick;
        IsVisibleChanged += (_, _) =>
        {
            if (IsVisible && !_closed)
            {
                OnPollTick(null, EventArgs.Empty);
                _pollTimer.Start();
            }
            else
            {
                _pollTimer.Stop();
                LiveFrameImage.Source = null;
            }
        };
    }

    protected override void OnClosed(EventArgs e)
    {
        _closed = true;
        _pollTimer.Stop();
        LiveFrameImage.Source = null;
        DisposeLoginProcessHandle();
        base.OnClosed(e);
    }

    private void OnPollTick(object? sender, EventArgs e)
    {
        if (_closed || !IsVisible) return;
        if (Interlocked.Exchange(ref _pollInFlight, 1) != 0) return;

        _ = Task.Run(() =>
        {
            try
            {
                var (frame, status, target, fps) = _service.ReadLatestFrame();
                bool frameFileExists = File.Exists(VirtualScreenService.LiveFramePath);

                _ = Dispatcher.BeginInvoke(() =>
                {
                    if (_closed || !IsVisible) return;
                    StatusFooterText.Text = status;
                    TargetUrlText.Text = target;
                    ResBadge.Text = fps > 0 ? $"1920 × 1080 · {fps} FPS" : "1920 × 1080 · Background";

                    if (frame is not null)
                    {
                        LiveFrameImage.Source = frame;
                        EmptyPlaceholder.Visibility = Visibility.Collapsed;
                    }
                    else if (!frameFileExists)
                    {
                        // Only revert to placeholder when the frame file genuinely does not exist
                        LiveFrameImage.Source = null;
                        EmptyPlaceholder.Visibility = Visibility.Visible;
                    }
                }, DispatcherPriority.Background);
            }
            catch { }
            finally
            {
                Interlocked.Exchange(ref _pollInFlight, 0);
            }
        });
    }

    private void OnDragBarMouseDown(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed)
            try { DragMove(); } catch { }
    }

    private void OnOpenInteractiveLoginClick(object sender, RoutedEventArgs e)
    {
        try
        {
            lock (_loginProcLock)
            {
                if (_loginProcess is not null)
                {
                    if (!_loginProcess.HasExited)
                    {
                        StatusFooterText.Text = "Interactive Virtual Browser is already open — close it before opening another";
                        return;
                    }
                    _loginProcess.Dispose();
                    _loginProcess = null;
                }
            }

            string? script = ResolveVScreenScript();
            if (script is null)
            {
                StatusFooterText.Text = "Virtual Screen daemon script (opal_vscreen_daemon.py) not found";
                return;
            }

            string? pythonExe = ResolvePythonExe();
            if (pythonExe is null)
            {
                StatusFooterText.Text = "Python interpreter not found — install Python 3 to open the Virtual Browser";
                return;
            }

            string targetUrl = SanitizeTargetHttpUrl(TargetUrlText.Text, _service.ActiveTarget);

            var psi = new ProcessStartInfo
            {
                FileName = pythonExe,
                UseShellExecute = false,
                CreateNoWindow = true
            };
            psi.ArgumentList.Add(script);
            psi.ArgumentList.Add("login");
            psi.ArgumentList.Add("--url");
            psi.ArgumentList.Add(targetUrl);

            var proc = Process.Start(psi);
            if (proc is null)
            {
                StatusFooterText.Text = "Could not start Virtual Browser process";
                return;
            }

            proc.EnableRaisingEvents = true;
            proc.Exited += (_, _) =>
            {
                lock (_loginProcLock)
                {
                    if (ReferenceEquals(_loginProcess, proc))
                    {
                        _loginProcess = null;
                    }
                }
                try { proc.Dispose(); } catch { }
            };

            lock (_loginProcLock)
            {
                _loginProcess = proc;
            }

            StatusFooterText.Text = "Interactive Virtual Browser opened — sign in once, then close it for background mode";
        }
        catch (Exception ex)
        {
            StatusFooterText.Text = $"Could not launch Virtual Browser: {ex.Message}";
        }
    }

    private void DisposeLoginProcessHandle()
    {
        lock (_loginProcLock)
        {
            if (_loginProcess is not null)
            {
                try { _loginProcess.Dispose(); } catch { }
                _loginProcess = null;
            }
        }
    }

    private static string SanitizeTargetHttpUrl(params string?[] candidates)
    {
        foreach (string? raw in candidates)
        {
            if (string.IsNullOrWhiteSpace(raw)) continue;
            string trimmed = raw.Trim();
            if (trimmed.Contains('\r') || trimmed.Contains('\n')) continue;
            if (Uri.TryCreate(trimmed, UriKind.Absolute, out var uri)
                && (uri.Scheme.Equals(Uri.UriSchemeHttp, StringComparison.OrdinalIgnoreCase)
                    || uri.Scheme.Equals(Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase)))
            {
                return uri.AbsoluteUri;
            }
        }
        return DefaultLoginUrl;
    }

    private static string? ResolveVScreenScript()
    {
        string baseDir = AppContext.BaseDirectory;
        var candidates = new List<string>
        {
            Path.Combine(baseDir, "scripts", "opal_vscreen_daemon.py"),
            Path.Combine(baseDir, "opal_vscreen_daemon.py"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "opal_vscreen_daemon.py"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "scripts", "opal_vscreen_daemon.py")
        };

        // Walk up from AppContext.BaseDirectory (handles bin/Release/net10.0-windows... layouts without hardcoded developer paths)
        DirectoryInfo? dir = new DirectoryInfo(baseDir);
        for (int depth = 0; depth < 6 && dir is not null; depth++, dir = dir.Parent)
        {
            candidates.Add(Path.Combine(dir.FullName, "scripts", "opal_vscreen_daemon.py"));
        }

        return candidates.FirstOrDefault(File.Exists);
    }

    private static string? ResolvePythonExe()
    {
        static bool IsValidPython(string? path)
        {
            if (string.IsNullOrWhiteSpace(path)) return false;
            if (path.Contains(@"\Microsoft\WindowsApps\", StringComparison.OrdinalIgnoreCase)) return false;
            try
            {
                var fi = new FileInfo(path);
                return fi.Exists && fi.Length > 0;
            }
            catch
            {
                return false;
            }
        }

        string? envPython = Environment.GetEnvironmentVariable("OPAL_PYTHON");
        if (IsValidPython(envPython)) return envPython;

        string? venv = Environment.GetEnvironmentVariable("VIRTUAL_ENV");
        if (!string.IsNullOrWhiteSpace(venv))
        {
            string venvPy = Path.Combine(venv, "Scripts", "python.exe");
            if (IsValidPython(venvPy)) return venvPy;
        }

        string? pathEnv = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrWhiteSpace(pathEnv))
        {
            foreach (string rawDir in pathEnv.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                string dir = rawDir.Trim().Trim('"');
                if (string.IsNullOrWhiteSpace(dir)) continue;
                string py = Path.Combine(dir, "python.exe");
                if (IsValidPython(py)) return py;
            }
        }

        string[] roots =
        {
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Python"),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86)
        };
        foreach (string root in roots)
        {
            if (string.IsNullOrWhiteSpace(root) || !Directory.Exists(root)) continue;
            try
            {
                foreach (string pyDir in Directory.EnumerateDirectories(root, "Python3*").OrderByDescending(x => x, StringComparer.OrdinalIgnoreCase))
                {
                    string py = Path.Combine(pyDir, "python.exe");
                    if (IsValidPython(py)) return py;
                }
            }
            catch { }
        }

        return null;
    }

    private void OnHideClick(object sender, RoutedEventArgs e)
    {
        _pollTimer.Stop();
        LiveFrameImage.Source = null;
        Hide();
    }
}
