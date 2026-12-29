using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Opal.Services;
using Brushes = System.Windows.Media.Brushes;
using Color = System.Windows.Media.Color;

namespace Opal;

public partial class SetupWizardWindow : Window
{
    private static readonly Regex StrictApiKeyRegex = new(@"^[A-Za-z0-9_\-]+$", RegexOptions.Compiled);
    private static readonly SolidColorBrush StatusGreen = Freeze(Color.FromRgb(48, 209, 88));
    private static readonly SolidColorBrush StatusError = Freeze(Color.FromRgb(255, 105, 97));

    private const string DefaultVoiceConfigToml =
        "[routing]\nspeech = \"disabled\"\nbrain = \"hydrogen\"\nmotor = \"grounder\"\nverify = \"os\"\n\n" +
        "[profiles.hydrogen]\nadapter = \"gemini\"\nmodel = \"gemini-4-hydrogen\"\nreasoning_effort = \"low\"\napi_key_env = \"GEMINI_API_KEY\"\n\n" +
        "[profiles.grounder]\nadapter = \"gemini-grounding\"\nmodel = \"gemini-4-helium\"\nreasoning_effort = \"none\"\napi_key_env = \"GEMINI_API_KEY\"\n\n" +
        "[profiles.live]\nadapter = \"gemini-live\"\nmodel = \"gemini-4-live\"\napi_key_env = \"GEMINI_API_KEY\"\n";

    private const string FreeLocalConfigToml =
        "[routing]\nspeech = \"disabled\"\nbrain = \"ollama_local\"\nmotor = \"ollama_local\"\nverify = \"os\"\n\n" +
        "[profiles.ollama_local]\nadapter = \"openai-compat\"\nbase_url = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen3-vl:8b\"\n";

    private bool _voiceMode = true;
    private bool _hasExistingSavedKey;
    private readonly Action<bool, bool>? _onApplyPreferences;

    private static SolidColorBrush Freeze(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }

    public SetupWizardWindow(Action<bool, bool>? onApplyPreferences = null)
    {
        _onApplyPreferences = onApplyPreferences;
        InitializeComponent();
        ClampToWorkArea();
        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd != IntPtr.Zero)
                NativeMethods.SetWindowDisplayAffinity(hwnd, NativeMethods.WDA_EXCLUDEFROMCAPTURE);
        };
        LoadLogoAndExistingSettings();
    }

    private void ClampToWorkArea()
    {
        try
        {
            var wa = SystemParameters.WorkArea;
            if (wa.Width > 200 && wa.Height > 200)
            {
                Width = Math.Min(580, Math.Max(460, wa.Width - 24));
                Height = Math.Min(704, Math.Max(520, wa.Height - 24));
                Left = wa.Left + Math.Max(0, (wa.Width - Width) / 2);
                Top = wa.Top + Math.Max(0, (wa.Height - Height) / 2);
            }
        }
        catch { }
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
                    string trimmed = line.TrimStart();
                    if (trimmed.StartsWith("GEMINI_API_KEY=", StringComparison.OrdinalIgnoreCase))
                    {
                        string val = trimmed[(trimmed.IndexOf('=') + 1)..].Trim().Trim('"').Trim('\'');
                        if (!string.IsNullOrEmpty(val))
                        {
                            // Never store raw secret in .Tag or render it in cleartext
                            _hasExistingSavedKey = true;
                            ApiKeyPlaceholder.Text = "Existing Gemini API key saved (leave blank to keep, or paste new key)";
                            StatusLabel.Foreground = StatusGreen;
                            StatusLabel.Text = "✓ Existing Gemini API key detected & active";
                        }
                        break;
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
        ApiKeyBox.Password = maskedKey ?? string.Empty;
        ApiKeyPlaceholder.Visibility = string.IsNullOrEmpty(ApiKeyBox.Password) ? Visibility.Visible : Visibility.Collapsed;
        StatusLabel.Foreground = StatusGreen;
        StatusLabel.Text = statusText;
        ApplyModeVisuals();
    }

    private void ApplyModeVisuals()
    {
        var activeBg = Freeze(Color.FromArgb(32, 255, 255, 255));
        var activeBorder = Freeze(Color.FromArgb(150, 255, 255, 255));
        var idleBg = Freeze(Color.FromArgb(12, 255, 255, 255));
        var idleBorder = Freeze(Color.FromArgb(36, 255, 255, 255));
        var white = Freeze(Colors.White);
        var muted = Freeze(Color.FromRgb(142, 142, 147));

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
        if (e.LeftButton == MouseButtonState.Pressed)
            try { DragMove(); } catch { }
    }

    private void OnSelectVoiceMode(object sender, MouseButtonEventArgs e)
    {
        _voiceMode = true;
        StatusLabel.Foreground = StatusGreen;
        StatusLabel.Text = _hasExistingSavedKey
            ? "✓ Existing Gemini API key detected & active"
            : "Gemini Live Voice selected (Free AI Studio key or BYOK)";
        ApplyModeVisuals();
    }

    private void OnSelectFreeMode(object sender, MouseButtonEventArgs e)
    {
        _voiceMode = false;
        StatusLabel.Foreground = StatusGreen;
        StatusLabel.Text = "✓ $0.00 Free Local Mode selected — zero API costs";
        ApplyModeVisuals();
    }

    private void OnKeyPasswordChanged(object sender, RoutedEventArgs e)
    {
        ApiKeyPlaceholder.Visibility = string.IsNullOrEmpty(ApiKeyBox.Password) ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnOpenAiStudioClick(object sender, RoutedEventArgs e)
    {
        try { Process.Start(new ProcessStartInfo("https://aistudio.google.com/apikey") { UseShellExecute = true }); }
        catch { }
    }

    private void OnCloseClick(object sender, RoutedEventArgs e) => Close();

    private void OnFinishClick(object sender, RoutedEventArgs e)
    {
        var enc = new UTF8Encoding(false);
        try
        {
            string cfgDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config", "deskdive");
            // Harden directory ACL BEFORE writing any secret files
            if (!OpalSecurity.HardenUserDirectory(cfgDir))
            {
                if (!Directory.Exists(cfgDir))
                    Directory.CreateDirectory(cfgDir);
            }

            string envPath = Path.Combine(cfgDir, "env");
            string configPath = Path.Combine(cfgDir, "config.toml");
            string backupConfigPath = Path.Combine(cfgDir, "config.backup.toml");

            if (_voiceMode)
            {
                string enteredKey = ApiKeyBox.Password;
                if (!string.IsNullOrEmpty(enteredKey))
                {
                    // Strictly reject CR, LF, whitespace, quotes, or shell metacharacters
                    if (!StrictApiKeyRegex.IsMatch(enteredKey))
                    {
                        StatusLabel.Foreground = StatusError;
                        StatusLabel.Text = "Invalid API key format (use letters, digits, '_' and '-' only — no spaces)";
                        return;
                    }
                    MergeEnvKeyAtomically(envPath, "GEMINI_API_KEY", enteredKey, enc);
                    _hasExistingSavedKey = true;
                }

                // Ensure active config.toml points to Gemini Voice (restore backup if previously switched to Free Local Mode)
                bool isCurrentlyOffline = File.Exists(configPath) &&
                    File.ReadAllText(configPath, Encoding.UTF8).Contains("ollama_local", StringComparison.OrdinalIgnoreCase);

                if (!File.Exists(configPath) || isCurrentlyOffline)
                {
                    if (isCurrentlyOffline && File.Exists(backupConfigPath))
                    {
                        string restored = File.ReadAllText(backupConfigPath, Encoding.UTF8);
                        WriteTextAtomically(configPath, restored, enc, hardenFile: true);
                    }
                    else
                    {
                        WriteTextAtomically(configPath, DefaultVoiceConfigToml, enc, hardenFile: true);
                    }
                }
            }
            else
            {
                // Activate $0 Free Local Mode in the ACTUAL active config.toml, backing up any prior custom config first
                if (File.Exists(configPath))
                {
                    string existing = File.ReadAllText(configPath, Encoding.UTF8);
                    if (!existing.Contains("ollama_local", StringComparison.OrdinalIgnoreCase))
                    {
                        WriteTextAtomically(backupConfigPath, existing, enc, hardenFile: true);
                    }
                }
                WriteTextAtomically(configPath, FreeLocalConfigToml, enc, hardenFile: true);
            }

            string onboardedPath = Path.Combine(cfgDir, "opal_onboarded.json");
            string onboardedJson =
                $"{{\"mode\":\"{(_voiceMode ? "voice" : "free_local")}\",\"rear_mouse\":{(ChkMouseSide.IsChecked == true ? "true" : "false")},\"fullscreen_hide\":{(ChkFullscreenHide.IsChecked == true ? "true" : "false")}}}\n";
            WriteTextAtomically(onboardedPath, onboardedJson, enc, hardenFile: true);

            AutostartHelper.SetEnabled(ChkAutostart.IsChecked == true);
            _onApplyPreferences?.Invoke(ChkMouseSide.IsChecked == true, ChkFullscreenHide.IsChecked == true);
        }
        catch (Exception ex)
        {
            StatusLabel.Foreground = StatusError;
            StatusLabel.Text = $"Could not save setup: {ex.Message}";
            return;
        }

        Close();
    }

    private static void MergeEnvKeyAtomically(string envPath, string keyName, string value, Encoding enc)
    {
        var lines = new List<string>();
        bool replaced = false;

        if (File.Exists(envPath))
        {
            foreach (string rawLine in File.ReadAllLines(envPath, Encoding.UTF8))
            {
                string trimmed = rawLine.TrimStart();
                if (!trimmed.StartsWith('#') && trimmed.StartsWith(keyName + "=", StringComparison.OrdinalIgnoreCase))
                {
                    if (!replaced)
                    {
                        lines.Add($"{keyName}={value}");
                        replaced = true;
                    }
                }
                else
                {
                    lines.Add(rawLine);
                }
            }
        }

        if (!replaced)
            lines.Add($"{keyName}={value}");

        string content = string.Join("\n", lines).TrimEnd('\n') + "\n";
        WriteTextAtomically(envPath, content, enc, hardenFile: true);
    }

    private static void WriteTextAtomically(string targetPath, string content, Encoding enc, bool hardenFile)
    {
        string tmp = $"{targetPath}.{Guid.NewGuid():N}.tmp";
        try
        {
            File.WriteAllText(tmp, content, enc);
            if (hardenFile) OpalSecurity.HardenUserFile(tmp);
            File.Move(tmp, targetPath, overwrite: true);
            if (hardenFile) OpalSecurity.HardenUserFile(targetPath);
        }
        catch
        {
            try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
            throw;
        }
    }
}
