using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace OpalReleaseStudio;

public sealed record ReleaseRow(string TagName, string Title, string MetaLine, string Url);

public partial class MainWindow : Window
{
    private static readonly Regex SemVerRegex = new(@"^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$", RegexOptions.Compiled);
    private readonly string _repoRoot;
    private readonly bool _previewMode;
    private readonly ObservableCollection<ReleaseRow> _releases = new();
    private string _currentVersion = "2.0.0";
    private Process? _activeReleaseProc;
    private bool _isRunning;
    private int _stepProgress;
    private bool _versionManuallyEdited;
    private bool _suppressVersionDirtyFlag;

    public MainWindow(bool previewMode = false)
    {
        InitializeComponent();
        _previewMode = previewMode;
        _repoRoot = ResolveRepoRoot();
        TxtRepoPath.Text = _repoRoot;
        ReleasesList.ItemsSource = _releases;

        // Clamp window cleanly to work area on scaled laptops
        var wa = SystemParameters.WorkArea;
        Width = Math.Min(1060, wa.Width - 24);
        Height = Math.Min(700, wa.Height - 24);

        SwitchTab("Pipeline");

        if (previewMode)
        {
            TxtLocalVerBadge.Text = "v2.0.0";
            SetVersionTextProgrammatically("2.0.1");
            TxtGitBranch.Text = "main";
            TxtGitStatus.Text = "Clean (0 dirty)";
            TxtLiveRelease.Text = "v2.0.0 (Live)";
            TxtGhAuth.Text = "simoneggert16-png ✓";
            _releases.Add(new ReleaseRow("v2.0.0", "Opal v2.0.0 — Hardened Release", "Stable · 2026-12-30 · x64 + ARM64 + x86 + SHA256SUMS", "https://github.com/simoneggert16-png/opal/releases/tag/v2.0.0"));
            _releases.Add(new ReleaseRow("v1.7.0", "Opal v1.7.0", "Stable · 2026-12-23 · Legacy x64", "https://github.com/simoneggert16-png/opal/releases/tag/v1.7.0"));
            UpdateCtaLabel();
        }
        else
        {
            Loaded += async (_, _) => await RefreshAllStatusAsync();
        }
    }

    protected override void OnClosed(EventArgs e)
    {
        KillActiveReleaseProcess();
        base.OnClosed(e);
    }

    private static string ResolveRepoRoot()
    {
        string? envRoot = Environment.GetEnvironmentVariable("OPAL_REPO_ROOT");
        if (!string.IsNullOrWhiteSpace(envRoot) && HasReleaseScript(envRoot))
        {
            return Path.GetFullPath(envRoot);
        }

        foreach (string startDir in new[] { AppContext.BaseDirectory, Environment.CurrentDirectory })
        {
            string? found = FindRepoRootUpwards(startDir);
            if (found is not null)
            {
                return found;
            }
        }

        string profileFallback = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            ".gemini", "antigravity", "scratch", "OpalRepo");
        if (HasReleaseScript(profileFallback))
        {
            return Path.GetFullPath(profileFallback);
        }

        return Path.GetFullPath(Environment.CurrentDirectory);
    }

    private static string? FindRepoRootUpwards(string startDir)
    {
        if (string.IsNullOrWhiteSpace(startDir)) return null;
        try
        {
            var dir = new DirectoryInfo(Path.GetFullPath(startDir));
            for (int i = 0; i < 8 && dir is not null; i++)
            {
                if (HasReleaseScript(dir.FullName)) return dir.FullName;
                dir = dir.Parent;
            }
        }
        catch { }
        return null;
    }

    private static bool HasReleaseScript(string root) =>
        File.Exists(Path.Combine(root, "scripts", "opal-release.ps1"));

    private void SetVersionTextProgrammatically(string value)
    {
        _suppressVersionDirtyFlag = true;
        try
        {
            TxtVersion.Text = value;
        }
        finally
        {
            _suppressVersionDirtyFlag = false;
        }
    }

    private void OnTitleDrag(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed)
        {
            try { DragMove(); } catch { }
        }
    }

    private void OnMinimizeClick(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void OnCloseClick(object sender, RoutedEventArgs e)
    {
        if (_isRunning)
        {
            var r = MessageBox.Show("A release pipeline is currently running. Cancel it and close?",
                "Opal Release Studio", MessageBoxButton.YesNo, MessageBoxImage.Warning);
            if (r != MessageBoxResult.Yes) return;
            KillActiveReleaseProcess();
        }
        Close();
    }

    private void OnSelectTab(object sender, RoutedEventArgs e)
    {
        if (sender is Button btn && btn.Tag is string tab) SwitchTab(tab);
    }

    private void SwitchTab(string tab)
    {
        bool isPipe = string.Equals(tab, "Pipeline", StringComparison.OrdinalIgnoreCase);
        PanelPipeline.Visibility = isPipe ? Visibility.Visible : Visibility.Collapsed;
        PanelReleases.Visibility = isPipe ? Visibility.Collapsed : Visibility.Visible;

        ApplyTabStyle(BtnTabPipeline, isPipe);
        ApplyTabStyle(BtnTabReleases, !isPipe);
    }

    private static void ApplyTabStyle(Button btn, bool active)
    {
        btn.Background = active
            ? new SolidColorBrush(Color.FromRgb(0xFF, 0xFF, 0xFF))
            : Brushes.Transparent;
        btn.Foreground = active
            ? new SolidColorBrush(Color.FromRgb(0x09, 0x0A, 0x0F))
            : new SolidColorBrush(Color.FromRgb(0xA1, 0xA1, 0xA6));
        btn.FontWeight = active ? FontWeights.SemiBold : FontWeights.Medium;
    }

    private async void OnRefreshStatusClick(object sender, RoutedEventArgs e) => await RefreshAllStatusAsync();

    private async Task RefreshAllStatusAsync()
    {
        try
        {
            // 1. Read local version from opal-hud/Opal.csproj
            string csproj = Path.Combine(_repoRoot, "opal-hud", "Opal.csproj");
            if (File.Exists(csproj))
            {
                string raw = await File.ReadAllTextAsync(csproj);
                var m = Regex.Match(raw, @"<Version>(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)</Version>");
                if (m.Success)
                {
                    _currentVersion = m.Groups[1].Value;
                    TxtLocalVerBadge.Text = $"v{_currentVersion}";
                }
            }

            // 2. Git branch, status, tags & GitHub status
            var branchTask = RunCaptureAsync("git", new[] { "-C", _repoRoot, "rev-parse", "--abbrev-ref", "HEAD" });
            var statusTask = RunCaptureAsync("git", new[] { "-C", _repoRoot, "status", "--porcelain" });
            var tagsTask = RunCaptureAsync("git", new[] { "-C", _repoRoot, "tag", "-l" });
            var ghAuthTask = RunCaptureAsync("gh", new[] { "auth", "status" });
            var ghRelTask = RunCaptureAsync("gh", new[]
            {
                "release", "list", "--repo", "simoneggert16-png/opal", "--limit", "20",
                "--json", "tagName,name,isPrerelease,isDraft,publishedAt,url"
            });

            await Task.WhenAll(branchTask, statusTask, tagsTask, ghAuthTask, ghRelTask);

            var branchRes = await branchTask;
            TxtGitBranch.Text = branchRes.ExitCode == 0 && !string.IsNullOrWhiteSpace(branchRes.StdOut)
                ? branchRes.StdOut.Trim()
                : "unknown";

            var statusRes = await statusTask;
            if (statusRes.ExitCode == 0)
            {
                int dirtyCount = statusRes.StdOut
                    .Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries)
                    .Length;
                TxtGitStatus.Text = dirtyCount == 0 ? "Clean (0 dirty)" : $"{dirtyCount} modified";
                TxtGitStatus.Foreground = dirtyCount == 0
                    ? new SolidColorBrush(Color.FromRgb(0xF4, 0xF4, 0xF5))
                    : new SolidColorBrush(Color.FromRgb(0xFD, 0xE6, 0x8A));
            }

            string currentTag = $"v{_currentVersion}";
            bool hasLocalTag = false;
            var tagsRes = await tagsTask;
            if (tagsRes.ExitCode == 0 && !string.IsNullOrWhiteSpace(tagsRes.StdOut))
            {
                hasLocalTag = tagsRes.StdOut
                    .Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                    .Any(t => string.Equals(t, currentTag, StringComparison.OrdinalIgnoreCase));
            }

            var authRes = await ghAuthTask;
            string combinedAuth = authRes.StdOut + "\n" + authRes.StdErr;
            var acctMatch = Regex.Match(combinedAuth, @"account\s+([A-Za-z0-9_-]+)");
            TxtGhAuth.Text = authRes.ExitCode == 0
                ? (acctMatch.Success ? $"{acctMatch.Groups[1].Value} ✓" : "Logged in ✓")
                : "Not signed in";

            var relRes = await ghRelTask;
            bool hasPublishedCurrentRelease = false;
            _releases.Clear();
            if (relRes.ExitCode == 0 && !string.IsNullOrWhiteSpace(relRes.StdOut))
            {
                using var doc = JsonDocument.Parse(relRes.StdOut);
                string? latestTag = null;
                foreach (var el in doc.RootElement.EnumerateArray())
                {
                    string tag = el.TryGetProperty("tagName", out var t) ? (t.GetString() ?? "") : "";
                    string name = el.TryGetProperty("name", out var n) ? (n.GetString() ?? tag) : tag;
                    bool isPre = el.TryGetProperty("isPrerelease", out var pr) && pr.ValueKind == JsonValueKind.True;
                    bool isDraft = el.TryGetProperty("isDraft", out var dr) && dr.ValueKind == JsonValueKind.True;
                    string pub = el.TryGetProperty("publishedAt", out var pa) ? (pa.GetString() ?? "") : "";
                    string url = el.TryGetProperty("url", out var u) ? (u.GetString() ?? "") : "";

                    string dateShort = DateTimeOffset.TryParse(pub, out var dt) ? dt.ToLocalTime().ToString("yyyy-MM-dd HH:mm") : "Draft";
                    string channel = isDraft ? "Draft" : (isPre ? "Pre-Release" : "Stable");
                    if (latestTag is null && !isDraft) latestTag = tag;
                    if (!isDraft && string.Equals(tag, currentTag, StringComparison.OrdinalIgnoreCase))
                    {
                        hasPublishedCurrentRelease = true;
                    }
                    _releases.Add(new ReleaseRow(tag, string.IsNullOrWhiteSpace(name) ? tag : name, $"{channel} · {dateShort}", url));
                }
                TxtLiveRelease.Text = latestTag ?? "None published";
            }
            else
            {
                TxtLiveRelease.Text = "Unavailable";
            }

            // Default smartly: keep current repo version until its git tag / published GitHub release exists.
            if (!_versionManuallyEdited || string.IsNullOrWhiteSpace(TxtVersion.Text))
            {
                bool currentVersionReleased = hasLocalTag || hasPublishedCurrentRelease;
                string defaultVer = currentVersionReleased ? BumpVersion(_currentVersion, "patch") : _currentVersion;
                SetVersionTextProgrammatically(defaultVer);
            }

            UpdateCtaLabel();
        }
        catch (Exception ex)
        {
            AppendConsole($"[WARN] Status refresh error: {ex.Message}");
        }
    }

    private void OnBumpClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string kind)
        {
            TxtVersion.Text = BumpVersion(_currentVersion, kind);
        }
    }

    private static string BumpVersion(string cur, string kind)
    {
        string core = cur.Split('-')[0];
        var parts = core.Split('.');
        int mj = parts.Length > 0 && int.TryParse(parts[0], out var a) ? a : 2;
        int mn = parts.Length > 1 && int.TryParse(parts[1], out var b) ? b : 0;
        int pt = parts.Length > 2 && int.TryParse(parts[2], out var c) ? c : 0;
        return kind switch
        {
            "major" => $"{mj + 1}.0.0",
            "minor" => $"{mj}.{mn + 1}.0",
            _ => $"{mj}.{mn}.{pt + 1}"
        };
    }

    private void OnVersionTextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_suppressVersionDirtyFlag)
        {
            _versionManuallyEdited = true;
        }
        UpdateCtaLabel();
    }
    private void OnOptionChanged(object sender, RoutedEventArgs e) => UpdateCtaLabel();

    private void UpdateCtaLabel()
    {
        if (!IsLoaded && !_previewMode) return;
        string v = (TxtVersion.Text ?? "").Trim().TrimStart('v', 'V');
        bool valid = SemVerRegex.IsMatch(v);
        TxtTagPreview.Text = valid ? $"Tag: v{v}" : "Invalid SemVer";
        TxtTagPreview.Foreground = valid
            ? new SolidColorBrush(Color.FromRgb(0x7D, 0xD3, 0xFC))
            : new SolidColorBrush(Color.FromRgb(0xFC, 0xA5, 0xA5));

        if (_isRunning)
        {
            BtnPushRelease.Content = "Cancel Running Pipeline";
            BtnPushRelease.Background = new SolidColorBrush(Color.FromRgb(0xEF, 0x44, 0x44));
            BtnPushRelease.Foreground = Brushes.White;
            BtnPushRelease.IsEnabled = true;
        }
        else
        {
            string prefix = ChkDryRun.IsChecked == true ? "Dry-Run" : "Push";
            BtnPushRelease.Content = valid ? $"{prefix} v{v} Live →" : "Enter Valid Version";
            BtnPushRelease.Background = Brushes.White;
            BtnPushRelease.Foreground = new SolidColorBrush(Color.FromRgb(0x09, 0x0A, 0x0F));
            BtnPushRelease.IsEnabled = valid;
        }
    }

    private async void OnAutoNotesClick(object sender, RoutedEventArgs e)
    {
        var lastTagRes = await RunCaptureAsync("git", new[] { "-C", _repoRoot, "describe", "--tags", "--abbrev=0" });
        string range = lastTagRes.ExitCode == 0 && !string.IsNullOrWhiteSpace(lastTagRes.StdOut)
            ? $"{lastTagRes.StdOut.Trim()}..HEAD"
            : "HEAD~10..HEAD";

        var logRes = await RunCaptureAsync("git", new[] { "-C", _repoRoot, "log", range, "--pretty=format:- %s (%h)", "--no-merges" });
        if (logRes.ExitCode == 0 && !string.IsNullOrWhiteSpace(logRes.StdOut))
        {
            TxtReleaseNotes.Text = logRes.StdOut.Trim();
            AppendConsole($"[OK] Loaded changelog from git range {range}.");
        }
        else
        {
            AppendConsole("[WARN] No commits found since last tag.");
        }
    }

    private async void OnPushReleaseClick(object sender, RoutedEventArgs e)
    {
        if (_isRunning)
        {
            KillActiveReleaseProcess();
            AppendConsole("[WARN] Pipeline cancelled by user.");
            SetRunningState(false, "Cancelled");
            return;
        }

        string ver = (TxtVersion.Text ?? "").Trim().TrimStart('v', 'V');
        if (!SemVerRegex.IsMatch(ver))
        {
            MessageBox.Show("Please enter a valid semantic version (e.g. 2.0.1 or 2.1.0-beta.1).",
                "Invalid Version", MessageBoxButton.OK, MessageBoxImage.Warning);
            return;
        }

        string scriptPath = Path.Combine(_repoRoot, "scripts", "opal-release.ps1");
        if (!File.Exists(scriptPath))
        {
            MessageBox.Show($"Release engine not found:\n{scriptPath}", "Missing Script", MessageBoxButton.OK, MessageBoxImage.Error);
            return;
        }

        string notesTemp = Path.Combine(Path.GetTempPath(), $"opal_release_notes_{Guid.NewGuid():N}.md");
        await File.WriteAllTextAsync(notesTemp, TxtReleaseNotes.Text ?? "", new UTF8Encoding(false));

        string psExe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows),
            "System32", "WindowsPowerShell", "v1.0", "powershell.exe");

        var psi = new ProcessStartInfo
        {
            FileName = psExe,
            WorkingDirectory = _repoRoot,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8
        };
        psi.ArgumentList.Add("-NoProfile");
        psi.ArgumentList.Add("-ExecutionPolicy");
        psi.ArgumentList.Add("Bypass");
        psi.ArgumentList.Add("-File");
        psi.ArgumentList.Add(scriptPath);
        psi.ArgumentList.Add("-Version");
        psi.ArgumentList.Add(ver);
        psi.ArgumentList.Add("-NotesFile");
        psi.ArgumentList.Add(notesTemp);

        if (ChkPreRelease.IsChecked == true) psi.ArgumentList.Add("-PreRelease");
        if (ChkDraft.IsChecked == true) psi.ArgumentList.Add("-Draft");
        if (ChkDryRun.IsChecked == true) psi.ArgumentList.Add("-DryRun");
        if (ChkRunTests.IsChecked != true) psi.ArgumentList.Add("-SkipTests");
        if (ChkBuildExe.IsChecked != true) psi.ArgumentList.Add("-SkipBuild");
        if (ChkGitPush.IsChecked != true) psi.ArgumentList.Add("-SkipGitPush");
        if (ChkGitHubRelease.IsChecked != true) psi.ArgumentList.Add("-SkipGitHubRelease");
        if (ChkDeployWeb.IsChecked == true) psi.ArgumentList.Add("-DeployWebsite");
        if (ChkUpdateLocal.IsChecked == true) psi.ArgumentList.Add("-UpdateLocal");

        TxtConsole.Clear();
        _stepProgress = 0;
        SetProgress(0.04);
        SetRunningState(true, $"Shipping v{ver}…");
        AppendConsole($"[OPAL-RELEASE] Starting release pipeline for v{ver}…");

        try
        {
            using var proc = new Process { StartInfo = psi, EnableRaisingEvents = true };
            _activeReleaseProc = proc;

            proc.OutputDataReceived += (_, args) =>
            {
                if (args.Data is null) return;
                Dispatcher.BeginInvoke(() =>
                {
                    AppendConsole(args.Data);
                    if (args.Data.Contains("Step ", StringComparison.Ordinal))
                    {
                        _stepProgress = Math.Min(6, _stepProgress + 1);
                        SetProgress(_stepProgress / 6.2);
                    }
                });
            };
            proc.ErrorDataReceived += (_, args) =>
            {
                if (args.Data is null) return;
                Dispatcher.BeginInvoke(() => AppendConsole("[ERR] " + args.Data));
            };

            if (!proc.Start()) throw new InvalidOperationException("Could not start PowerShell release process.");
            proc.BeginOutputReadLine();
            proc.BeginErrorReadLine();

            await proc.WaitForExitAsync();
            int code = proc.ExitCode;
            _activeReleaseProc = null;

            if (code == 0)
            {
                SetProgress(1.0);
                SetRunningState(false, $"Shipped v{ver} successfully ✓");
                AppendConsole($"[OK] Pipeline exited cleanly (code 0).");
                await RefreshAllStatusAsync();
            }
            else
            {
                SetRunningState(false, $"Pipeline failed (exit {code})");
                AppendConsole($"[ERR] Pipeline exited with code {code}.");
            }
        }
        catch (Exception ex)
        {
            _activeReleaseProc = null;
            SetRunningState(false, "Error");
            AppendConsole($"[ERR] {ex.Message}");
        }
        finally
        {
            try { if (File.Exists(notesTemp)) File.Delete(notesTemp); } catch { }
        }
    }

    private void SetRunningState(bool running, string statusLabel)
    {
        _isRunning = running;
        TxtConsoleHeader.Text = $"Live Build & Push Console · {statusLabel}";
        ConsoleDot.Fill = running
            ? new SolidColorBrush(Color.FromRgb(0x38, 0xBD, 0xF8))
            : new SolidColorBrush(Color.FromRgb(0xD4, 0xD4, 0xD8));
        UpdateCtaLabel();
    }

    private void SetProgress(double frac)
    {
        if (RunProgressBar.Parent is FrameworkElement parent)
        {
            double maxW = Math.Max(1.0, parent.ActualWidth);
            RunProgressBar.Width = maxW * Math.Clamp(frac, 0.0, 1.0);
        }
    }

    private void AppendConsole(string line)
    {
        if (TxtConsole.Text.Length > 0) TxtConsole.AppendText(Environment.NewLine);
        TxtConsole.AppendText(line);
        ConsoleScroll.ScrollToEnd();
    }

    private void OnCopyLogClick(object sender, RoutedEventArgs e)
    {
        try { Clipboard.SetText(TxtConsole.Text); } catch { }
    }

    private void OnClearLogClick(object sender, RoutedEventArgs e) => TxtConsole.Clear();

    private void OnOpenDistFolderClick(object sender, RoutedEventArgs e)
    {
        string dist = Path.Combine(_repoRoot, "release-out");
        Directory.CreateDirectory(dist);
        try { Process.Start(new ProcessStartInfo(dist) { UseShellExecute = true }); } catch { }
    }

    private void OnOpenActionsClick(object sender, RoutedEventArgs e)
    {
        try
        {
            Process.Start(new ProcessStartInfo("https://github.com/simoneggert16-png/opal/actions") { UseShellExecute = true });
        }
        catch { }
    }

    private void OnOpenReleaseItemClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string url && Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme == Uri.UriSchemeHttps)
        {
            try { Process.Start(new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true }); } catch { }
        }
    }

    private async void OnDeleteReleaseItemClick(object sender, RoutedEventArgs e)
    {
        if (_isRunning) return;
        if (sender is not Button b || b.Tag is not string tag || string.IsNullOrWhiteSpace(tag)) return;

        var confirm = MessageBox.Show(
            $"Delete GitHub Release AND remote tag '{tag}'?\n\nUsers will immediately fall back to the previous live release.",
            "Confirm Rollback / Delete Release",
            MessageBoxButton.YesNo,
            MessageBoxImage.Warning);
        if (confirm != MessageBoxResult.Yes) return;

        AppendConsole($"[OPAL-RELEASE] Deleting GitHub release {tag}…");
        var res = await RunCaptureAsync("gh", new[] { "release", "delete", tag, "--repo", "simoneggert16-png/opal", "--yes", "--cleanup-tag" });
        if (res.ExitCode == 0)
        {
            AppendConsole($"[OK] Deleted release & tag {tag}.");
            await RefreshAllStatusAsync();
        }
        else
        {
            AppendConsole($"[ERR] Delete failed: {res.StdErr}");
        }
    }

    private void KillActiveReleaseProcess()
    {
        try
        {
            if (_activeReleaseProc is not null && !_activeReleaseProc.HasExited)
            {
                _activeReleaseProc.Kill(entireProcessTree: true);
            }
        }
        catch { }
        finally { _activeReleaseProc = null; }
    }

    private static async Task<(int ExitCode, string StdOut, string StdErr)> RunCaptureAsync(string exe, string[] args)
    {
        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = exe,
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            foreach (string a in args) psi.ArgumentList.Add(a);

            using var proc = Process.Start(psi);
            if (proc is null) return (-1, "", "Failed to start process");
            var outTask = proc.StandardOutput.ReadToEndAsync();
            var errTask = proc.StandardError.ReadToEndAsync();
            await proc.WaitForExitAsync();
            return (proc.ExitCode, await outTask, await errTask);
        }
        catch (Exception ex)
        {
            return (-1, "", ex.Message);
        }
    }
}
