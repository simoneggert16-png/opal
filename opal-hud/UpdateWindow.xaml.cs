using System.Diagnostics;
using System.Windows;
using System.Windows.Input;
using Opal.Services;

namespace Opal;

public partial class UpdateWindow : Window
{
    private readonly OpalUpdaterService _updater;
    private readonly Action _exitApplication;
    private OpalReleaseInfo? _release;
    private CancellationTokenSource? _opCts;
    private bool _busy;

    public UpdateWindow(OpalUpdaterService updater, Action exitApplication, OpalReleaseInfo? preloaded = null)
    {
        InitializeComponent();
        _updater = updater;
        _exitApplication = exitApplication;
        _release = preloaded;

        TxtCurrentVer.Text = $"v{OpalUpdaterService.CurrentVersion}";
        TxtArchBadge.Text = OpalUpdaterService.CurrentArchToken switch
        {
            "arm64" => "Windows ARM64",
            "x86" => "Windows x86",
            _ => "Windows x64"
        };

        Loaded += async (_, _) =>
        {
            if (_release is not null)
            {
                ApplyResult(new UpdateCheckResult(
                    true,
                    OpalUpdaterService.CompareSemVer(_release.Version, OpalUpdaterService.CurrentVersion) > 0,
                    OpalUpdaterService.CurrentVersion,
                    _release,
                    $"Opal v{_release.Version} is ready to install."));
            }
            else
            {
                await RunCheckAsync();
            }
        };
    }

    protected override void OnClosed(EventArgs e)
    {
        try { _opCts?.Cancel(); } catch { }
        try { _opCts?.Dispose(); } catch { }
        _opCts = null;
        base.OnClosed(e);
    }

    private void OnDragWindow(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed)
        {
            try { DragMove(); } catch { }
        }
    }

    private void OnCloseClick(object sender, RoutedEventArgs e) => Close();

    private async void OnRecheckClick(object sender, RoutedEventArgs e)
    {
        if (_busy) return;
        await RunCheckAsync();
    }

    private async void OnChannelToggled(object sender, RoutedEventArgs e)
    {
        if (!IsLoaded || _busy) return;
        _release = null;
        BtnInstall.IsEnabled = false;
        BtnInstall.Content = "Checking…";
        TxtReleaseMeta.Text = "Switching release channel…";
        TxtReleaseNotes.Text = string.Empty;
        await RunCheckAsync();
    }

    private async Task RunCheckAsync()
    {
        _busy = true;
        BtnRecheck.IsEnabled = false;
        BtnInstall.IsEnabled = false;
        TxtSubtitle.Text = "Checking GitHub Releases…";
        TxtReleaseHeadline.Text = "Contacting GitHub Releases…";

        try { _opCts?.Cancel(); _opCts?.Dispose(); } catch { }
        _opCts = new CancellationTokenSource();

        try
        {
            bool pre = ChkPreRelease.IsChecked == true;
            var res = await _updater.CheckForUpdateAsync(pre, _opCts.Token);
            ApplyResult(res);
        }
        finally
        {
            _busy = false;
            BtnRecheck.IsEnabled = true;
        }
    }

    private void ApplyResult(UpdateCheckResult res)
    {
        _release = res.Release;
        TxtSubtitle.Text = res.Message;

        if (!res.Success)
        {
            TxtReleaseHeadline.Text = "Update check failed";
            TxtReleaseMeta.Text = "Check your internet connection and try again.";
            TxtReleaseNotes.Text = res.Message;
            BtnInstall.IsEnabled = false;
            return;
        }

        if (res.UpdateAvailable && res.Release is not null)
        {
            double sizeMb = res.Release.AssetSizeBytes / (1024.0 * 1024.0);
            string preTag = res.Release.IsPreRelease ? " · Pre-Release" : "";
            TxtReleaseHeadline.Text = $"Opal v{res.Release.Version} available{preTag}";
            TxtReleaseMeta.Text = $"{res.Release.AssetName} ({sizeMb:0.1} MB) · SHA-256 via {res.Release.ChecksumAssetName} · {res.Release.PublishedAt.ToLocalTime():yyyy-MM-dd}";
            TxtReleaseNotes.Text = string.IsNullOrWhiteSpace(res.Release.ReleaseNotes)
                ? "No release notes provided for this build."
                : res.Release.ReleaseNotes;
            BtnInstall.IsEnabled = true;
            BtnInstall.Content = $"Install v{res.Release.Version}";
        }
        else
        {
            TxtReleaseHeadline.Text = $"Opal v{res.CurrentVersion} is up to date";
            TxtReleaseMeta.Text = res.Release is not null
                ? $"Latest release: {res.Release.TagName} ({res.Release.PublishedAt.ToLocalTime():yyyy-MM-dd})"
                : "Automatic background checks run every 6 hours.";
            TxtReleaseNotes.Text = res.Release is not null && !string.IsNullOrWhiteSpace(res.Release.ReleaseNotes)
                ? res.Release.ReleaseNotes
                : "You are already running the newest verified build of Opal.";
            BtnInstall.IsEnabled = false;
            BtnInstall.Content = "Up to Date";
        }
    }

    private async void OnInstallClick(object sender, RoutedEventArgs e)
    {
        if (_busy || _release is null) return;

        _busy = true;
        BtnInstall.IsEnabled = false;
        BtnRecheck.IsEnabled = false;
        ChkPreRelease.IsEnabled = false;
        ProgressPanel.Visibility = Visibility.Visible;
        ProgressFill.Width = 0;

        try { _opCts?.Cancel(); _opCts?.Dispose(); } catch { }
        _opCts = new CancellationTokenSource();

        try
        {
            var progress = new Progress<(double Progress, string Status)>(p =>
            {
                TxtProgressStatus.Text = p.Status;
                double maxW = Math.Max(1.0, ProgressPanel.ActualWidth);
                ProgressFill.Width = maxW * Math.Clamp(p.Progress, 0.0, 1.0);
            });

            string verifiedExe = await _updater.DownloadAndVerifyUpdateAsync(_release, progress, _opCts.Token);
            OpalUpdaterService.LaunchVerifiedInstallerAndExit(verifiedExe, _exitApplication);
        }
        catch (Exception ex)
        {
            TxtProgressStatus.Text = $"Update aborted: {ex.Message}";
            TxtSubtitle.Text = "Update verification or download failed — your current version was not modified.";
            BtnInstall.IsEnabled = true;
            BtnRecheck.IsEnabled = true;
            ChkPreRelease.IsEnabled = true;
            _busy = false;
        }
    }

    private void OnOpenGitHubClick(object sender, RoutedEventArgs e)
    {
        string target = _release?.HtmlUrl ?? $"https://github.com/{OpalUpdaterService.RepoOwner}/{OpalUpdaterService.RepoName}/releases";
        if (Uri.TryCreate(target, UriKind.Absolute, out var uri) && uri.Scheme == Uri.UriSchemeHttps)
        {
            try
            {
                Process.Start(new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true });
            }
            catch { }
        }
    }
}
