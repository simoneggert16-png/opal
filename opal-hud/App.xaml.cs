using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Windows;
using Opal.Services;
using Forms = System.Windows.Forms;

namespace Opal;

public partial class App : System.Windows.Application
{
    private Mutex? _singleInstanceMutex;
    private Forms.NotifyIcon? _trayIcon;
    private MainWindow? _mainWindow;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        DispatcherUnhandledException += (_, exArgs) =>
        {
            try
            {
                string logDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal");
                Directory.CreateDirectory(logDir);
                File.AppendAllText(Path.Combine(logDir, "error.log"), $"[{DateTime.Now:O}] {exArgs.Exception}\n\n");
            }
            catch { }
            exArgs.Handled = true;
        };

        // Clean Studio Demo-Screen 60 FPS sequence renderer (--render-demo-sequence <outDir> <wallpaperPath>)
        if (e.Args.Length >= 3 && string.Equals(e.Args[0], "--render-demo-sequence", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                Opal.MainWindow.RenderDemoSequence(e.Args[1], e.Args[2]);
                Shutdown(0);
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), ex.ToString());
                Shutdown(1);
            }
            return;
        }

        // Visual QA snapshot generator (--render-preview <dir>)
        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--render-preview", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                Opal.MainWindow.RenderVisualQaSnapshots(e.Args[1]);
                Shutdown(0);
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), ex.ToString());
                Shutdown(1);
            }
            return;
        }

        // Render 2x Retina screenshots of the real SetupWizardWindow popup (--render-wizard-shots <dir>)
        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--render-wizard-shots", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                RenderSetupWizardSnapshots(e.Args[1]);
                Shutdown(0);
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), ex.ToString());
                Shutdown(1);
            }
            return;
        }

        // Render native WPF Windows 11 everyday consumer workflow scenes (--render-consumer-scenes <dir> <wallpaperPath>)
        if (e.Args.Length >= 3 && string.Equals(e.Args[0], "--render-consumer-scenes", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                ConsumerScenes.RenderAll(e.Args[1], e.Args[2]);
                Shutdown(0);
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), ex.ToString());
                Shutdown(1);
            }
            return;
        }

        // Real live desktop Liquid Glass showcase choreography (--showcase)
        bool showcaseMode = e.Args.Any(a => string.Equals(a, "--showcase", StringComparison.OrdinalIgnoreCase));
        if (showcaseMode)
        {
            _mainWindow = new MainWindow(showcaseMode: true);
            _mainWindow.Closed += (_, _) => Shutdown(0);
            _mainWindow.Show();
            return;
        }

        _singleInstanceMutex = new Mutex(true, @"Global\Opal_LiquidGlass_HUD_v1", out bool isNew);
        if (!isNew)
        {
            Shutdown(0);
            return;
        }

        _mainWindow = new MainWindow(showcaseMode: false);
        _mainWindow.Show();
        SetupTrayIcon();

        bool forceSetup = e.Args.Any(a => string.Equals(a, "--setup", StringComparison.OrdinalIgnoreCase));
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        bool firstRun = !File.Exists(Path.Combine(home, ".config", "deskdive", "env")) &&
                        !File.Exists(Path.Combine(home, ".config", "deskdive", "opal_onboarded.json"));
        if (forceSetup || firstRun)
        {
            ShowSetupWizard();
        }
    }

    private SetupWizardWindow? _wizard;
    private void ShowSetupWizard()
    {
        if (_wizard is not null && _wizard.IsLoaded) { _wizard.Activate(); return; }
        _wizard = new SetupWizardWindow((rearMouse, fsHide) =>
        {
            if (_mainWindow is not null)
            {
                _mainWindow.RearSideButtonForVoice = rearMouse;
                _mainWindow.AutoHideOnFullscreen = fsHide;
            }
        });
        _wizard.Closed += (_, _) => _wizard = null;
        _wizard.Show();
        _wizard.Activate();
    }

    private static void RenderSetupWizardSnapshots(string outDir)
    {
        const double dpi = 192.0;
        var states = new (string file, bool voice, string key, string status)[]
        {
            ("wizard_01_voice.png", true, "", "Open Source · MIT / Apache-2.0"),
            ("wizard_02_key_ready.png", true, "AIzaSy••••••••••••••••9K2Q", "✓ Key verified · Ready to launch Opal"),
            ("wizard_03_free_mode.png", false, "", "✓ $0.00 Free Local Mode selected — zero API costs")
        };

        foreach (var st in states)
        {
            var wiz = new SetupWizardWindow();
            wiz.SetDemoState(st.voice, st.key, st.status);
            var root = (System.Windows.FrameworkElement)wiz.Content;
            root.Width = 580;
            root.Height = 704;
            root.Measure(new System.Windows.Size(612, 736));
            root.Arrange(new System.Windows.Rect(0, 0, 612, 736));
            root.UpdateLayout();

            var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(
                (int)(612 * dpi / 96.0), (int)(736 * dpi / 96.0), dpi, dpi, System.Windows.Media.PixelFormats.Pbgra32);
            rtb.Render(root);
            var enc = new System.Windows.Media.Imaging.PngBitmapEncoder();
            enc.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
            using var fs = File.Create(Path.Combine(outDir, st.file));
            enc.Save(fs);
        }
    }

    private void SetupTrayIcon()
    {
        var menu = new Forms.ContextMenuStrip();

        var toggleItem = new Forms.ToolStripMenuItem("Show / Hide Opal  (Ctrl+Shift+Space)");
        toggleItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleManualVisibility());
        menu.Items.Add(toggleItem);

        var voiceItem = new Forms.ToolStripMenuItem("Start / Stop Opal Voice (Gemini 4 Live)  (Ctrl+Alt+Space)");
        voiceItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleVoiceFromHotkey());
        menu.Items.Add(voiceItem);

        var setupItem = new Forms.ToolStripMenuItem("Opal Setup & Preferences...");
        setupItem.Click += (_, _) => Dispatcher.Invoke(ShowSetupWizard);
        menu.Items.Add(setupItem);

        var vscreenModeItem = new Forms.ToolStripMenuItem("Virtual Screen Mode (Work in Background)")
        {
            Checked = VirtualScreenService.LoadPersistedMode(),
            CheckOnClick = true
        };
        vscreenModeItem.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => _mainWindow?.SetVirtualScreenMode(vscreenModeItem.Checked));
        menu.Items.Add(vscreenModeItem);

        var peekVScreenItem = new Forms.ToolStripMenuItem("Peek Virtual Screen (Live Preview)");
        peekVScreenItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleVirtualScreenPreview());
        menu.Items.Add(peekVScreenItem);

        menu.Items.Add(new Forms.ToolStripSeparator());

        var mouseSideItem = new Forms.ToolStripMenuItem("Rear Mouse Button → Opal Voice (1-Tap)")
        {
            Checked = true,
            CheckOnClick = true
        };
        mouseSideItem.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.RearSideButtonForVoice = mouseSideItem.Checked; });
        menu.Items.Add(mouseSideItem);

        var fullscreenItem = new Forms.ToolStripMenuItem("Auto-hide in Fullscreen & Games")
        {
            Checked = true,
            CheckOnClick = true
        };
        fullscreenItem.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.AutoHideOnFullscreen = fullscreenItem.Checked; });
        menu.Items.Add(fullscreenItem);

        var autostartItem = new Forms.ToolStripMenuItem("Launch at Windows Startup")
        {
            Checked = AutostartHelper.IsEnabled(),
            CheckOnClick = true
        };
        autostartItem.CheckedChanged += (_, _) => AutostartHelper.SetEnabled(autostartItem.Checked);
        menu.Items.Add(autostartItem);

        menu.Items.Add(new Forms.ToolStripSeparator());

        var creditsItem = new Forms.ToolStripMenuItem("Core Engine: DeskDive by @lymvista (MIT / Apache-2.0)") { Enabled = false };
        menu.Items.Add(creditsItem);

        var exitItem = new Forms.ToolStripMenuItem("Quit Opal");
        exitItem.Click += (_, _) => Dispatcher.Invoke(ExitApplication);
        menu.Items.Add(exitItem);

        _trayIcon = new Forms.NotifyIcon
        {
            Icon = CreateOpalTrayIcon(),
            Text = "Opal — Liquid Glass Dynamic Island (Powered by DeskDive @lymvista)",
            ContextMenuStrip = menu,
            Visible = true
        };
        _trayIcon.DoubleClick += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleManualVisibility());
    }

    private void ExitApplication()
    {
        if (_trayIcon is not null) { _trayIcon.Visible = false; _trayIcon.Dispose(); _trayIcon = null; }
        _mainWindow?.ShutdownCleanly();
        _mainWindow?.Close();
        Shutdown(0);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        if (_trayIcon is not null) { _trayIcon.Visible = false; _trayIcon.Dispose(); }
        _mainWindow?.ShutdownCleanly();
        _singleInstanceMutex?.Dispose();
        base.OnExit(e);
    }

    private static Icon CreateOpalTrayIcon()
    {
        using var bmp = new Bitmap(32, 32);
        using var g = Graphics.FromImage(bmp);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.Clear(Color.Transparent);

        using var path = new GraphicsPath();
        int x = 2, y = 8, w = 28, r = 15;
        path.AddArc(x, y, r, r, 90, 180);
        path.AddArc(x + w - r, y, r, r, 270, 180);
        path.CloseFigure();

        using var fill = new LinearGradientBrush(
            new Rectangle(x, y, w, r),
            Color.FromArgb(220, 230, 245, 255),
            Color.FromArgb(220, 145, 165, 210),
            35f);
        using var pen = new Pen(Color.FromArgb(250, 255, 255, 255), 1.8f);
        g.FillPath(fill, path);
        g.DrawPath(pen, path);

        IntPtr hIcon = bmp.GetHicon();
        return Icon.FromHandle(hIcon);
    }
}
