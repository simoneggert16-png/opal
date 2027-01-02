using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Text.RegularExpressions;
using System.Windows;
using Opal.Services;
using Forms = System.Windows.Forms;

namespace Opal;

public partial class App : System.Windows.Application
{
    private const long MaxErrorLogBytes = 256 * 1024;
    private static readonly Regex SecretRedactionRegex = new(
        @"(AIza[A-Za-z0-9_\-]{10,}|gsk_[A-Za-z0-9_\-]{10,}|sk-[A-Za-z0-9_\-]{10,}|dpapi:[A-Za-z0-9+/=]+|Bearer\s+[A-Za-z0-9_\-\.=]+|([?&](?:key|api_key|token)=)[^&\s]+)",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private Mutex? _singleInstanceMutex;
    private bool _ownsMutex;
    private Forms.NotifyIcon? _trayIcon;
    private Forms.ContextMenuStrip? _trayMenu;
    private Icon? _trayIconHandle;
    private MainWindow? _mainWindow;
    private OpalUpdaterService? _updater;
    private UpdateWindow? _updateWindow;
    private Forms.ToolStripMenuItem? _updateMenuItem;
    private bool _syncingTray;
    private int _exiting;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        DispatcherUnhandledException += (_, exArgs) =>
        {
            AppendSafeErrorLog(exArgs.Exception);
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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
                File.WriteAllText(Path.Combine(e.Args[1], "error.txt"), RedactSecrets(ex.ToString()));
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

        // Session-scoped mutex (Local\) so multi-user/RDP sessions don't collide and ACL denials never crash.
        try
        {
            _singleInstanceMutex = new Mutex(true, @"Local\Opal_LiquidGlass_HUD_v1", out bool isNew);
            _ownsMutex = isNew;
            if (!isNew)
            {
                _singleInstanceMutex.Dispose();
                _singleInstanceMutex = null;
                Shutdown(0);
                return;
            }
        }
        catch (UnauthorizedAccessException)
        {
            Shutdown(0);
            return;
        }

        // Apply per-user NTFS ACL security hardening to %LOCALAPPDATA%\Opal & ~/.config/deskdive off the UI thread
        _ = Task.Run(OpalSecurity.HardenDefaultOpalDirectories);

        _mainWindow = new MainWindow(showcaseMode: false);
        _mainWindow.Closed += (_, _) =>
        {
            if (Interlocked.Exchange(ref _exiting, 1) == 0)
            {
                DisposeTrayIcon();
                Shutdown(0);
            }
        };
        _mainWindow.Show();
        SetupTrayIcon();

        _updater = new OpalUpdaterService();
        _updater.UpdateAvailable += release => Dispatcher.BeginInvoke(() =>
        {
            if (_updateMenuItem is not null)
            {
                _updateMenuItem.Text = $"Update Available: v{release.Version} →";
            }
            try
            {
                _trayIcon?.ShowBalloonTip(
                    5000,
                    $"Opal v{release.Version} available",
                    "Right-click the Opal tray icon to install the SHA-256 verified update.",
                    Forms.ToolTipIcon.Info);
            }
            catch { }
        });
        _updater.StartBackgroundPolling();

        bool forceSetup = e.Args.Any(a => string.Equals(a, "--setup", StringComparison.OrdinalIgnoreCase));
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        bool firstRun = !File.Exists(Path.Combine(home, ".config", "deskdive", "env")) &&
                        !File.Exists(Path.Combine(home, ".config", "deskdive", "opal_onboarded.json"));
        if (forceSetup || firstRun)
        {
            ShowSetupWizard();
        }
    }

    private static string RedactSecrets(string input)
    {
        if (string.IsNullOrEmpty(input)) return string.Empty;
        return SecretRedactionRegex.Replace(input, m =>
            m.Groups[2].Success ? m.Groups[2].Value + "[REDACTED]" : "[REDACTED]");
    }

    private static void AppendSafeErrorLog(Exception ex)
    {
        try
        {
            string logDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal");
            Directory.CreateDirectory(logDir);
            string logPath = Path.Combine(logDir, "error.log");

            if (File.Exists(logPath))
            {
                var fi = new FileInfo(logPath);
                if (fi.Length >= MaxErrorLogBytes)
                {
                    string rotated = logPath + ".old";
                    File.Move(logPath, rotated, overwrite: true);
                }
            }

            string sanitized = RedactSecrets(ex.ToString());
            if (sanitized.Length > 16384) sanitized = sanitized[..16384] + "\n...[truncated]";
            File.AppendAllText(logPath, $"[{DateTime.Now:O}] {sanitized}\n\n");
        }
        catch { }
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
        _trayMenu = menu;

        var initBindings = _mainWindow?.CurrentInputBindings ?? OpalInputBindings.Load();

        var toggleItem = new Forms.ToolStripMenuItem($"Show / Hide Opal  ({initBindings.ToggleIslandHotkey})");
        toggleItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleManualVisibility());
        menu.Items.Add(toggleItem);

        var voiceItem = new Forms.ToolStripMenuItem($"Start / Stop Opal Voice (Gemini 4 Live)  ({initBindings.ToggleVoiceHotkey})");
        voiceItem.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleVoiceFromHotkey());
        menu.Items.Add(voiceItem);

        var flowItem = new Forms.ToolStripMenuItem($"Flow Dictation (Whisper Flow · Any App)  ({initBindings.ToggleFlowHotkey})");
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
        voiceEditMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.SetFlowVoiceEditEnabled(voiceEditMi.Checked));
        };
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
                _syncingTray = true;
                try { foreach (var (o, ok) in engItems) o.Checked = string.Equals(ok, key, StringComparison.OrdinalIgnoreCase); }
                finally { _syncingTray = false; }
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
                _syncingTray = true;
                try { foreach (var (o, om) in modelItems) o.Checked = string.Equals(om, mdl, StringComparison.OrdinalIgnoreCase); }
                finally { _syncingTray = false; }
            });
            modelItems.Add((mi, mdl));
            modelSub.DropDownItems.Add(mi);
        }
        flowMenu.DropDownItems.Add(modelSub);

        var smartCleanMi = new Forms.ToolStripMenuItem("Smart Cleanup (Filler Words & Self-Corrections)") { Checked = curSettings.SmartCleanup, CheckOnClick = true };
        smartCleanMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.SmartCleanup = smartCleanMi.Checked));
        };
        flowMenu.DropDownItems.Add(smartCleanMi);

        var toneMi = new Forms.ToolStripMenuItem("App Context-Aware Tone (Chat / Docs / Code)") { Checked = string.Equals(curSettings.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase), CheckOnClick = true };
        toneMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.ToneMode = toneMi.Checked ? "Auto" : "Verbatim"));
        };
        flowMenu.DropDownItems.Add(toneMi);

        var swissMi = new Forms.ToolStripMenuItem("Swiss Orthography (ss instead of ß)") { Checked = curSettings.SwissOrthographySs, CheckOnClick = true };
        swissMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.SwissOrthographySs = swissMi.Checked));
        };
        flowMenu.DropDownItems.Add(swissMi);

        var whisperBoostMi = new Forms.ToolStripMenuItem("Whisper Mode (+8 dB Quiet Speaking Boost)") { Checked = curSettings.WhisperQuietBoost, CheckOnClick = true };
        whisperBoostMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.Flow.UpdateSettings(s => s.WhisperQuietBoost = whisperBoostMi.Checked));
        };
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
                using var _ = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("notepad.exe", $"\"{FlowSettings.SettingsPath}\"") { UseShellExecute = true });
            }
            catch { }
        };
        flowMenu.DropDownItems.Add(openVocabMi);
        menu.Items.Add(flowMenu);

        // Keep quick tray checkboxes synced WITHOUT triggering CheckedChanged feedback loops!
        flowMenu.DropDownOpening += (_, _) =>
        {
            _syncingTray = true;
            try
            {
                var latest = _mainWindow?.Flow.Settings ?? FlowSettings.Load();
                voiceEditMi.Checked = latest.VoiceEditEnabled;
                smartCleanMi.Checked = latest.SmartCleanup;
                toneMi.Checked = string.Equals(latest.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase);
                swissMi.Checked = latest.SwissOrthographySs;
                whisperBoostMi.Checked = latest.WhisperQuietBoost;
                foreach (var (o, ok) in engItems) o.Checked = string.Equals(ok, latest.Provider, StringComparison.OrdinalIgnoreCase);
                foreach (var (o, om) in modelItems) o.Checked = string.Equals(om, latest.LocalWhisperModel, StringComparison.OrdinalIgnoreCase);
            }
            finally
            {
                _syncingTray = false;
            }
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
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.SetVirtualScreenMode(vscreenModeItem.Checked));
        };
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
                _syncingTray = true;
                try { foreach (var (other, ost) in styleItems) other.Checked = ost == st; }
                finally { _syncingTray = false; }
            });
            styleItems.Add((mi, st));
            idleStyleMenu.DropDownItems.Add(mi);
        }
        idleStyleMenu.DropDownOpening += (_, _) =>
        {
            _syncingTray = true;
            try
            {
                var cur = _mainWindow?.IdleStyle ?? Opal.MainWindow.LoadPersistedIdleStyle();
                foreach (var (other, ost) in styleItems) other.Checked = ost == cur;
            }
            finally { _syncingTray = false; }
        };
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
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Enabled = curEnabledMi.Checked));
        };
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
            _syncingTray = true;
            try { curAutoMi.Checked = true; curAlwaysMi.Checked = false; }
            finally { _syncingTray = false; }
        });
        curAlwaysMi.Click += (_, _) => Dispatcher.Invoke(() =>
        {
            _mainWindow?.CursorOverlay?.UpdateSettings(s => s.Mode = "Always");
            _syncingTray = true;
            try { curAutoMi.Checked = false; curAlwaysMi.Checked = true; }
            finally { _syncingTray = false; }
        });
        cursorMenu.DropDownItems.Add(curAutoMi);
        cursorMenu.DropDownItems.Add(curAlwaysMi);

        var curBadgeMi = new Forms.ToolStripMenuItem("Show Real-Time Action Tag (Opal · Clicking)")
        {
            Checked = curCursor.ShowActionBadge,
            CheckOnClick = true
        };
        curBadgeMi.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.UpdateSettings(s => s.ShowActionBadge = curBadgeMi.Checked));
        };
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
                _syncingTray = true;
                try { foreach (var (o, ok) in accentItems) o.Checked = string.Equals(ok, key, StringComparison.OrdinalIgnoreCase); }
                finally { _syncingTray = false; }
            });
            accentItems.Add((mi, key));
            accentSub.DropDownItems.Add(mi);
        }
        cursorMenu.DropDownItems.Add(accentSub);

        cursorMenu.DropDownItems.Add(new Forms.ToolStripSeparator());
        var curTestMi = new Forms.ToolStripMenuItem("Preview Obsidian Cursor & Click Ripple");
        curTestMi.Click += (_, _) => Dispatcher.Invoke(() => _mainWindow?.CursorOverlay?.TriggerTestPreview());
        cursorMenu.DropDownItems.Add(curTestMi);

        cursorMenu.DropDownOpening += (_, _) =>
        {
            _syncingTray = true;
            try
            {
                var latestCursor = _mainWindow?.CursorOverlay?.Settings ?? OpalCursorSettings.Load();
                curEnabledMi.Checked = latestCursor.Enabled;
                bool isAlways = string.Equals(latestCursor.Mode, "Always", StringComparison.OrdinalIgnoreCase);
                curAutoMi.Checked = !isAlways;
                curAlwaysMi.Checked = isAlways;
                curBadgeMi.Checked = latestCursor.ShowActionBadge;
                foreach (var (o, ok) in accentItems) o.Checked = string.Equals(ok, latestCursor.Accent, StringComparison.OrdinalIgnoreCase);
            }
            finally { _syncingTray = false; }
        };
        menu.Items.Add(cursorMenu);

        menu.Items.Add(new Forms.ToolStripSeparator());

        var mouseSideItem = new Forms.ToolStripMenuItem("Rear Mouse Button → Opal Voice (1-Tap)")
        {
            Checked = true,
            CheckOnClick = true
        };
        mouseSideItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.RearSideButtonForVoice = mouseSideItem.Checked; });
        };
        menu.Items.Add(mouseSideItem);

        var mouseFlowItem = new Forms.ToolStripMenuItem("Forward Mouse Button → Flow Dictation (Hold/Tap)")
        {
            Checked = _mainWindow?.ForwardSideButtonForFlow ?? true,
            CheckOnClick = true
        };
        mouseFlowItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.ForwardSideButtonForFlow = mouseFlowItem.Checked; });
        };
        menu.Items.Add(mouseFlowItem);

        var initBehavior = _mainWindow?.BehaviorSettings ?? OpalBehaviorSettings.Load();

        var keepMouseFreeItem = new Forms.ToolStripMenuItem("Keep my mouse free")
        {
            Checked = initBehavior.KeepMouseFree,
            CheckOnClick = true
        };
        keepMouseFreeItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.SetKeepMouseFree(keepMouseFreeItem.Checked));
        };
        menu.Items.Add(keepMouseFreeItem);

        var silentRepliesItem = new Forms.ToolStripMenuItem("Silent Replies")
        {
            Checked = initBehavior.SilentReplies,
            CheckOnClick = true
        };
        silentRepliesItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.SetSilentReplies(silentRepliesItem.Checked));
        };
        menu.Items.Add(silentRepliesItem);

        var autoEscalateItem = new Forms.ToolStripMenuItem("Auto-Escalate on Hard Tasks")
        {
            Checked = initBehavior.AutoEscalateHardTasks,
            CheckOnClick = true
        };
        autoEscalateItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => _mainWindow?.SetAutoEscalate(autoEscalateItem.Checked));
        };
        menu.Items.Add(autoEscalateItem);

        var fullscreenItem = new Forms.ToolStripMenuItem("Auto-hide in Fullscreen & Games")
        {
            Checked = true,
            CheckOnClick = true
        };
        fullscreenItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            Dispatcher.Invoke(() => { if (_mainWindow is not null) _mainWindow.AutoHideOnFullscreen = fullscreenItem.Checked; });
        };
        menu.Items.Add(fullscreenItem);

        var autostartItem = new Forms.ToolStripMenuItem("Launch at Windows Startup")
        {
            Checked = AutostartHelper.IsEnabled(),
            CheckOnClick = true
        };
        autostartItem.CheckedChanged += (_, _) =>
        {
            if (_syncingTray) return;
            AutostartHelper.SetEnabled(autostartItem.Checked);
        };
        menu.Items.Add(autostartItem);

        // Sync top-level hotkey labels & all checkmarks whenever the tray menu opens
        menu.Opening += (_, _) =>
        {
            _syncingTray = true;
            try
            {
                var b = _mainWindow?.CurrentInputBindings ?? OpalInputBindings.Load();
                toggleItem.Text = $"Show / Hide Opal  ({b.ToggleIslandHotkey})";
                voiceItem.Text = $"Start / Stop Opal Voice (Gemini 4 Live)  ({b.ToggleVoiceHotkey})";
                flowItem.Text = $"Flow Dictation (Whisper Flow · Any App)  ({b.ToggleFlowHotkey})";
                vscreenModeItem.Checked = _mainWindow?.IsVirtualScreenMode ?? VirtualScreenService.LoadPersistedMode();
                mouseSideItem.Checked = _mainWindow?.RearSideButtonForVoice ?? true;
                mouseFlowItem.Checked = _mainWindow?.ForwardSideButtonForFlow ?? true;
                var latestBeh = _mainWindow?.BehaviorSettings ?? OpalBehaviorSettings.Load();
                keepMouseFreeItem.Checked = latestBeh.KeepMouseFree;
                silentRepliesItem.Checked = latestBeh.SilentReplies;
                autoEscalateItem.Checked = latestBeh.AutoEscalateHardTasks;
                fullscreenItem.Checked = _mainWindow?.AutoHideOnFullscreen ?? true;
                autostartItem.Checked = AutostartHelper.IsEnabled();
                if (_updateMenuItem is not null)
                {
                    var avail = _updater?.LatestAvailable;
                    _updateMenuItem.Text = avail is not null
                        ? $"Update Available: v{avail.Version} →"
                        : $"Check for Updates…  (v{OpalUpdaterService.CurrentVersion})";
                }
            }
            finally { _syncingTray = false; }
        };

        menu.Items.Add(new Forms.ToolStripSeparator());

        _updateMenuItem = new Forms.ToolStripMenuItem($"Check for Updates…  (v{OpalUpdaterService.CurrentVersion})");
        _updateMenuItem.Click += (_, _) => Dispatcher.Invoke(ShowUpdateWindow);
        menu.Items.Add(_updateMenuItem);

        string releaseStudioExe = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Opal", "OpalReleaseStudio.exe");
        if (File.Exists(releaseStudioExe))
        {
            var studioItem = new Forms.ToolStripMenuItem("Opal Release Studio…");
            studioItem.Click += (_, _) =>
            {
                try
                {
                    System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(releaseStudioExe)
                    {
                        UseShellExecute = true
                    });
                }
                catch { }
            };
            menu.Items.Add(studioItem);
        }

        var creditsItem = new Forms.ToolStripMenuItem("Core Engine: DeskDive by @lymvista (MIT / Apache-2.0)") { Enabled = false };
        menu.Items.Add(creditsItem);

        var exitItem = new Forms.ToolStripMenuItem("Quit Opal");
        exitItem.Click += (_, _) => Dispatcher.Invoke(ExitApplication);
        menu.Items.Add(exitItem);

        _trayIconHandle = CreateOpalTrayIcon();
        _trayIcon = new Forms.NotifyIcon
        {
            Icon = _trayIconHandle,
            Text = "Opal — Liquid Glass Dynamic Island (Powered by DeskDive @lymvista)",
            ContextMenuStrip = menu,
            Visible = true
        };
        _trayIcon.DoubleClick += (_, _) => Dispatcher.Invoke(() => _mainWindow?.ToggleManualVisibility());
    }

    private void DisposeTrayIcon()
    {
        try
        {
            if (_trayIcon is not null)
            {
                _trayIcon.Visible = false;
                _trayIcon.ContextMenuStrip = null;
                _trayIcon.Icon = null;
                _trayIcon.Dispose();
                _trayIcon = null;
            }
        }
        catch { }

        try { _trayMenu?.Dispose(); _trayMenu = null; } catch { }
        try { _trayIconHandle?.Dispose(); _trayIconHandle = null; } catch { }
    }

    private void ShowUpdateWindow()
    {
        if (_updater is null) return;
        if (_updateWindow is not null && _updateWindow.IsLoaded)
        {
            _updateWindow.Activate();
            return;
        }
        _updateWindow = new UpdateWindow(_updater, ExitApplication, _updater.LatestAvailable);
        _updateWindow.Closed += (_, _) => _updateWindow = null;
        _updateWindow.Show();
        _updateWindow.Activate();
    }

    private void ExitApplication()
    {
        if (Interlocked.Exchange(ref _exiting, 1) != 0) return;
        try { _updater?.Dispose(); _updater = null; } catch { }
        try { _updateWindow?.Close(); _updateWindow = null; } catch { }
        DisposeTrayIcon();
        _mainWindow?.ShutdownCleanly();
        try { _mainWindow?.Close(); } catch { }
        Shutdown(0);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        try { _updater?.Dispose(); _updater = null; } catch { }
        DisposeTrayIcon();
        _mainWindow?.ShutdownCleanly();
        if (_singleInstanceMutex is not null)
        {
            if (_ownsMutex)
            {
                try { _singleInstanceMutex.ReleaseMutex(); } catch { }
                _ownsMutex = false;
            }
            try { _singleInstanceMutex.Dispose(); } catch { }
            _singleInstanceMutex = null;
        }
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
        try
        {
            using var tempIcon = Icon.FromHandle(hIcon);
            return (Icon)tempIcon.Clone();
        }
        finally
        {
            NativeMethods.DestroyIcon(hIcon);
        }
    }
}
