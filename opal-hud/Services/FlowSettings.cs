using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Opal.Services;

public sealed class FlowCorrectionRule
{
    [JsonPropertyName("wrong")]
    public string Wrong { get; set; } = "";

    [JsonPropertyName("right")]
    public string Right { get; set; } = "";
}

public sealed class FlowSnippet
{
    [JsonPropertyName("trigger")]
    public string Trigger { get; set; } = "";

    [JsonPropertyName("expansion")]
    public string Expansion { get; set; } = "";
}

public sealed class FlowHistoryItem
{
    [JsonPropertyName("timestamp")]
    public DateTime Timestamp { get; set; } = DateTime.Now;

    [JsonPropertyName("app")]
    public string App { get; set; } = "Desktop";

    [JsonPropertyName("mode")]
    public string Mode { get; set; } = "Dictate"; // Dictate | Edit | Snippet

    [JsonPropertyName("instruction")]
    public string Instruction { get; set; } = "";

    [JsonPropertyName("text")]
    public string Text { get; set; } = "";

    [JsonPropertyName("engine")]
    public string Engine { get; set; } = "";

    [JsonPropertyName("words")]
    public int Words { get; set; }
}

public sealed class FlowSettings
{
    /// <summary>Auto | LocalWhisper | Gemini | Groq</summary>
    [JsonPropertyName("provider")]
    public string Provider { get; set; } = "Auto";

    /// <summary>Local faster-whisper model size: base | small | medium | large-v3-turbo</summary>
    [JsonPropertyName("local_whisper_model")]
    public string LocalWhisperModel { get; set; } = "small";

    /// <summary>Optional Groq API key (for ultra-fast Whisper v3 Turbo + Llama 70B).</summary>
    [JsonPropertyName("groq_api_key")]
    public string GroqApiKey { get; set; } = "";

    /// <summary>Smart AI cleanup: removes filler words, fixes self-corrections &amp; punctuation. Off = exact verbatim.</summary>
    [JsonPropertyName("smart_cleanup")]
    public bool SmartCleanup { get; set; } = true;

    /// <summary>Opt-in Voice Editing: when text is selected in any app, spoken audio edits/rewrites that selection instead of plain dictation.</summary>
    [JsonPropertyName("voice_edit_enabled")]
    public bool VoiceEditEnabled { get; set; } = false;

    /// <summary>Auto | Casual | Professional | Verbatim</summary>
    [JsonPropertyName("tone_mode")]
    public string ToneMode { get; set; } = "Auto";

    /// <summary>Auto | de | de-CH | en | fr | it</summary>
    [JsonPropertyName("language")]
    public string Language { get; set; } = "Auto";

    /// <summary>Convert Swiss German dialect smoothly into crisp High German (English stays English).</summary>
    [JsonPropertyName("swiss_german_to_high_german")]
    public bool SwissGermanToHighGerman { get; set; } =
        CultureInfo.CurrentCulture.Name.Equals("de-CH", StringComparison.OrdinalIgnoreCase);

    /// <summary>Use Swiss 'ss' instead of 'ß'.</summary>
    [JsonPropertyName("swiss_ss")]
    public bool SwissOrthographySs { get; set; } =
        CultureInfo.CurrentCulture.Name.Equals("de-CH", StringComparison.OrdinalIgnoreCase);

    /// <summary>Translate any spoken language directly into clean English text.</summary>
    [JsonPropertyName("translate_to_english")]
    public bool TranslateToEnglish { get; set; } = false;

    /// <summary>Whisper Mode: +8 dB soft-limited mic boost for quiet late-night speaking.</summary>
    [JsonPropertyName("whisper_quiet_boost")]
    public bool WhisperQuietBoost { get; set; } = false;

    /// <summary>Preserve &amp; restore user's previous clipboard after pasting dictated text.</summary>
    [JsonPropertyName("preserve_clipboard")]
    public bool PreserveClipboard { get; set; } = true;

    /// <summary>-1 = Auto (best physical mic), otherwise WinMM waveIn device ID.</summary>
    [JsonPropertyName("mic_device_id")]
    public int MicDeviceId { get; set; } = -1;

    /// <summary>Custom Dictionary (Wörterbibliothek): difficult words, names, brands &amp; jargon.</summary>
    [JsonPropertyName("dictionary")]
    public List<string> Dictionary { get; set; } = new()
    {
        "Opal",
        "DeskDive",
        "Antigravity",
        "Claude Code",
        "Codex",
        "Windows 11",
        "Liquid Glass",
        "GitHub"
    };

    /// <summary>Optional exact Wrong -&gt; Right post-replacement rules for tricky proper nouns.</summary>
    [JsonPropertyName("corrections")]
    public List<FlowCorrectionRule> Corrections { get; set; } = new();

    /// <summary>Voice Snippets: short trigger phrase expands into a full reusable text block.</summary>
    [JsonPropertyName("snippets")]
    public List<FlowSnippet> Snippets { get; set; } = new()
    {
        new() { Trigger = "opal link", Expansion = "https://opalbridge.ch" },
        new() { Trigger = "opal repo", Expansion = "https://github.com/simoneggert16-png/opal" }
    };

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "flow_settings.json");

    public static string HistoryPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "flow_history.json");

    public static FlowSettings Load()
    {
        try
        {
            if (File.Exists(SettingsPath))
            {
                string raw = File.ReadAllText(SettingsPath);
                var parsed = JsonSerializer.Deserialize<FlowSettings>(raw, JsonOpts);
                if (parsed is not null)
                {
                    parsed.Dictionary ??= new List<string>();
                    parsed.Corrections ??= new List<FlowCorrectionRule>();
                    parsed.Snippets ??= new List<FlowSnippet>();

                    // Transparently migrate legacy plaintext Groq API key to Windows DPAPI CurrentUser encryption
                    bool needsMigration = !string.IsNullOrWhiteSpace(parsed.GroqApiKey)
                        && !OpalSecurity.IsProtectedFormat(parsed.GroqApiKey);
                    parsed.GroqApiKey = OpalSecurity.UnprotectSecret(parsed.GroqApiKey);
                    if (needsMigration)
                        parsed.Save();

                    return parsed;
                }
            }
        }
        catch { }
        return new FlowSettings();
    }

    public void Save()
    {
        try
        {
            string? dir = Path.GetDirectoryName(SettingsPath);
            if (!string.IsNullOrEmpty(dir))
            {
                Directory.CreateDirectory(dir);
                OpalSecurity.HardenUserDirectory(dir);
            }
            Dictionary = Dictionary
                .Select(w => w.Trim())
                .Where(w => w.Length > 0 && w.Length <= 80)
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .Take(1000)
                .ToList();
            Corrections = Corrections
                .Where(c => !string.IsNullOrWhiteSpace(c.Wrong) && !string.IsNullOrWhiteSpace(c.Right))
                .ToList();
            Snippets = Snippets
                .Where(s => !string.IsNullOrWhiteSpace(s.Trigger) && !string.IsNullOrWhiteSpace(s.Expansion))
                .ToList();

            // Never write plaintext API keys to disk — encrypt with Windows DPAPI (CurrentUser scope)
            string plainGroq = GroqApiKey;
            try
            {
                GroqApiKey = OpalSecurity.ProtectSecret(plainGroq);
                string tmp = SettingsPath + ".tmp";
                File.WriteAllText(tmp, JsonSerializer.Serialize(this, JsonOpts));
                File.Move(tmp, SettingsPath, overwrite: true);
            }
            finally
            {
                GroqApiKey = plainGroq;
            }
        }
        catch { }
    }

    public static List<FlowHistoryItem> LoadHistory()
    {
        try
        {
            if (File.Exists(HistoryPath))
            {
                var list = JsonSerializer.Deserialize<List<FlowHistoryItem>>(File.ReadAllText(HistoryPath), JsonOpts);
                if (list is not null) return list;
            }
        }
        catch { }
        return new List<FlowHistoryItem>();
    }

    public static void AppendHistory(FlowHistoryItem item)
    {
        try
        {
            var list = LoadHistory();
            list.Insert(0, item);
            if (list.Count > 60) list.RemoveRange(60, list.Count - 60);
            string? dir = Path.GetDirectoryName(HistoryPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            string tmp = HistoryPath + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(list, JsonOpts));
            File.Move(tmp, HistoryPath, overwrite: true);
        }
        catch { }
    }

    public static void ClearHistory()
    {
        try { if (File.Exists(HistoryPath)) File.Delete(HistoryPath); } catch { }
    }
}
