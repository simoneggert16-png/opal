using System.Windows;
using System.Windows.Input;
using System.Windows.Threading;
using Opal.Services;

namespace Opal;

public partial class VirtualScreenWindow : Window
{
    private readonly VirtualScreenService _service;
    private readonly DispatcherTimer _pollTimer;

    public VirtualScreenWindow(VirtualScreenService service)
    {
        _service = service;
        InitializeComponent();

        _pollTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(180) };
        _pollTimer.Tick += OnPollTick;
        IsVisibleChanged += (_, _) =>
        {
            if (IsVisible) { OnPollTick(null, EventArgs.Empty); _pollTimer.Start(); }
            else _pollTimer.Stop();
        };
    }

    private void OnPollTick(object? sender, EventArgs e)
    {
        var (frame, status, target, fps) = _service.ReadLatestFrame();
        StatusFooterText.Text = status;
        TargetUrlText.Text = target;
        ResBadge.Text = fps > 0 ? $"1920 × 1080 · {fps} FPS" : "1920 × 1080 · Background";

        if (frame is not null)
        {
            LiveFrameImage.Source = frame;
            EmptyPlaceholder.Visibility = Visibility.Collapsed;
        }
        else
        {
            EmptyPlaceholder.Visibility = Visibility.Visible;
        }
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
            string script = System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                ".gemini", "antigravity", "scratch", "OpalRepo", "scripts", "opal_vscreen_daemon.py");
            if (System.IO.File.Exists(script))
            {
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo
                {
                    FileName = "python",
                    Arguments = $"\"{script}\" login --url https://search.google.com/search-console/welcome",
                    UseShellExecute = false,
                    CreateNoWindow = true
                });
                StatusFooterText.Text = "Interactive Virtual Browser opened — sign in once, then close it for background mode";
            }
        }
        catch (Exception ex)
        {
            StatusFooterText.Text = $"Could not launch Virtual Browser: {ex.Message}";
        }
    }

    private void OnHideClick(object sender, RoutedEventArgs e) => Hide();
}
