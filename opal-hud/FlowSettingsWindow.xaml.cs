using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Opal.Services;
using Brushes = System.Windows.Media.Brushes;
using Button = System.Windows.Controls.Button;
using Clipboard = System.Windows.Clipboard;
using Color = System.Windows.Media.Color;
using KeyEventArgs = System.Windows.Input.KeyEventArgs;
using TextBoxBase = System.Windows.Controls.Primitives.TextBoxBase;

namespace Opal;

public partial class FlowSettingsWindow : Window
{
    private readonly FlowDictationService? _flowService;
    private readonly MainWindow? _hostWindow;
    private readonly DispatcherTimer _groqSaveTimer;
    private FlowSettings _settings;
    private OpalInputBindings _bindings;
    private OpalBehaviorSettings _behavior;
    private string? _recordingHotkeyTag;
    private bool _hotkeysPaused;
    private bool _loading = true;
    private bool _syncingGroqInputs;
    private bool _groqKeyDirty;
    private bool _groqRevealed;
    private string _activeTab = "General";

    private static readonly SolidColorBrush BrushActiveTabBg = Freeze(Color.FromArgb(46, 255, 255, 255));
    private static readonly SolidColorBrush BrushActiveTabBorder = Freeze(Color.FromArgb(72, 255, 255, 255));
    private static readonly SolidColorBrush BrushWhite = Freeze(Color.FromRgb(245, 245, 247));
    private static readonly SolidColorBrush BrushMuted = Freeze(Color.FromRgb(161, 161, 166));
    private static readonly SolidColorBrush BrushCyan = Freeze(Color.FromRgb(56, 189, 248));
    private static readonly SolidColorBrush BrushPurple = Freeze(Color.FromRgb(167, 139, 250));
    private static readonly SolidColorBrush BrushGreen = Freeze(Color.FromRgb(52, 211, 153));

    private static SolidColorBrush Freeze(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

    public FlowSettingsWindow(FlowDictationService? flowService = null, MainWindow? hostWindow = null, string initialTab = "General")
    {
        _flowService = flowService;
        _hostWindow = hostWindow;
        // Share live settings instance from FlowDictationService instead of a detached FlowSettings.Load() copy
        _settings = flowService?.Settings ?? FlowSettings.Load();
        _bindings = hostWindow?.CurrentInputBindings ?? OpalInputBindings.Load();
        _behavior = hostWindow?.BehaviorSettings ?? OpalBehaviorSettings.Load();

        _groqSaveTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
        _groqSaveTimer.Tick += (_, _) => FlushPendingGroqKeySave();

        InitializeComponent();
        ClampToWorkArea();

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd != IntPtr.Zero)
                NativeMethods.SetWindowDisplayAffinity(hwnd, NativeMethods.WDA_EXCLUDEFROMCAPTURE);
        };

        PopulateControls();
        SwitchTab(initialTab);
        _loading = false;

        PreviewKeyDown += OnWindowPreviewKeyDown;
        PreviewGotKeyboardFocus += OnWindowPreviewGotKeyboardFocus;
        Deactivated += (_, _) => CancelHotkeyRecording();

        if (_flowService is not null)
        {
            _flowService.HistoryUpdated += OnHistoryUpdatedFromService;
        }
        Closed += (_, _) =>
        {
            _groqSaveTimer.Stop();
            FlushPendingGroqKeySave();
            CancelHotkeyRecording();
            _hostWindow?.InputMouseHook?.CancelCapture();
            if (_flowService is not null)
                _flowService.HistoryUpdated -= OnHistoryUpdatedFromService;
        };
    }

    private void ClampToWorkArea()
    {
        try
        {
            var wa = SystemParameters.WorkArea;
            if (wa.Width > 200 && wa.Height > 200)
            {
                Width = Math.Min(712, Math.Max(560, wa.Width - 24));
                Height = Math.Min(854, Math.Max(520, wa.Height - 24));
                Left = wa.Left + Math.Max(0, (wa.Width - Width) / 2);
                Top = wa.Top + Math.Max(0, (wa.Height - Height) / 2);
            }
        }
        catch { }
    }

    public void SelectTab(string tab) => SwitchTab(tab);

    private void OnHistoryUpdatedFromService()
    {
        Dispatcher.BeginInvoke(() =>
        {
            if (_activeTab == "History") RefreshHistoryUi();
        });
    }

    private void PopulateControls()
    {
        bool prevLoading = _loading;
        _loading = true;
        try
        {
            ChkVoiceEdit.IsChecked = _settings.VoiceEditEnabled;
            ChkSmartCleanup.IsChecked = _settings.SmartCleanup;
            ChkSwissDe.IsChecked = _settings.SwissGermanToHighGerman;
            ChkSwissSs.IsChecked = _settings.SwissOrthographySs;
            ChkTranslateEn.IsChecked = _settings.TranslateToEnglish;
            ChkWhisperBoost.IsChecked = _settings.WhisperQuietBoost;
            ChkPreserveClip.IsChecked = _settings.PreserveClipboard;

            string groqKey = _settings.GroqApiKey ?? "";
            _syncingGroqInputs = true;
            try
            {
                PwdGroqKey.Password = groqKey;
                TxtGroqKeyReveal.Text = groqKey;
                GroqKeyPlaceholder.Visibility = string.IsNullOrEmpty(groqKey) ? Visibility.Visible : Visibility.Collapsed;
            }
            finally
            {
                _syncingGroqInputs = false;
            }

            // Provider dropdown
            string prov = _settings.Provider ?? "Auto";
            foreach (ComboBoxItem item in CmbProvider.Items)
            {
                if (string.Equals(item.Tag?.ToString(), prov, StringComparison.OrdinalIgnoreCase))
                {
                    CmbProvider.SelectedItem = item;
                    break;
                }
            }
            if (CmbProvider.SelectedIndex < 0) CmbProvider.SelectedIndex = 0;

            // Local Whisper model dropdown
            string model = _settings.LocalWhisperModel ?? "small";
            foreach (ComboBoxItem item in CmbWhisperModel.Items)
            {
                if (string.Equals(item.Tag?.ToString(), model, StringComparison.OrdinalIgnoreCase))
                {
                    CmbWhisperModel.SelectedItem = item;
                    break;
                }
            }
            if (CmbWhisperModel.SelectedIndex < 0) CmbWhisperModel.SelectedIndex = 2; // small

            // Microphones dropdown (match persisted device name first so USB index shifts stay locked)
            var mics = FlowDictationService.GetInputDevices();
            CmbMic.ItemsSource = mics;
            FlowMicDevice? chosenMic = null;
            if (!string.IsNullOrWhiteSpace(_settings.MicDeviceName))
            {
                chosenMic = mics.FirstOrDefault(m =>
                    string.Equals(m.Name, _settings.MicDeviceName, StringComparison.OrdinalIgnoreCase));
            }
            chosenMic ??= mics.FirstOrDefault(m => m.DeviceId == _settings.MicDeviceId) ?? mics[0];
            CmbMic.SelectedItem = chosenMic;

            RefreshToneButtons();
            RefreshDictionaryUi();
            RefreshCorrectionsUi();
            RefreshSnippetsUi();
            RefreshControlsUi();
            RefreshHistoryUi();
        }
        finally
        {
            _loading = prevLoading;
        }
    }

    private void RefreshControlsUi()
    {
        bool prevLoading = _loading;
        _loading = true;
        try
        {
            LblVoiceMouse.Text = OpalInputBindings.FormatTriggerLabel(_bindings.VoiceMouseTrigger);
            LblFlowMouse.Text = OpalInputBindings.FormatTriggerLabel(_bindings.FlowMouseTrigger);
            BadgeFlowHotkey.Text = string.IsNullOrWhiteSpace(_bindings.ToggleFlowHotkey) ? "Ctrl+Shift+D" : _bindings.ToggleFlowHotkey;
            BtnHkIsland.Content = _bindings.ToggleIslandHotkey;
            BtnHkVoice.Content = _bindings.ToggleVoiceHotkey;
            BtnHkFlow.Content = _bindings.ToggleFlowHotkey;
            BtnHkCursor.Content = _bindings.ToggleCursorHotkey;
            BtnHkVScreen.Content = _bindings.ToggleVirtualScreenHotkey;
            BtnHkMute.Content = _bindings.ToggleMuteHotkey;
            ChkKeepMouseFree.IsChecked = _behavior.KeepMouseFree;
            ChkSilentReplies.IsChecked = _behavior.SilentReplies;
            ChkAutoEscalate.IsChecked = _behavior.AutoEscalateHardTasks;
            ChkShowLatencyChip.IsChecked = _behavior.ShowLatencyChip;

            var autonomyItems = AutonomyModeStore.Modes
                .Select(m => new ComboBoxItem { Content = m.Label, Tag = m.Id })
                .ToList();
            CmbAutonomyMode.ItemsSource = autonomyItems;
            string activeAutonomy = AutonomyModeStore.Load();
            CmbAutonomyMode.SelectedItem = autonomyItems.FirstOrDefault(i =>
                string.Equals(i.Tag?.ToString(), activeAutonomy, StringComparison.OrdinalIgnoreCase)) ?? autonomyItems.FirstOrDefault();

            ChkObsidianCursor.IsChecked = _hostWindow?.CursorOverlay?.Settings.Enabled ?? OpalCursorSettings.Load().Enabled;
            BadgeArchText.Text = OpalSecurity.GetArchitectureLabel();

            foreach (var b in new[] { BtnHkIsland, BtnHkVoice, BtnHkFlow, BtnHkCursor, BtnHkVScreen, BtnHkMute })
            {
                bool rec = _recordingHotkeyTag is not null && string.Equals(b.Tag?.ToString(), _recordingHotkeyTag, StringComparison.Ordinal);
                b.Background = rec ? Freeze(Color.FromArgb(42, 56, 189, 248)) : Freeze(Color.FromArgb(18, 255, 255, 255));
                b.BorderBrush = rec ? BrushCyan : Freeze(Color.FromArgb(36, 255, 255, 255));
                b.Foreground = rec ? BrushCyan : BrushWhite;
                if (rec) b.Content = "Press keys…";
            }
        }
        finally
        {
            _loading = prevLoading;
        }
    }

    private void ResetDetectButtons()
    {
        BtnDetectVoiceMouse.Content = "Detect Button";
        BtnDetectFlowMouse.Content = "Detect Button";
    }

    private void CancelHotkeyRecording(string? statusNote = null)
    {
        bool wasRecording = _recordingHotkeyTag is not null;
        _recordingHotkeyTag = null;
        if (_hotkeysPaused)
        {
            _hotkeysPaused = false;
            _hostWindow?.ResumeGlobalHotkeys();
        }
        if (wasRecording && IsLoaded)
        {
            RefreshControlsUi();
            if (!string.IsNullOrWhiteSpace(statusNote))
                FooterStatusText.Text = statusNote;
        }
    }

    private void PersistBindings(string note)
    {
        if (_hotkeysPaused)
        {
            _hotkeysPaused = false;
            _hostWindow?.ResumeGlobalHotkeys();
        }

        IReadOnlyList<string>? failed = null;
        if (_hostWindow is not null)
            failed = _hostWindow.ApplyInputBindings(_bindings);
        else
            _bindings.Save();

        _flowService?.SetHotkeyLabel(_bindings.ToggleFlowHotkey);
        RefreshControlsUi();

        if (failed is not null && failed.Count > 0)
        {
            FooterStatusText.Text = $"Saved, but Windows couldn't register: {string.Join(", ", failed)} (already in use)";
        }
        else
        {
            FooterStatusText.Text = note;
        }
    }

    private void OnDetectVoiceMouseClick(object sender, RoutedEventArgs e)
    {
        CancelHotkeyRecording();
        var hook = _hostWindow?.InputMouseHook;
        if (hook is null) { FooterStatusText.Text = "Launch live Opal to auto-detect mouse buttons."; return; }

        hook.CancelCapture();
        ResetDetectButtons();
        BtnDetectVoiceMouse.Content = "Press mouse btn…";
        FooterStatusText.Text = "Press ANY side/middle mouse button (or software-mapped key) · Esc to cancel";

        hook.BeginCapture(
            onCaptured: token =>
            {
                if (!IsLoaded) return;
                ResetDetectButtons();
                string note = $"Voice trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} ✓";
                if (!string.Equals(token, "None", StringComparison.OrdinalIgnoreCase) &&
                    string.Equals(_bindings.FlowMouseTrigger, token, StringComparison.OrdinalIgnoreCase))
                {
                    _bindings.FlowMouseTrigger = "None";
                    note = $"Voice trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} (cleared duplicate Flow trigger) ✓";
                }
                _bindings.VoiceMouseTrigger = token;
                PersistBindings(note);
            },
            onCancelled: () =>
            {
                if (!IsLoaded) return;
                ResetDetectButtons();
                FooterStatusText.Text = "Mouse button detection cancelled";
            });
    }

    private void OnDisableVoiceMouseClick(object sender, RoutedEventArgs e)
    {
        _hostWindow?.InputMouseHook?.CancelCapture();
        ResetDetectButtons();
        _bindings.VoiceMouseTrigger = "None";
        PersistBindings("Voice mouse trigger disabled ✓");
    }

    private void OnDetectFlowMouseClick(object sender, RoutedEventArgs e)
    {
        CancelHotkeyRecording();
        var hook = _hostWindow?.InputMouseHook;
        if (hook is null) { FooterStatusText.Text = "Launch live Opal to auto-detect mouse buttons."; return; }

        hook.CancelCapture();
        ResetDetectButtons();
        BtnDetectFlowMouse.Content = "Press mouse btn…";
        FooterStatusText.Text = "Press ANY side/middle mouse button (or software-mapped key) · Esc to cancel";

        hook.BeginCapture(
            onCaptured: token =>
            {
                if (!IsLoaded) return;
                ResetDetectButtons();
                string note = $"Flow trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} ✓";
                if (!string.Equals(token, "None", StringComparison.OrdinalIgnoreCase) &&
                    string.Equals(_bindings.VoiceMouseTrigger, token, StringComparison.OrdinalIgnoreCase))
                {
                    _bindings.VoiceMouseTrigger = "None";
                    note = $"Flow trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} (cleared duplicate Voice trigger) ✓";
                }
                _bindings.FlowMouseTrigger = token;
                PersistBindings(note);
            },
            onCancelled: () =>
            {
                if (!IsLoaded) return;
                ResetDetectButtons();
                FooterStatusText.Text = "Mouse button detection cancelled";
            });
    }

    private void OnDisableFlowMouseClick(object sender, RoutedEventArgs e)
    {
        _hostWindow?.InputMouseHook?.CancelCapture();
        ResetDetectButtons();
        _bindings.FlowMouseTrigger = "None";
        PersistBindings("Flow mouse trigger disabled ✓");
    }

    private void OnRecordHotkeyClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string tag)
        {
            _hostWindow?.InputMouseHook?.CancelCapture();
            ResetDetectButtons();

            _recordingHotkeyTag = tag;
            if (!_hotkeysPaused)
            {
                _hotkeysPaused = true;
                _hostWindow?.PauseGlobalHotkeys();
            }
            RefreshControlsUi();
            FooterStatusText.Text = "Press your desired key combo (e.g. Ctrl+Alt+Space) · Esc to cancel";
        }
    }

    private void OnWindowPreviewGotKeyboardFocus(object sender, KeyboardFocusChangedEventArgs e)
    {
        if (_recordingHotkeyTag is not null && (e.NewFocus is TextBoxBase || e.NewFocus is PasswordBox))
        {
            CancelHotkeyRecording("Shortcut recording cancelled");
        }
    }

    private string? FindDuplicateHotkeyOwner(string chord, string excludeTag)
    {
        (string tag, string label, string val)[] entries =
        {
            ("Island", "Show / Hide Island", _bindings.ToggleIslandHotkey),
            ("Voice", "Toggle Opal Voice", _bindings.ToggleVoiceHotkey),
            ("Flow", "Toggle Flow Dictation", _bindings.ToggleFlowHotkey),
            ("Cursor", "Toggle Obsidian Cursor", _bindings.ToggleCursorHotkey),
            ("VScreen", "Toggle Virtual Screen", _bindings.ToggleVirtualScreenHotkey),
            ("Mute", "Mute / Unmute Microphone", _bindings.ToggleMuteHotkey)
        };
        foreach (var (tag, label, val) in entries)
        {
            if (string.Equals(tag, excludeTag, StringComparison.Ordinal)) continue;
            if (string.Equals(val, chord, StringComparison.OrdinalIgnoreCase)) return label;
        }
        return null;
    }

    private void OnWindowPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (_recordingHotkeyTag is null) return;
        Key key = e.Key == Key.System ? e.SystemKey : e.Key;
        if (key == Key.Escape)
        {
            CancelHotkeyRecording("Shortcut recording cancelled");
            e.Handled = true;
            return;
        }

        string chord = OpalInputBindings.FormatKeyChord(Keyboard.Modifiers, key);
        if (string.IsNullOrEmpty(chord)) return;

        if (!OpalInputBindings.TryParseHotkey(chord, out _, out _))
        {
            FooterStatusText.Text = $"'{chord}' needs a modifier (Ctrl/Alt/Win) and cannot use reserved keys";
            e.Handled = true;
            return;
        }

        string? dupOwner = FindDuplicateHotkeyOwner(chord, _recordingHotkeyTag);
        if (dupOwner is not null)
        {
            FooterStatusText.Text = $"'{chord}' is already assigned to {dupOwner} — choose a different shortcut";
            e.Handled = true;
            return;
        }

        switch (_recordingHotkeyTag)
        {
            case "Island": _bindings.ToggleIslandHotkey = chord; break;
            case "Voice": _bindings.ToggleVoiceHotkey = chord; break;
            case "Flow": _bindings.ToggleFlowHotkey = chord; break;
            case "Cursor": _bindings.ToggleCursorHotkey = chord; break;
            case "VScreen": _bindings.ToggleVirtualScreenHotkey = chord; break;
            case "Mute": _bindings.ToggleMuteHotkey = chord; break;
        }
        _recordingHotkeyTag = null;
        PersistBindings($"Shortcut updated to {chord} (active live) ✓");
        e.Handled = true;
    }

    private void OnResetBindingsClick(object sender, RoutedEventArgs e)
    {
        CancelHotkeyRecording();
        _hostWindow?.InputMouseHook?.CancelCapture();
        ResetDetectButtons();
        _bindings = new OpalInputBindings();
        PersistBindings("Mouse buttons & shortcuts reset to defaults ✓");
    }

    private void OnBehaviorToggleChanged(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        bool mouseFree = ChkKeepMouseFree.IsChecked == true;
        bool silent = ChkSilentReplies.IsChecked == true;
        bool autoEsc = ChkAutoEscalate.IsChecked == true;
        bool showLat = ChkShowLatencyChip.IsChecked == true;

        if (_hostWindow is not null)
        {
            if (sender == ChkKeepMouseFree) _hostWindow.SetKeepMouseFree(mouseFree);
            else if (sender == ChkSilentReplies) _hostWindow.SetSilentReplies(silent);
            else if (sender == ChkAutoEscalate) _hostWindow.SetAutoEscalate(autoEsc);
            else if (sender == ChkShowLatencyChip) _hostWindow.SetShowLatencyChip(showLat);
        }
        else
        {
            _behavior.KeepMouseFree = mouseFree;
            _behavior.SilentReplies = silent;
            _behavior.AutoEscalateHardTasks = autoEsc;
            _behavior.ShowLatencyChip = showLat;
            _behavior.Save();
        }
        FooterStatusText.Text = "Behavior preferences saved ✓";
    }

    private void OnAutonomyModeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading) return;
        if (CmbAutonomyMode.SelectedItem is ComboBoxItem ci && ci.Tag is string modeId)
        {
            AutonomyModeStore.Save(modeId);
            FooterStatusText.Text = $"Autonomy mode set to {AutonomyModeStore.DisplayName(modeId)} ✓";
        }
    }

    private void OnCursorToggleChanged(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        bool on = ChkObsidianCursor.IsChecked == true;
        if (_hostWindow?.CursorOverlay is not null)
            _hostWindow.CursorOverlay.UpdateSettings(s => s.Enabled = on);
        else
        {
            var cs = OpalCursorSettings.Load();
            cs.Enabled = on;
            cs.Save();
        }
        FooterStatusText.Text = on ? "Opal Obsidian Cursor enabled ✓" : "Opal Obsidian Cursor hidden ✓";
    }

    private void PersistNow(string? statusNote = null)
    {
        if (_loading) return;
        try
        {
            // Single persistence path: FlowDictationService.UpdateSettings already calls Save()
            if (_flowService is not null)
                _flowService.UpdateSettings(_settings);
            else
                _settings.Save();

            if (!string.IsNullOrWhiteSpace(statusNote))
                FooterStatusText.Text = statusNote;
        }
        catch (Exception ex)
        {
            FooterStatusText.Text = $"Could not save settings: {ex.Message}";
        }
    }

    private void SwitchTab(string tab)
    {
        CancelHotkeyRecording();
        _activeTab = tab;
        PanelGeneral.Visibility = tab == "General" ? Visibility.Visible : Visibility.Collapsed;
        PanelDictionary.Visibility = tab == "Dictionary" ? Visibility.Visible : Visibility.Collapsed;
        PanelSnippets.Visibility = tab == "Snippets" ? Visibility.Visible : Visibility.Collapsed;
        PanelControls.Visibility = tab == "Controls" ? Visibility.Visible : Visibility.Collapsed;
        PanelHistory.Visibility = tab == "History" ? Visibility.Visible : Visibility.Collapsed;

        (Button btn, string key)[] tabs =
        {
            (TabGeneralBtn, "General"),
            (TabDictBtn, "Dictionary"),
            (TabSnippetsBtn, "Snippets"),
            (TabControlsBtn, "Controls"),
            (TabHistoryBtn, "History")
        };
        foreach (var (btn, key) in tabs)
        {
            bool active = key == tab;
            btn.Background = active ? BrushActiveTabBg : Brushes.Transparent;
            btn.BorderBrush = active ? BrushActiveTabBorder : Brushes.Transparent;
            btn.Foreground = active ? BrushWhite : BrushMuted;
        }

        if (tab == "Controls") RefreshControlsUi();
        if (tab == "History") RefreshHistoryUi();
    }

    private void RefreshToneButtons()
    {
        string t = _settings.ToneMode ?? "Auto";
        (Button btn, string tag)[] btns =
        {
            (BtnToneAuto, "Auto"),
            (BtnToneCasual, "Casual"),
            (BtnTonePro, "Professional"),
            (BtnToneVerbatim, "Verbatim")
        };
        foreach (var (b, tag) in btns)
        {
            bool active = string.Equals(t, tag, StringComparison.OrdinalIgnoreCase);
            b.Background = active ? BrushActiveTabBg : Freeze(Color.FromArgb(14, 255, 255, 255));
            b.BorderBrush = active ? Freeze(Color.FromArgb(168, 255, 255, 255)) : Freeze(Color.FromArgb(24, 255, 255, 255));
            b.Foreground = active ? BrushWhite : BrushMuted;
        }
    }

    private void RefreshDictionaryUi()
    {
        DictChipsPanel.Children.Clear();
        foreach (string word in _settings.Dictionary)
        {
            string captured = word;
            var chip = new Border
            {
                CornerRadius = new CornerRadius(14),
                Padding = new Thickness(11, 5, 7, 5),
                Margin = new Thickness(0, 0, 8, 8),
                Background = Freeze(Color.FromArgb(24, 255, 255, 255)),
                BorderBrush = Freeze(Color.FromArgb(62, 255, 255, 255)),
                BorderThickness = new Thickness(1)
            };

            var sp = new StackPanel { Orientation = System.Windows.Controls.Orientation.Horizontal };
            sp.Children.Add(new TextBlock
            {
                Text = captured,
                Foreground = BrushWhite,
                FontSize = 12,
                FontWeight = FontWeights.Medium,
                VerticalAlignment = VerticalAlignment.Center
            });

            var del = new Button
            {
                Content = "×",
                Cursor = System.Windows.Input.Cursors.Hand,
                Margin = new Thickness(7, 0, 0, 0),
                Width = 18,
                Height = 18,
                Foreground = Freeze(Color.FromArgb(190, 224, 242, 254)),
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                FontSize = 13,
                Padding = new Thickness(0)
            };
            del.Click += (_, _) =>
            {
                _settings.Dictionary.RemoveAll(w => string.Equals(w, captured, StringComparison.OrdinalIgnoreCase));
                PersistNow($"Removed '{captured}' from dictionary");
                RefreshDictionaryUi();
            };
            sp.Children.Add(del);
            chip.Child = sp;
            DictChipsPanel.Children.Add(chip);
        }
        DictCountText.Text = $"{_settings.Dictionary.Count} custom words active (fed into Gemini Transcribe 1, Groq & Local Whisper)";
    }

    private void RefreshCorrectionsUi()
    {
        CorrectionsListPanel.Children.Clear();
        if (_settings.Corrections.Count == 0)
        {
            CorrectionsListPanel.Children.Add(new TextBlock
            {
                Text = "No auto-replace rules yet. Add tricky words that ASR frequently mishears.",
                Foreground = Freeze(Color.FromRgb(110, 110, 115)),
                FontSize = 11.5,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(2, 4, 0, 0)
            });
            return;
        }

        foreach (var rule in _settings.Corrections.ToList())
        {
            var captured = rule;
            var row = new Border
            {
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(12, 8, 10, 8),
                Margin = new Thickness(0, 0, 0, 8),
                Background = Freeze(Color.FromArgb(16, 255, 255, 255)),
                BorderBrush = Freeze(Color.FromArgb(26, 255, 255, 255)),
                BorderThickness = new Thickness(1)
            };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var sp = new StackPanel { Orientation = System.Windows.Controls.Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            sp.Children.Add(new TextBlock { Text = captured.Wrong, Foreground = BrushMuted, FontSize = 12.5 });
            sp.Children.Add(new TextBlock { Text = "  →  ", Foreground = BrushWhite, FontSize = 12.5, FontWeight = FontWeights.SemiBold });
            sp.Children.Add(new TextBlock { Text = captured.Right, Foreground = BrushWhite, FontSize = 12.5, FontWeight = FontWeights.SemiBold });
            g.Children.Add(sp);

            var del = MakeDeleteButton(() =>
            {
                _settings.Corrections.Remove(captured);
                PersistNow("Removed auto-replace rule");
                RefreshCorrectionsUi();
            });
            Grid.SetColumn(del, 1);
            g.Children.Add(del);
            row.Child = g;
            CorrectionsListPanel.Children.Add(row);
        }
    }

    private void RefreshSnippetsUi()
    {
        SnippetsListPanel.Children.Clear();
        if (_settings.Snippets.Count == 0)
        {
            SnippetsListPanel.Children.Add(new TextBlock
            {
                Text = "No snippets configured yet.",
                Foreground = Freeze(Color.FromRgb(110, 110, 115)),
                FontSize = 12,
                Margin = new Thickness(4)
            });
            return;
        }

        foreach (var sn in _settings.Snippets.ToList())
        {
            var captured = sn;
            var card = new Border
            {
                CornerRadius = new CornerRadius(14),
                Padding = new Thickness(14, 10, 12, 10),
                Margin = new Thickness(0, 0, 0, 8),
                Background = Freeze(Color.FromArgb(14, 255, 255, 255)),
                BorderBrush = Freeze(Color.FromArgb(28, 255, 255, 255)),
                BorderThickness = new Thickness(1)
            };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var stack = new StackPanel();
            stack.Children.Add(new TextBlock
            {
                Text = $"\"{captured.Trigger}\"",
                Foreground = BrushCyan,
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold
            });
            stack.Children.Add(new TextBlock
            {
                Text = captured.Expansion,
                Foreground = BrushWhite,
                FontSize = 12.5,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 3, 12, 0)
            });
            g.Children.Add(stack);

            var del = MakeDeleteButton(() =>
            {
                _settings.Snippets.Remove(captured);
                PersistNow($"Removed snippet '{captured.Trigger}'");
                RefreshSnippetsUi();
            });
            Grid.SetColumn(del, 1);
            g.Children.Add(del);
            card.Child = g;
            SnippetsListPanel.Children.Add(card);
        }
    }

    private void RefreshHistoryUi()
    {
        var items = FlowSettings.LoadHistory();
        int totalWords = items.Sum(i => i.Words);
        double minsSaved = totalWords / 115.0; // Avg typing vs speaking delta
        HistoryStatsText.Text = $"{items.Count} dictations · {totalWords:N0} words · ~{minsSaved:0.1} min saved (100% local)";

        HistoryListPanel.Children.Clear();
        if (items.Count == 0)
        {
            HistoryListPanel.Children.Add(new TextBlock
            {
                Text = "Your recent dictations and voice edits will appear here for 1-click re-copying.",
                Foreground = Freeze(Color.FromRgb(110, 110, 115)),
                FontSize = 12,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(6, 12, 0, 0)
            });
            return;
        }

        foreach (var item in items)
        {
            var captured = item;
            var card = new Border
            {
                CornerRadius = new CornerRadius(14),
                Padding = new Thickness(14, 10, 12, 10),
                Margin = new Thickness(0, 0, 0, 8),
                Background = Freeze(Color.FromArgb(14, 255, 255, 255)),
                BorderBrush = Freeze(Color.FromArgb(24, 255, 255, 255)),
                BorderThickness = new Thickness(1)
            };

            var stack = new StackPanel();
            var top = new Grid();
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var meta = new StackPanel { Orientation = System.Windows.Controls.Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            var modeBrush = captured.Mode == "Edit" ? BrushPurple : (captured.Mode == "Snippet" ? BrushGreen : BrushCyan);
            meta.Children.Add(new TextBlock { Text = captured.Mode.ToUpperInvariant(), Foreground = modeBrush, FontSize = 10.5, FontWeight = FontWeights.Bold });
            meta.Children.Add(new TextBlock { Text = $"  ·  {captured.App}  ·  {captured.Timestamp:HH:mm}", Foreground = BrushMuted, FontSize = 11 });
            top.Children.Add(meta);

            var copyBtn = MakePillChipButton(
                "Copy",
                BrushWhite,
                Freeze(Color.FromArgb(24, 255, 255, 255)),
                Freeze(Color.FromArgb(44, 255, 255, 255)),
                () =>
                {
                    try { Clipboard.SetText(captured.Text); FooterStatusText.Text = "Copied to clipboard ✓"; }
                    catch { }
                });
            Grid.SetColumn(copyBtn, 1);
            top.Children.Add(copyBtn);
            stack.Children.Add(top);

            if (!string.IsNullOrWhiteSpace(captured.Instruction))
            {
                stack.Children.Add(new TextBlock
                {
                    Text = $"Edit command: \"{captured.Instruction}\"",
                    Foreground = BrushPurple,
                    FontSize = 11,
                    Margin = new Thickness(0, 4, 0, 0),
                    TextWrapping = TextWrapping.Wrap
                });
            }

            stack.Children.Add(new TextBlock
            {
                Text = captured.Text,
                Foreground = BrushWhite,
                FontSize = 12.5,
                Margin = new Thickness(0, 5, 0, 0),
                TextWrapping = TextWrapping.Wrap
            });

            card.Child = stack;
            HistoryListPanel.Children.Add(card);
        }
    }

    private static Button MakeDeleteButton(Action onClick) =>
        MakePillChipButton(
            "Delete",
            Freeze(Color.FromRgb(255, 118, 110)),
            Freeze(Color.FromArgb(22, 255, 69, 58)),
            Freeze(Color.FromArgb(52, 255, 69, 58)),
            onClick);

    private static Button MakePillChipButton(string text, SolidColorBrush fg, SolidColorBrush bg, SolidColorBrush border, Action onClick)
    {
        var btn = new Button
        {
            Content = text,
            Cursor = System.Windows.Input.Cursors.Hand,
            Padding = new Thickness(11, 4, 11, 4),
            FontSize = 11,
            FontWeight = FontWeights.SemiBold,
            Foreground = fg,
            Background = bg,
            BorderBrush = border,
            BorderThickness = new Thickness(1),
            VerticalAlignment = VerticalAlignment.Center
        };
        var tpl = new ControlTemplate(typeof(Button));
        var bd = new FrameworkElementFactory(typeof(Border));
        bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(11));
        bd.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Button.BackgroundProperty));
        bd.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Button.BorderBrushProperty));
        bd.SetValue(Border.BorderThicknessProperty, new Thickness(1));
        bd.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Button.PaddingProperty));
        var cp = new FrameworkElementFactory(typeof(ContentPresenter));
        cp.SetValue(ContentPresenter.HorizontalAlignmentProperty, System.Windows.HorizontalAlignment.Center);
        cp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
        bd.AppendChild(cp);
        tpl.VisualTree = bd;
        btn.Template = tpl;
        btn.Click += (_, _) => onClick();
        return btn;
    }

    private void OnTitleBarDrag(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed)
            try { DragMove(); } catch { }
    }

    private void OnCloseClick(object sender, RoutedEventArgs e) => Close();

    private void OnTabClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string tab) SwitchTab(tab);
    }

    private void OnSettingChanged(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        _settings.VoiceEditEnabled = ChkVoiceEdit.IsChecked == true;
        _settings.SmartCleanup = ChkSmartCleanup.IsChecked == true;
        _settings.SwissGermanToHighGerman = ChkSwissDe.IsChecked == true;
        _settings.SwissOrthographySs = ChkSwissSs.IsChecked == true;
        _settings.TranslateToEnglish = ChkTranslateEn.IsChecked == true;
        _settings.WhisperQuietBoost = ChkWhisperBoost.IsChecked == true;
        _settings.PreserveClipboard = ChkPreserveClip.IsChecked == true;
        PersistNow("Flow settings updated ✓");
    }

    private void OnToneClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string tone)
        {
            _settings.ToneMode = tone;
            RefreshToneButtons();
            PersistNow($"Tone set to {tone} ✓");
        }
    }

    private void OnComboChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading) return;
        if (CmbProvider.SelectedItem is ComboBoxItem ci && ci.Tag is string prov)
            _settings.Provider = prov;
        if (CmbWhisperModel.SelectedItem is ComboBoxItem wm && wm.Tag is string model)
            _settings.LocalWhisperModel = model;
        if (CmbMic.SelectedItem is FlowMicDevice mic)
        {
            _settings.MicDeviceId = mic.DeviceId;
            _settings.MicDeviceName = mic.DeviceId == -1 ? "" : mic.Name;
        }
        PersistNow("Engine / microphone updated ✓");
    }

    private void OnGroqPasswordChanged(object sender, RoutedEventArgs e)
    {
        if (_loading || _syncingGroqInputs) return;
        string val = PwdGroqKey.Password;
        GroqKeyPlaceholder.Visibility = string.IsNullOrEmpty(val) ? Visibility.Visible : Visibility.Collapsed;
        _syncingGroqInputs = true;
        try { TxtGroqKeyReveal.Text = val; }
        finally { _syncingGroqInputs = false; }
        ScheduleDebouncedGroqSave(val);
    }

    private void OnGroqRevealTextChanged(object sender, TextChangedEventArgs e)
    {
        if (_loading || _syncingGroqInputs) return;
        string val = TxtGroqKeyReveal.Text;
        GroqKeyPlaceholder.Visibility = string.IsNullOrEmpty(val) ? Visibility.Visible : Visibility.Collapsed;
        _syncingGroqInputs = true;
        try { PwdGroqKey.Password = val; }
        finally { _syncingGroqInputs = false; }
        ScheduleDebouncedGroqSave(val);
    }

    private void OnToggleGroqKeyVisibilityClick(object sender, RoutedEventArgs e)
    {
        _groqRevealed = !_groqRevealed;
        if (_groqRevealed)
        {
            _syncingGroqInputs = true;
            try { TxtGroqKeyReveal.Text = PwdGroqKey.Password; }
            finally { _syncingGroqInputs = false; }
            PwdGroqKey.Visibility = Visibility.Collapsed;
            TxtGroqKeyReveal.Visibility = Visibility.Visible;
            BtnToggleGroqKey.Content = "Hide";
            TxtGroqKeyReveal.Focus();
            TxtGroqKeyReveal.CaretIndex = TxtGroqKeyReveal.Text.Length;
        }
        else
        {
            _syncingGroqInputs = true;
            try { PwdGroqKey.Password = TxtGroqKeyReveal.Text; }
            finally { _syncingGroqInputs = false; }
            TxtGroqKeyReveal.Visibility = Visibility.Collapsed;
            PwdGroqKey.Visibility = Visibility.Visible;
            BtnToggleGroqKey.Content = "Show";
            PwdGroqKey.Focus();
        }
    }

    private void ScheduleDebouncedGroqSave(string rawVal)
    {
        _settings.GroqApiKey = rawVal.Trim();
        _groqKeyDirty = true;
        _groqSaveTimer.Stop();
        _groqSaveTimer.Start();
    }

    private void OnGroqKeyLostFocus(object sender, RoutedEventArgs e) => FlushPendingGroqKeySave();

    private void FlushPendingGroqKeySave()
    {
        _groqSaveTimer.Stop();
        if (!_groqKeyDirty) return;
        _groqKeyDirty = false;
        PersistNow("Groq key encrypted & saved locally (DPAPI) ✓");
    }

    private void OnAddWordClick(object sender, RoutedEventArgs e) => AddWordsFromInput();

    private void OnNewWordKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter) { AddWordsFromInput(); e.Handled = true; }
    }

    private void AddWordsFromInput()
    {
        string raw = TxtNewWord.Text.Trim();
        if (string.IsNullOrWhiteSpace(raw)) return;
        var words = raw.Split(new[] { ',', ';', '\n' }, StringSplitOptions.RemoveEmptyEntries)
            .Select(w => w.Trim())
            .Where(w => w.Length > 0);
        int added = 0;
        foreach (string w in words)
        {
            if (!_settings.Dictionary.Any(x => string.Equals(x, w, StringComparison.OrdinalIgnoreCase)))
            {
                _settings.Dictionary.Add(w);
                added++;
            }
        }
        TxtNewWord.Clear();
        if (added > 0)
        {
            PersistNow($"Added {added} word(s) to dictionary ✓");
            RefreshDictionaryUi();
        }
    }

    private void OnAddCorrectionClick(object sender, RoutedEventArgs e) => AddCorrection();

    private void OnAddCorrectionKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter) { AddCorrection(); e.Handled = true; }
    }

    private void AddCorrection()
    {
        string w = TxtCorrWrong.Text.Trim();
        string r = TxtCorrRight.Text.Trim();
        if (string.IsNullOrWhiteSpace(w) || string.IsNullOrWhiteSpace(r)) return;
        _settings.Corrections.Add(new FlowCorrectionRule { Wrong = w, Right = r });
        TxtCorrWrong.Clear();
        TxtCorrRight.Clear();
        PersistNow($"Added rule '{w}' → '{r}' ✓");
        RefreshCorrectionsUi();
    }

    private void OnAddSnippetClick(object sender, RoutedEventArgs e) => AddSnippet();

    private void OnAddSnippetKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter) { AddSnippet(); e.Handled = true; }
    }

    private void AddSnippet()
    {
        string trig = TxtSnippetTrigger.Text.Trim();
        string exp = TxtSnippetExpansion.Text.Trim();
        if (string.IsNullOrWhiteSpace(trig) || string.IsNullOrWhiteSpace(exp)) return;
        _settings.Snippets.RemoveAll(s => string.Equals(s.Trigger, trig, StringComparison.OrdinalIgnoreCase));
        _settings.Snippets.Add(new FlowSnippet { Trigger = trig, Expansion = exp });
        TxtSnippetTrigger.Clear();
        TxtSnippetExpansion.Clear();
        PersistNow($"Added snippet \"{trig}\" ✓");
        RefreshSnippetsUi();
    }

    private void OnClearHistoryClick(object sender, RoutedEventArgs e)
    {
        FlowSettings.ClearHistory();
        RefreshHistoryUi();
        FooterStatusText.Text = "Local dictation history cleared ✓";
    }

    /// <summary>Renders 2x Retina QA screenshots of Flow Studio tabs for visual inspection.</summary>
    public static void RenderStudioSnapshots(string outDir)
    {
        Directory.CreateDirectory(outDir);
        const double dpi = 192.0;
        foreach (string tab in new[] { "General", "Dictionary", "Snippets", "Controls" })
        {
            var win = new FlowSettingsWindow();
            win.SwitchTab(tab);
            var root = (FrameworkElement)win.Content;
            root.Width = 712;
            root.Height = 796;
            root.Measure(new System.Windows.Size(744, 828));
            root.Arrange(new Rect(0, 0, 744, 828));
            root.UpdateLayout();

            var rtb = new RenderTargetBitmap((int)(744 * dpi / 96.0), (int)(828 * dpi / 96.0), dpi, dpi, PixelFormats.Pbgra32);
            rtb.Render(root);
            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(rtb));
            using var fs = File.Create(Path.Combine(outDir, $"flow_studio_{tab.ToLowerInvariant()}.png"));
            enc.Save(fs);
        }
    }
}
