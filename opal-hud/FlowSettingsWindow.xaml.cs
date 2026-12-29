using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Opal.Services;
using Brushes = System.Windows.Media.Brushes;
using Button = System.Windows.Controls.Button;
using Clipboard = System.Windows.Clipboard;
using Color = System.Windows.Media.Color;
using KeyEventArgs = System.Windows.Input.KeyEventArgs;

namespace Opal;

public partial class FlowSettingsWindow : Window
{
    private readonly FlowDictationService? _flowService;
    private readonly MainWindow? _hostWindow;
    private FlowSettings _settings;
    private OpalInputBindings _bindings;
    private string? _recordingHotkeyTag;
    private bool _loading = true;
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
        _settings = FlowSettings.Load();
        _bindings = hostWindow?.CurrentInputBindings ?? OpalInputBindings.Load();
        InitializeComponent();
        PopulateControls();
        SwitchTab(initialTab);
        _loading = false;

        PreviewKeyDown += OnWindowPreviewKeyDown;

        if (_flowService is not null)
        {
            _flowService.HistoryUpdated += OnHistoryUpdatedFromService;
        }
        Closed += (_, _) =>
        {
            _hostWindow?.InputMouseHook?.CancelCapture();
            if (_flowService is not null)
                _flowService.HistoryUpdated -= OnHistoryUpdatedFromService;
        };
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
        ChkVoiceEdit.IsChecked = _settings.VoiceEditEnabled;
        ChkSmartCleanup.IsChecked = _settings.SmartCleanup;
        ChkSwissDe.IsChecked = _settings.SwissGermanToHighGerman;
        ChkSwissSs.IsChecked = _settings.SwissOrthographySs;
        ChkTranslateEn.IsChecked = _settings.TranslateToEnglish;
        ChkWhisperBoost.IsChecked = _settings.WhisperQuietBoost;
        ChkPreserveClip.IsChecked = _settings.PreserveClipboard;
        TxtGroqKey.Text = _settings.GroqApiKey ?? "";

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

        // Microphones dropdown
        var mics = FlowDictationService.GetInputDevices();
        CmbMic.ItemsSource = mics;
        var chosenMic = mics.FirstOrDefault(m => m.DeviceId == _settings.MicDeviceId) ?? mics[0];
        CmbMic.SelectedItem = chosenMic;

        RefreshToneButtons();
        RefreshDictionaryUi();
        RefreshCorrectionsUi();
        RefreshSnippetsUi();
        RefreshControlsUi();
        RefreshHistoryUi();
    }

    private void RefreshControlsUi()
    {
        LblVoiceMouse.Text = OpalInputBindings.FormatTriggerLabel(_bindings.VoiceMouseTrigger);
        LblFlowMouse.Text = OpalInputBindings.FormatTriggerLabel(_bindings.FlowMouseTrigger);
        BtnHkIsland.Content = _bindings.ToggleIslandHotkey;
        BtnHkVoice.Content = _bindings.ToggleVoiceHotkey;
        BtnHkFlow.Content = _bindings.ToggleFlowHotkey;
        BtnHkCursor.Content = _bindings.ToggleCursorHotkey;
        BtnHkVScreen.Content = _bindings.ToggleVirtualScreenHotkey;
        ChkObsidianCursor.IsChecked = _hostWindow?.CursorOverlay?.Settings.Enabled ?? OpalCursorSettings.Load().Enabled;
        BadgeArchText.Text = OpalSecurity.GetArchitectureLabel();

        foreach (var b in new[] { BtnHkIsland, BtnHkVoice, BtnHkFlow, BtnHkCursor, BtnHkVScreen })
        {
            bool rec = _recordingHotkeyTag is not null && string.Equals(b.Tag?.ToString(), _recordingHotkeyTag, StringComparison.Ordinal);
            b.Background = rec ? Freeze(Color.FromArgb(42, 56, 189, 248)) : Freeze(Color.FromArgb(18, 255, 255, 255));
            b.BorderBrush = rec ? BrushCyan : Freeze(Color.FromArgb(36, 255, 255, 255));
            b.Foreground = rec ? BrushCyan : BrushWhite;
            if (rec) b.Content = "Press keys…";
        }
    }

    private void PersistBindings(string note)
    {
        if (_hostWindow is not null)
            _hostWindow.ApplyInputBindings(_bindings);
        else
            _bindings.Save();
        RefreshControlsUi();
        FooterStatusText.Text = note;
    }

    private void OnDetectVoiceMouseClick(object sender, RoutedEventArgs e)
    {
        var hook = _hostWindow?.InputMouseHook;
        if (hook is null) { FooterStatusText.Text = "Launch live Opal to auto-detect mouse buttons."; return; }
        BtnDetectVoiceMouse.Content = "Press mouse btn…";
        FooterStatusText.Text = "Press ANY side/middle mouse button (or software-mapped key) · Esc to cancel";
        hook.BeginCapture(token =>
        {
            _bindings.VoiceMouseTrigger = token;
            BtnDetectVoiceMouse.Content = "Detect Button";
            PersistBindings($"Voice trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} ✓");
        });
    }

    private void OnDisableVoiceMouseClick(object sender, RoutedEventArgs e)
    {
        _hostWindow?.InputMouseHook?.CancelCapture();
        BtnDetectVoiceMouse.Content = "Detect Button";
        _bindings.VoiceMouseTrigger = "None";
        PersistBindings("Voice mouse trigger disabled ✓");
    }

    private void OnDetectFlowMouseClick(object sender, RoutedEventArgs e)
    {
        var hook = _hostWindow?.InputMouseHook;
        if (hook is null) { FooterStatusText.Text = "Launch live Opal to auto-detect mouse buttons."; return; }
        BtnDetectFlowMouse.Content = "Press mouse btn…";
        FooterStatusText.Text = "Press ANY side/middle mouse button (or software-mapped key) · Esc to cancel";
        hook.BeginCapture(token =>
        {
            _bindings.FlowMouseTrigger = token;
            BtnDetectFlowMouse.Content = "Detect Button";
            PersistBindings($"Flow trigger bound to {OpalInputBindings.FormatTriggerLabel(token)} ✓");
        });
    }

    private void OnDisableFlowMouseClick(object sender, RoutedEventArgs e)
    {
        _hostWindow?.InputMouseHook?.CancelCapture();
        BtnDetectFlowMouse.Content = "Detect Button";
        _bindings.FlowMouseTrigger = "None";
        PersistBindings("Flow mouse trigger disabled ✓");
    }

    private void OnRecordHotkeyClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.Tag is string tag)
        {
            _recordingHotkeyTag = tag;
            RefreshControlsUi();
            FooterStatusText.Text = "Press your desired key combo (e.g. Ctrl+Alt+Space) · Esc to cancel";
        }
    }

    private void OnWindowPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (_recordingHotkeyTag is null) return;
        Key key = e.Key == Key.System ? e.SystemKey : e.Key;
        if (key == Key.Escape)
        {
            _recordingHotkeyTag = null;
            RefreshControlsUi();
            FooterStatusText.Text = "Shortcut recording cancelled";
            e.Handled = true;
            return;
        }
        string chord = OpalInputBindings.FormatKeyChord(Keyboard.Modifiers, key);
        if (string.IsNullOrEmpty(chord)) return;

        switch (_recordingHotkeyTag)
        {
            case "Island": _bindings.ToggleIslandHotkey = chord; break;
            case "Voice": _bindings.ToggleVoiceHotkey = chord; break;
            case "Flow": _bindings.ToggleFlowHotkey = chord; break;
            case "Cursor": _bindings.ToggleCursorHotkey = chord; break;
            case "VScreen": _bindings.ToggleVirtualScreenHotkey = chord; break;
        }
        _recordingHotkeyTag = null;
        PersistBindings($"Shortcut updated to {chord} (active live) ✓");
        e.Handled = true;
    }

    private void OnResetBindingsClick(object sender, RoutedEventArgs e)
    {
        _recordingHotkeyTag = null;
        _hostWindow?.InputMouseHook?.CancelCapture();
        BtnDetectVoiceMouse.Content = "Detect Button";
        BtnDetectFlowMouse.Content = "Detect Button";
        _bindings = new OpalInputBindings();
        PersistBindings("Mouse buttons & shortcuts reset to defaults ✓");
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
        _settings.Save();
        _flowService?.UpdateSettings(_settings);
        if (!string.IsNullOrWhiteSpace(statusNote))
            FooterStatusText.Text = statusNote;
    }

    private void SwitchTab(string tab)
    {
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
        if (e.LeftButton == MouseButtonState.Pressed) DragMove();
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
        if (CmbMic.SelectedItem is FlowMicDevice mic)
            _settings.MicDeviceId = mic.DeviceId;
        PersistNow("Engine / microphone updated ✓");
    }

    private void OnGroqKeyChanged(object sender, TextChangedEventArgs e)
    {
        if (_loading) return;
        _settings.GroqApiKey = TxtGroqKey.Text.Trim();
        PersistNow("Groq key saved locally ✓");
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
