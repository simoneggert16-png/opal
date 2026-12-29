using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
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

    /// <summary>Local faster-whisper model size: tiny | base | small | medium | large-v3-turbo | large-v3</summary>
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

    /// <summary>-1 = Auto (Windows default / WAVE_MAPPER), otherwise WinMM waveIn device ID.</summary>
    [JsonPropertyName("mic_device_id")]
    public int MicDeviceId { get; set; } = -1;

    /// <summary>Persisted WinMM device name so microphone selection survives USB device index shifts.</summary>
    [JsonPropertyName("mic_device_name")]
    public string MicDeviceName { get; set; } = "";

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

    // Preserves raw DPAPI blob if decryption failed on Load() so Save() does not wipe the stored secret.
    private string? _preservedEncryptedGroqKey;

    private static readonly object SaveLock = new();
    private static readonly object HistoryLock = new();
    private static int _dirHardened;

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

    private sealed class FlowSettingsSnapshot
    {
        [JsonPropertyName("provider")] public string Provider { get; set; } = "Auto";
        [JsonPropertyName("local_whisper_model")] public string LocalWhisperModel { get; set; } = "small";
        [JsonPropertyName("groq_api_key")] public string GroqApiKey { get; set; } = "";
        [JsonPropertyName("smart_cleanup")] public bool SmartCleanup { get; set; } = true;
        [JsonPropertyName("voice_edit_enabled")] public bool VoiceEditEnabled { get; set; }
        [JsonPropertyName("tone_mode")] public string ToneMode { get; set; } = "Auto";
        [JsonPropertyName("language")] public string Language { get; set; } = "Auto";
        [JsonPropertyName("swiss_german_to_high_german")] public bool SwissGermanToHighGerman { get; set; }
        [JsonPropertyName("swiss_ss")] public bool SwissOrthographySs { get; set; }
        [JsonPropertyName("translate_to_english")] public bool TranslateToEnglish { get; set; }
        [JsonPropertyName("whisper_quiet_boost")] public bool WhisperQuietBoost { get; set; }
        [JsonPropertyName("preserve_clipboard")] public bool PreserveClipboard { get; set; } = true;
        [JsonPropertyName("mic_device_id")] public int MicDeviceId { get; set; } = -1;
        [JsonPropertyName("mic_device_name")] public string MicDeviceName { get; set; } = "";
        [JsonPropertyName("dictionary")] public List<string> Dictionary { get; set; } = new();
        [JsonPropertyName("corrections")] public List<FlowCorrectionRule> Corrections { get; set; } = new();
        [JsonPropertyName("snippets")] public List<FlowSnippet> Snippets { get; set; } = new();
    }

    private static string ReadAllTextShared(string path)
    {
        using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        using var sr = new StreamReader(fs, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
        return sr.ReadToEnd();
    }

    public static FlowSettings Load()
    {
        for (int attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                string raw = ReadAllTextShared(SettingsPath);
                var parsed = JsonSerializer.Deserialize<FlowSettings>(raw, JsonOpts);
                if (parsed is null) return new FlowSettings();

                parsed.Dictionary ??= new List<string>();
                parsed.Corrections ??= new List<FlowCorrectionRule>();
                parsed.Snippets ??= new List<FlowSnippet>();
                parsed.MicDeviceName ??= "";

                string rawStoredKey = (parsed.GroqApiKey ?? "").Trim();
                if (OpalSecurity.IsProtectedFormat(rawStoredKey))
                {
                    string decrypted = OpalSecurity.UnprotectSecret(rawStoredKey);
                    if (string.IsNullOrEmpty(decrypted))
                    {
                        // Preserve undecryptable ciphertext so subsequent unrelated saves never blank it out
                        parsed._preservedEncryptedGroqKey = rawStoredKey;
                        parsed.GroqApiKey = string.Empty;
                    }
                    else
                    {
                        parsed._preservedEncryptedGroqKey = null;
                        parsed.GroqApiKey = decrypted;
                    }
                }
                else if (!string.IsNullOrEmpty(rawStoredKey))
                {
                    // Transparently migrate legacy plaintext Groq API key to Windows DPAPI CurrentUser encryption
                    parsed.GroqApiKey = rawStoredKey;
                    try { parsed.Save(); } catch { }
                }

                return parsed;
            }
            catch (FileNotFoundException)
            {
                return new FlowSettings();
            }
            catch (DirectoryNotFoundException)
            {
                return new FlowSettings();
            }
            catch (IOException) when (attempt < 2)
            {
                Thread.Sleep(25);
            }
            catch (JsonException)
            {
                // Corrupt JSON: do not overwrite the file; return safe in-memory defaults
                return new FlowSettings();
            }
            catch
            {
                return new FlowSettings();
            }
        }
        return new FlowSettings();
    }

    private static void EnsureHardenedDirectoryOnce(string? dir)
    {
        if (string.IsNullOrEmpty(dir)) return;
        if (Volatile.Read(ref _dirHardened) == 1 && Directory.Exists(dir)) return;
        if (OpalSecurity.HardenUserDirectory(dir))
        {
            Volatile.Write(ref _dirHardened, 1);
        }
        else
        {
            Directory.CreateDirectory(dir);
        }
    }

    public void Save()
    {
        lock (SaveLock)
        {
            string? dir = Path.GetDirectoryName(SettingsPath);
            EnsureHardenedDirectoryOnce(dir);

            var cleanDict = (Dictionary ?? new List<string>())
                .Select(w => (w ?? "").Trim())
                .Where(w => w.Length > 0 && w.Length <= 80)
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .Take(1000)
                .ToList();
            var cleanCorr = (Corrections ?? new List<FlowCorrectionRule>())
                .Where(c => c is not null && !string.IsNullOrWhiteSpace(c.Wrong) && !string.IsNullOrWhiteSpace(c.Right))
                .Select(c => new FlowCorrectionRule { Wrong = c.Wrong.Trim(), Right = c.Right.Trim() })
                .ToList();
            var cleanSnip = (Snippets ?? new List<FlowSnippet>())
                .Where(s => s is not null && !string.IsNullOrWhiteSpace(s.Trigger) && !string.IsNullOrWhiteSpace(s.Expansion))
                .Select(s => new FlowSnippet { Trigger = s.Trigger.Trim(), Expansion = s.Expansion.Trim() })
                .ToList();

            Dictionary = cleanDict;
            Corrections = cleanCorr;
            Snippets = cleanSnip;

            // Never mutate this.GroqApiKey in place and NEVER write plaintext secrets to disk.
            string plainGroq = (GroqApiKey ?? "").Trim();
            string storedGroq;
            if (!string.IsNullOrEmpty(plainGroq))
            {
                // Fail-closed: if DPAPI throws CryptographicException, propagate without writing plaintext.
                storedGroq = OpalSecurity.ProtectSecret(plainGroq);
                _preservedEncryptedGroqKey = null;
            }
            else if (!string.IsNullOrEmpty(_preservedEncryptedGroqKey))
            {
                storedGroq = _preservedEncryptedGroqKey;
            }
            else
            {
                storedGroq = string.Empty;
            }

            var snapshot = new FlowSettingsSnapshot
            {
                Provider = Provider ?? "Auto",
                LocalWhisperModel = LocalWhisperModel ?? "small",
                GroqApiKey = storedGroq,
                SmartCleanup = SmartCleanup,
                VoiceEditEnabled = VoiceEditEnabled,
                ToneMode = ToneMode ?? "Auto",
                Language = Language ?? "Auto",
                SwissGermanToHighGerman = SwissGermanToHighGerman,
                SwissOrthographySs = SwissOrthographySs,
                TranslateToEnglish = TranslateToEnglish,
                WhisperQuietBoost = WhisperQuietBoost,
                PreserveClipboard = PreserveClipboard,
                MicDeviceId = MicDeviceId,
                MicDeviceName = MicDeviceName ?? "",
                Dictionary = cleanDict,
                Corrections = cleanCorr,
                Snippets = cleanSnip
            };

            string tmp = $"{SettingsPath}.{Guid.NewGuid():N}.tmp";
            try
            {
                File.WriteAllText(tmp, JsonSerializer.Serialize(snapshot, JsonOpts), new UTF8Encoding(false));
                OpalSecurity.HardenUserFile(tmp);
                File.Move(tmp, SettingsPath, overwrite: true);
                OpalSecurity.HardenUserFile(SettingsPath);
            }
            catch (CryptographicException)
            {
                try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
                throw;
            }
            catch
            {
                try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
                throw;
            }
        }
    }

    public static List<FlowHistoryItem> LoadHistory()
    {
        try
        {
            if (File.Exists(HistoryPath))
            {
                var list = JsonSerializer.Deserialize<List<FlowHistoryItem>>(ReadAllTextShared(HistoryPath), JsonOpts);
                if (list is not null) return list;
            }
        }
        catch { }
        return new List<FlowHistoryItem>();
    }

    public static void AppendHistory(FlowHistoryItem item)
    {
        lock (HistoryLock)
        {
            string tmp = $"{HistoryPath}.{Guid.NewGuid():N}.tmp";
            try
            {
                var list = LoadHistory();
                list.Insert(0, item);
                if (list.Count > 60) list.RemoveRange(60, list.Count - 60);
                string? dir = Path.GetDirectoryName(HistoryPath);
                EnsureHardenedDirectoryOnce(dir);
                File.WriteAllText(tmp, JsonSerializer.Serialize(list, JsonOpts), new UTF8Encoding(false));
                OpalSecurity.HardenUserFile(tmp);
                File.Move(tmp, HistoryPath, overwrite: true);
                OpalSecurity.HardenUserFile(HistoryPath);
            }
            catch
            {
                try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
            }
        }
    }

    public static void ClearHistory()
    {
        lock (HistoryLock)
        {
            try { if (File.Exists(HistoryPath)) File.Delete(HistoryPath); } catch { }
        }
    }
}
