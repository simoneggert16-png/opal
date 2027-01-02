using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Opal.Services;

/// <summary>
/// Persists user behavior and HUD telemetry preferences in %LOCALAPPDATA%\Opal\behavior_prefs.json
/// using atomic unique temp-file writes and strict per-user NTFS ACL hardening.
/// </summary>
public sealed class OpalBehaviorSettings
{
    private static readonly object FileLock = new();

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    [JsonPropertyName("keep_mouse_free")]
    public bool KeepMouseFree { get; set; } = false;

    [JsonPropertyName("silent_replies")]
    public bool SilentReplies { get; set; } = false;

    [JsonPropertyName("auto_escalate_hard_tasks")]
    public bool AutoEscalateHardTasks { get; set; } = true;

    [JsonPropertyName("show_latency_chip")]
    public bool ShowLatencyChip { get; set; } = true;

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "behavior_prefs.json");

    public OpalBehaviorSettings Snapshot() => new()
    {
        KeepMouseFree = KeepMouseFree,
        SilentReplies = SilentReplies,
        AutoEscalateHardTasks = AutoEscalateHardTasks,
        ShowLatencyChip = ShowLatencyChip
    };

    public static OpalBehaviorSettings Load() => Load(SettingsPath);

    public static OpalBehaviorSettings Load(string path)
    {
        lock (FileLock)
        {
            try
            {
                if (!File.Exists(path)) return new OpalBehaviorSettings();
                using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                var parsed = JsonSerializer.Deserialize<OpalBehaviorSettings>(fs, JsonOpts);
                return parsed ?? new OpalBehaviorSettings();
            }
            catch
            {
                return new OpalBehaviorSettings();
            }
        }
    }

    public void Save() => Save(SettingsPath);

    public void Save(string path)
    {
        OpalBehaviorSettings snap = Snapshot();
        lock (FileLock)
        {
            string tmp = $"{path}.{Guid.NewGuid():N}.tmp";
            try
            {
                string? dir = Path.GetDirectoryName(path);
                if (!string.IsNullOrEmpty(dir))
                {
                    if (!OpalSecurity.HardenUserDirectory(dir))
                        Directory.CreateDirectory(dir);
                }
                string json = JsonSerializer.Serialize(snap, JsonOpts);
                File.WriteAllText(tmp, json + "\n", new UTF8Encoding(false));
                OpalSecurity.HardenUserFile(tmp);
                File.Move(tmp, path, overwrite: true);
                OpalSecurity.HardenUserFile(path);
            }
            catch
            {
                try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
            }
        }
    }
}
