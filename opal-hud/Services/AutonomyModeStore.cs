using System.IO;
using System.Text;
using System.Text.Json;

namespace Opal.Services;

/// <summary>
/// Antigravity-style 4-mode autonomy selector persisted in ~/.config/deskdive/autonomy_mode.json
/// and read live by DeskDive without restart:
/// - manual: Manuell — maximale Kontrolle (Agenten Read-Only, kritische Aktionen geblockt)
/// - safe:   Sicher — Lesen, Web &amp; Obsidian Vault autonom
/// - auto:   Auto (Empfohlen) — Code-Edits &amp; Apps autonom, Schutz vor destruktiven/Secret-Aktionen
/// - turbo:  Turbo — alles erlaubt, volle Autonomie ohne Limits
/// </summary>
public static class AutonomyModeStore
{
    private static readonly object SaveLock = new();

    public static readonly (string Id, string Label)[] Modes =
    [
        ("manual", "Manuell  —  Immer bestätigen / Read-Only"),
        ("safe",   "Sicher   —  Lesen, Web & Obsidian Vault"),
        ("auto",   "Auto     —  Code & Apps autonom (Empfohlen)"),
        ("turbo",  "Turbo    —  Alles erlaubt (Volle Power)")
    ];

    public static string ConfigPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        ".config", "deskdive", "autonomy_mode.json");

    public static string Load()
    {
        if (!File.Exists(ConfigPath)) return "auto";
        try
        {
            using var fs = new FileStream(ConfigPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var doc = JsonDocument.Parse(fs);
            if (doc.RootElement.TryGetProperty("mode", out var m) && m.ValueKind == JsonValueKind.String)
            {
                string val = (m.GetString() ?? string.Empty).Trim().ToLowerInvariant();
                if (Modes.Any(x => x.Id == val)) return val;
            }
            // Existing file has corrupt/unrecognized mode -> fail-safe to most restrictive mode
            return "manual";
        }
        catch
        {
            // Existing file is unreadable or malformed -> fail-safe to manual
            return "manual";
        }
    }

    public static string DisplayName(string id) => (id ?? "").Trim().ToLowerInvariant() switch
    {
        "manual" => "Manuell",
        "safe" => "Sicher",
        "turbo" => "Turbo",
        _ => "Auto"
    };

    public static void Save(string modeId)
    {
        lock (SaveLock)
        {
            string tmp = $"{ConfigPath}.{Guid.NewGuid():N}.tmp";
            try
            {
                string candidate = (modeId ?? string.Empty).Trim().ToLowerInvariant();
                string normalized = Modes.Any(x => x.Id == candidate) ? candidate : "auto";
                string? dir = Path.GetDirectoryName(ConfigPath);
                if (!string.IsNullOrEmpty(dir))
                {
                    if (!OpalSecurity.HardenUserDirectory(dir))
                        Directory.CreateDirectory(dir);
                }
                var json = JsonSerializer.Serialize(
                    new { mode = normalized },
                    new JsonSerializerOptions { WriteIndented = true });
                File.WriteAllText(tmp, json + "\n", new UTF8Encoding(false));
                OpalSecurity.HardenUserFile(tmp);
                File.Move(tmp, ConfigPath, overwrite: true);
                OpalSecurity.HardenUserFile(ConfigPath);
            }
            catch
            {
                try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
            }
        }
    }
}
