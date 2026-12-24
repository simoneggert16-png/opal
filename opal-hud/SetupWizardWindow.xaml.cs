using System.Diagnostics;
using System.IO;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Opal.Services;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;

namespace Opal;

public partial class SetupWizardWindow : Window
{
    private bool _voiceMode = true;
    private readonly Action<bool, bool>? _onApplyPreferences;

    public SetupWizardWindow(Action<bool, bool>? onApplyPreferences = null)
    {
        _onApplyPreferences = onApplyPreferences;
        InitializeComponent();
        LoadLogoAndExistingSettings();
    }

    private void LoadLogoAndExistingSettings()
    {
        try
        {
            string baseDir = AppContext.BaseDirectory;
            string logoPath = Path.Combine(baseDir, "Assets", "opal_logo.jpg");
            if (!File.Exists(logoPath))
                logoPath = Path.Combine(Directory.GetCurrentDirectory(), "Assets", "opal_logo.jpg");
            if (File.Exists(logoPath))
            {
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.UriSource = new Uri(Path.GetFullPath(logoPath));
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.EndInit();
                bmp.Freeze();
                WizardLogoImg.Source = bmp;
            }
            else
            {
                WizardLogoImg.Source = new BitmapImage(new Uri("pack://application:,,,/Assets/opal_logo.jpg"));
            }
        }
        catch { }

        try
        {
            string envFile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config", "deskdive", "env");
            if (File.Exists(envFile))
            {
                foreach (var line in File.ReadAllLines(envFile))
                {
                    if (line.TrimStart().StartsWith("GEMINI_API_KEY=", StringComparison.OrdinalIgnoreCase))
                    {
                        string val = line[(line.IndexOf('=') + 1)..].Trim().Trim('"').Trim('\'');
                        if (!string.IsNullOrEmpty(val))
                        {
                            // Mask existing key safely so we never expose raw key on screen
                            ApiKeyBox.Text = val.Length > 10 ? val[..6] + "••••••••••••••••" + val[^4..] : "••••••••••••";
                            ApiKeyBox.Tag = val;
                            StatusLabel.Text = "✓ Existing Gemini API key detected & active";
                        }
                    }
                }
            }
            ChkAutostart.IsChecked = AutostartHelper.IsEnabled();
        }
        catch { }

        ApplyModeVisuals();
    }

    public void SetDemoState(bool voiceMode, string maskedKey, string statusText)
    {
        _voiceMode = voiceMode;
        ApiKeyBox.Text = maskedKey;
        ApiKeyPlaceholder.Visibility = string.IsNullOrEmpty(maskedKey) ? Visibility.Visible : Visibility.Collapsed;
        StatusLabel.Text = statusText;
        ApplyModeVisuals();
    }

    private void ApplyModeVisuals()
    {
        var activeBg = new SolidColorBrush(Color.FromArgb(32, 255, 255, 255));
        var activeBorder = new SolidColorBrush(Color.FromArgb(150, 255, 255, 255));
        var idleBg = new SolidColorBrush(Color.FromArgb(12, 255, 255, 255));
        var idleBorder = new SolidColorBrush(Color.FromArgb(36, 255, 255, 255));
        var white = new SolidColorBrush(Colors.White);
        var muted = new SolidColorBrush(Color.FromRgb(142, 142, 147));

        CardVoiceMode.Background = _voiceMode ? activeBg : idleBg;
        CardVoiceMode.BorderBrush = _voiceMode ? activeBorder : idleBorder;
        CardVoiceMode.BorderThickness = new Thickness(_voiceMode ? 1.5 : 1.0);
        DotVoice.Fill = _voiceMode ? white : Brushes.Transparent;
        DotVoice.Stroke = _voiceMode ? white : muted;

        CardFreeMode.Background = !_voiceMode ? activeBg : idleBg;
        CardFreeMode.BorderBrush = !_voiceMode ? activeBorder : idleBorder;
        CardFreeMode.BorderThickness = new Thickness(!_voiceMode ? 1.5 : 1.0);
        DotFree.Fill = !_voiceMode ? white : Brushes.Transparent;
        DotFree.Stroke = !_voiceMode ? white : muted;

        ApiKeyPanel.Opacity = _voiceMode ? 1.0 : 0.42;
        ApiKeyBox.IsEnabled = _voiceMode;
    }

    private void OnTitleBarDrag(object sender, MouseButtonEventArgs e)
    {
        if (e.LeftButton == MouseButtonState.Pressed) DragMove();
    }

    private void OnSelectVoiceMode(object sender, MouseButtonEventArgs e)
    {
        _voiceMode = true;
        StatusLabel.Text = "Gemini Live Voice selected (Free AI Studio key or BYOK)";
        ApplyModeVisuals();
    }

    private void OnSelectFreeMode(object sender, MouseButtonEventArgs e)
    {
        _voiceMode = false;
        StatusLabel.Text = "✓ $0.00 Free Local Mode selected — zero API costs";
        ApplyModeVisuals();
    }

    private void OnKeyTextChanged(object sender, TextChangedEventArgs e)
    {
        ApiKeyPlaceholder.Visibility = string.IsNullOrEmpty(ApiKeyBox.Text) ? Visibility.Visible : Visibility.Collapsed;
        if (!ApiKeyBox.Text.Contains('•')) ApiKeyBox.Tag = null;
    }

    private void OnOpenAiStudioClick(object sender, RoutedEventArgs e)
    {
        try { Process.Start(new ProcessStartInfo("https://aistudio.google.com/apikey") { UseShellExecute = true }); }
        catch { }
    }

    private void OnCloseClick(object sender, RoutedEventArgs e) => Close();

    private void OnFinishClick(object sender, RoutedEventArgs e)
    {
        try
        {
            string cfgDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config", "deskdive");
            Directory.CreateDirectory(cfgDir);
            string utf8NoBom = "";
            _ = utf8NoBom;
            var enc = new UTF8Encoding(false);

            if (_voiceMode)
            {
                string rawKey = (ApiKeyBox.Tag as string) ?? ApiKeyBox.Text.Trim();
                if (!string.IsNullOrWhiteSpace(rawKey) && !rawKey.Contains('•'))
                {
                    File.WriteAllText(Path.Combine(cfgDir, "env"), $"GEMINI_API_KEY={rawKey}\n", enc);
                }

                string configPath = Path.Combine(cfgDir, "config.toml");
                if (!File.Exists(configPath))
                {
                    File.WriteAllText(configPath,
                        "[routing]\nspeech = \"disabled\"\nbrain = \"hydrogen\"\nmotor = \"grounder\"\nverify = \"os\"\n\n" +
                        "[profiles.hydrogen]\nadapter = \"gemini\"\nmodel = \"gemini-4-hydrogen\"\nreasoning_effort = \"low\"\napi_key_env = \"GEMINI_API_KEY\"\n\n" +
                        "[profiles.grounder]\nadapter = \"gemini-grounding\"\nmodel = \"gemini-4-helium\"\nreasoning_effort = \"none\"\napi_key_env = \"GEMINI_API_KEY\"\n\n" +
                        "[profiles.live]\nadapter = \"gemini-live\"\nmodel = \"gemini-4-live\"\napi_key_env = \"GEMINI_API_KEY\"\n",
                        enc);
                }
            }
            else
            {
                // Write $0 local/offline Ollama configuration if no custom config exists or user picked Free Mode
                string offlineToml = Path.Combine(cfgDir, "config.offline.toml");
                File.WriteAllText(offlineToml,
                    "[routing]\nspeech = \"disabled\"\nbrain = \"ollama_local\"\nmotor = \"ollama_local\"\nverify = \"os\"\n\n" +
                    "[profiles.ollama_local]\nadapter = \"openai-compat\"\nbase_url = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen3-vl:8b\"\n",
                    enc);
            }

            File.WriteAllText(Path.Combine(cfgDir, "opal_onboarded.json"),
                $"{{\"mode\":\"{(_voiceMode ? "voice" : "free_local")}\",\"rear_mouse\":{(ChkMouseSide.IsChecked == true ? "true" : "false")},\"fullscreen_hide\":{(ChkFullscreenHide.IsChecked == true ? "true" : "false")}}}\n",
                enc);

            AutostartHelper.SetEnabled(ChkAutostart.IsChecked == true);
            _onApplyPreferences?.Invoke(ChkMouseSide.IsChecked == true, ChkFullscreenHide.IsChecked == true);
        }
        catch { }

        Close();
    }
}
