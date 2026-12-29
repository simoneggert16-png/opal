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

        // Pure transparent 2x/4x Retina 1:1 film assets exporter (--render-film-assets <dir>)
        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--render-film-assets", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                Opal.MainWindow.RenderFilmAssets(e.Args[1]);
                Shutdown(0);
            }
            catch (Exception ex)
            {
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), ex.ToString());
                Shutdown(1);
            }
            return;
        }

        // Render 2x Retina screenshots of the real FlowSettingsWindow ("Opal Flow Studio") (--render-flow-studio <dir>)
        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--render-flow-studio", StringComparison.OrdinalIgnoreCase))
        {
            try
            {
                Directory.CreateDirectory(e.Args[1]);
                FlowSettingsWindow.RenderStudioSnapshots(e.Args[1]);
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

        // Real live desktop morph FPS benchmark (--bench-morph <outFile>)
        if (e.Args.Length >= 2 && string.Equals(e.Args[0], "--bench-morph", StringComparison.OrdinalIgnoreCase))
        {
            _mainWindow = new MainWindow(showcaseMode: false);
            _mainWindow.Show();
            _mainWindow.StartMorphBenchmark(e.Args[1]);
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

        // Apply per-user NTFS ACL security hardening to %LOCALAPPDATA%\Opal & ~/.config/deskdive off the UI thread
        _ = Task.Run(OpalSecurity.HardenDefaultOpalDirectories);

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

        var flowItem = new Forms.ToolStripMenuItem("Flow Dictation (Whisper Flow · Any App)  (Ctrl+Shift+D)");
        flowItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleFlowDictation());
        menu.Items.Add(flowItem);

        var flowStudioItem = new Forms.ToolStripMenuItem("Opal Studio (Flow, Mouse, Shortcuts & Security)…");
        flowStudioItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.OpenFlowStudio("General"));
        menu.Items.Add(flowStudioItem);

        var controlsItem = new Forms.ToolStripMenuItem("Controls, Any Mouse Button & Security…");
        controlsItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.OpenFlowStudio("Controls"));
        menu.Items.Add(controlsItem);

        // Full Local Whisper + Cloud Flow Settings Submenu
        var flowMenu = new Forms.ToolStripMenuItem("Flow Quick Settings");
        var flowSvc = _mainWindow?.Flow;
        var curSettings = flowSvc?.Settings ?? FlowSettings.Load();

        var voiceEditMi = new Forms.ToolStripMenuItem("Voice Text Editing (Opt-In · Rewrite Selected Text)") { Checked = curSettings.VoiceEditEnabled, CheckOnClick = true };
        voiceEditMi.CheckedChanged += (_, _) => Dispatcher.Invoke(() => _mainWindow?.SetFlowVoiceEditEnabled(voiceEditMi.Checked));
        flowMenu.DropDownItems.Add(voiceEditMi);
        flowMenu.DropDownItems.Add(new Forms.ToolStripSeparator());

        var engEntries = new (string label, string key)[]
        {
            ("Auto (Cloud + Local Whisper Fallback)", "Auto"),
            ("Local Whisper (100% Offline · $0 · Private)", "LocalWhisper"),
            ("Gemini Transcribe 1 (Smart Cleanup)", "Gemini"),
            ("Groq Whisper v3 Turbo + Llama 70B", "Groq")
        };
        var engItems = new List<(Forms.ToolStripMenuItem mi, string key)>();
        foreach (var (label, key) in engEntries)
        {
            var mi = new Forms.ToolStripMenuItem(label) { Checked = string.Equals(curSettings.Provider, key, StringComparison.OrdinalIgnoreCase) };
            mi.Click += (_, _) => Dispatcher.Invoke(() =>
            {
                _mainWindow?.Flow.UpdateSettings(s => s.Provider = key);
                foreach (var (o, ok) in engItems) o.Checked = string.Equals(ok, key, StringComparison.OrdinalIgnoreCase);
            });
            engItems.Add((mi, key));
            flowMenu.DropDownItems.Add(mi);
        }

        flowMenu.DropDownItems.Add(new Forms.ToolStripSeparator());
        var modelSub = new Forms.ToolStripMenuItem("Local Whisper Model (faster-whisper)");
        var modelItems = new List<(Forms.ToolStripMenuItem mi, string m)>();
        foreach (var (lbl, mdl) in new[] { ("base (Fastest)", "base"), ("small (Balanced · Default)", "small"), ("medium (High Accuracy)", "medium"), ("large-v3-turbo (Max)", "large-v3-turbo") })
        {
            var mi = new Forms.ToolStripMenuItem(lbl) { Checked = string.Equals(curSettings.LocalWhisperModel, mdl, StringComparison.OrdinalIgnoreCase) };
            mi.Click += (_, _) => Dispatcher.Invoke(() =>
            {
                _mainWindow?.Flow.UpdateSettings(s => s.LocalWhisperModel = mdl);
                foreach (var (o, om) in modelItems) o.Checked = string.Equals(om, mdl, StringComparison.OrdinalIgnoreCase);
            });
            modelItems.Add((mi, mdl));
            modelSub.DropDownItems.Add(mi);
        }
        flowMenu.DropDownItems.Add(modelSub);

        var smartCleanMi = new Forms.ToolStripMenuItem("Smart Cleanup (Filler Words & Self-Corrections)") { Checked = curSettings.SmartCleanup, CheckOnClick = true };
        smartCleanMi.CheckedChanged += (_, _) => Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.SmartCleanup = smartCleanMi.Checked));
        flowMenu.DropDownItems.Add(smartCleanMi);

        var toneMi = new Forms.ToolStripMenuItem("App Context-Aware Tone (Chat / Docs / Code)") { Checked = string.Equals(curSettings.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase), CheckOnClick = true };
        toneMi.CheckedChanged += (_, _) => Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.ToneMode = toneMi.Checked ? "Auto" : "Verbatim"));
        flowMenu.DropDownItems.Add(toneMi);

        var swissMi = new Forms.ToolStripMenuItem("Swiss Orthography (ss instead of ß)") { Checked = curSettings.SwissOrthographySs, CheckOnClick = true };
        swissMi.CheckedChanged += (_, _) => Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.SwissOrthographySs = swissMi.Checked));
        flowMenu.DropDownItems.Add(swissMi);

        var whisperBoostMi = new Forms.ToolStripMenuItem("Whisper Mode (+8 dB Quiet Speaking Boost)") { Checked = curSettings.WhisperQuietBoost, CheckOnClick = true };
        whisperBoostMi.CheckedChanged += (_, _) => Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.WhisperQuietBoost = whisperBoostMi.Checked));
        flowMenu.DropDownItems.Add(whisperBoostMi);

        flowMenu.DropDownItems.Add(new Forms.ToolStripSeparator());
        var openStudioSubMi = new Forms.ToolStripMenuItem("Open Opal Flow Studio…");
        openStudioSubMi.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.OpenFlowStudio());
        flowMenu.DropDownItems.Add(openStudioSubMi);

        var openVocabMi = new Forms.ToolStripMenuItem("Open Raw JSON (flow_settings.json)…");
        openVocabMi.Click += (_, _) =>
        {
            try
            {
                FlowSettings.Load().Save();
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("notepad.exe", $"\"{FlowSettings.SettingsPath}\"") { UseShellExecute = true });
            }
            catch { }
        };
        flowMenu.DropDownItems.Add(openVocabMi);
        menu.Items.Add(flowMenu);

        // Keep quick tray checkboxes synced whenever the user edits settings in Opal Flow Studio!
        flowMenu.DropDownOpening += (_, _) =>
        {
            var latest = _mainWindow?.Flow.Settings ?? FlowSettings.Load();
            voiceEditMi.Checked = latest.VoiceEditEnabled;
            smartCleanMi.Checked = latest.SmartCleanup;
            toneMi.Checked = string.Equals(latest.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase);
            swissMi.Checked = latest.SwissOrthographySs;
            whisperBoostMi.Checked = latest.WhisperQuietBoost;
            foreach (var (o, ok) in engItems) o.Checked = string.Equals(ok, latest.Provider, StringComparison.OrdinalIgnoreCase);
            foreach (var (o, om) in modelItems) o.Checked = string.Equals(om, latest.LocalWhisperModel, StringComparison.OrdinalIgnoreCase);
        };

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

        var idleStyleMenu = new Forms.ToolStripMenuItem("Idle Pill Style");
        var currentIdle = Opal.MainWindow.LoadPersistedIdleStyle();
        var styleEntries = new (string label, IdlePillStyle style)[]
        {
            ("Minimal Pill (Default · Clean)", IdlePillStyle.Minimal),
            ("Pure Blank Notch (Zero Icons)", IdlePillStyle.Blank),
            ("Battery / Power Vitals", IdlePillStyle.Vitals),
            ("Clock Only", IdlePillStyle.Clock),
            ("Auto-Hide When Idle", IdlePillStyle.AutoHide)
        };
        var styleItems = new List<(Forms.ToolStripMenuItem item, IdlePillStyle style)>();
        foreach (var (label, st) in styleEntries)
        {
            var mi = new Forms.ToolStripMenuItem(label) { Checked = currentIdle == st };
            mi.Click += (_, _) => Dispatcher.Invoke(() =>
            {
                _mainWindow?.SetIdleStyle(st);
                foreach (var (other, ost) in styleItems) other.Checked = ost == st;
            });
            styleItems.Add((mi, st));
            idleStyleMenu.DropDownItems.Add(mi);
        }
        menu.Items.Add(idleStyleMenu);

        // Real-Time Opal Signature Obsidian Cursor Submenu (On/Off, Mode, Color Tint, Preview)
        var cursorMenu = new Forms.ToolStripMenuItem("Opal Cursor (Real-Time Black Pointer)");
        var curCursor = _mainWindow?.CursorOverlay?.Settings ?? OpalCursorSettings.Load();

        var curEnabledMi = new Forms.ToolStripMenuItem("Enable Opal Cursor Overlay")
        {
            Checked = curCursor.Enabled,
            CheckOnClick = true
        };
        curEnabledMi.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Enabled = curEnabledMi.Checked));
        cursorMenu.DropDownItems.Add(curEnabledMi);

        var curAutoMi = new Forms.ToolStripMenuItem("Show When Opal Acts (Auto)")
        {
            Checked = !string.Equals(curCursor.Mode, "Always", StringComparison.OrdinalIgnoreCase)
        };
        var curAlwaysMi = new Forms.ToolStripMenuItem("Always Visible (Follows Cursor)")
        {
            Checked = string.Equals(curCursor.Mode, "Always", StringComparison.OrdinalIgnoreCase)
        };
        curAutoMi.Click += (_, _) => Dispatcher.Invoke(() =>
        {
            _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Mode = "Auto");
            curAutoMi.Checked = true; curAlwaysMi.Checked = false;
        });
        curAlwaysMi.Click += (_, _) => Dispatcher.Invoke(() =>
        {
            _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Mode = "Always");
            curAutoMi.Checked = false; curAlwaysMi.Checked = true;
        });
        cursorMenu.DropDownItems.Add(curAutoMi);
        cursorMenu.DropDownItems.Add(curAlwaysMi);

        var curBadgeMi = new Forms.ToolStripMenuItem("Show Real-Time Action Tag (Opal · Clicking)")
        {
            Checked = curCursor.ShowActionBadge,
            CheckOnClick = true
        };
        curBadgeMi.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.UpdateSettings(s => s.ShowActionBadge = curBadgeMi.Checked));
        cursorMenu.DropDownItems.Add(curBadgeMi);

        cursorMenu.DropDownItems.Add(new Forms.ToolStripSeparator());
        var accentSub = new Forms.ToolStripMenuItem("Cursor Rim Accent Color");
        var accentEntries = new (string label, string key)[]
        {
            ("Pure Stealth Black & White (Default)", "Pure"),
            ("Obsidian Ice", "Ice"),
            ("Opal Emerald", "Emerald"),
            ("Amber Gold", "Amber"),
            ("Crimson Pulse", "Crimson")
        };
        var accentItems = new List<(Forms.ToolStripMenuItem mi, string key)>();
        foreach (var (lbl, key) in accentEntries)
        {
            var mi = new Forms.ToolStripMenuItem(lbl) { Checked = string.Equals(curCursor.Accent, key, StringComparison.OrdinalIgnoreCase) };
            mi.Click += (_, _) => Dispatcher.Invoke(() =>
            {
                _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Accent = key);
                foreach (var (o, ok) in accentItems) o.Checked = string.Equals(ok, key, StringComparison.OrdinalIgnoreCase);
            });
            accentItems.Add((mi, key));
            accentSub.DropDownItems.Add(mi);
        }
        cursorMenu.DropDownItems.Add(accentSub);

        cursorMenu.DropDownItems.Add(new Forms.ToolStripSeparator());
        var curTestMi = new Forms.ToolStripMenuItem("Preview Obsidian Cursor & Click Ripple");
        curTestMi.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.TriggerTestPreview());
        cursorMenu.DropDownItems.Add(curTestMi);
        menu.Items.Add(cursorMenu);

        menu.Items.Add(new Forms.ToolStripSeparator());

        var mouseSideItem = new Forms.ToolStripMenuItem("Rear Mouse Button → Opal Voice (1-Tap)")
        {
            Checked = true,
            CheckOnClick = true
        };
        mouseSideItem.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.RearSideButtonForVoice = mouseSideItem.Checked; });
        menu.Items.Add(mouseSideItem);

        var mouseFlowItem = new Forms.ToolStripMenuItem("Forward Mouse Button → Flow Dictation (Hold/Tap)")
        {
            Checked = _mainWindow?.ForwardSideButtonForFlow ?? true,
            CheckOnClick = true
        };
        mouseFlowItem.CheckedChanged += (_, _) =>
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.ForwardSideButtonForFlow = mouseFlowItem.Checked; });
        menu.Items.Add(mouseFlowItem);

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
        try
        {
            string icoPath = Path.Combine(AppContext.BaseDirectory, "Assets", "opal.ico");
            if (!File.Exists(icoPath))
                icoPath = Path.Combine(Directory.GetCurrentDirectory(), "Assets", "opal.ico");
            if (File.Exists(icoPath))
                return new Icon(icoPath, 32, 32);

            var sri = GetResourceStream(new Uri("pack://application:,,,/Assets/opal.ico"));
            if (sri?.Stream is not null)
            {
                using var ms = new MemoryStream();
                sri.Stream.CopyTo(ms);
                ms.Position = 0;
                return new Icon(ms, 32, 32);
            }
        }
        catch { }

        using var bmp = new Bitmap(32, 32);
        using var g = Graphics.FromImage(bmp);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.Clear(Color.Transparent);

        using var fill = new LinearGradientBrush(
            new Rectangle(2, 2, 28, 28),
            Color.FromArgb(245, 22, 26, 36),
            Color.FromArgb(245, 8, 10, 14),
            45f);
        using var pen = new Pen(Color.FromArgb(230, 235, 245, 255), 1.8f);
        g.FillEllipse(fill, 2, 2, 28, 28);
        g.DrawEllipse(pen, 2, 2, 28, 28);

        IntPtr hIcon = bmp.GetHicon();
        return Icon.FromHandle(hIcon);
    }
}
