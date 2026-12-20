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
        try
        {
            if (!File.Exists(ConfigPath)) return "auto";
            using var doc = JsonDocument.Parse(File.ReadAllText(ConfigPath, Encoding.UTF8));
            if (doc.RootElement.TryGetProperty("mode", out var m) && m.ValueKind == JsonValueKind.String)
            {
                string val = (m.GetString() ?? "auto").Trim().ToLowerInvariant();
                if (Modes.Any(x => x.Id == val)) return val;
            }
        }
        catch { }
        return "auto";
    }

    public static string DisplayName(string id) => id switch
    {
        "manual" => "Manuell",
        "safe" => "Sicher",
        "turbo" => "Turbo",
        _ => "Auto"
    };

    public static void Save(string modeId)
    {
        try
        {
            string normalized = Modes.Any(x => x.Id == modeId) ? modeId : "auto";
            string? dir = Path.GetDirectoryName(ConfigPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            var json = JsonSerializer.Serialize(
                new { mode = normalized },
                new JsonSerializerOptions { WriteIndented = true });
            string tmp = ConfigPath + ".tmp";
            File.WriteAllText(tmp, json + "\n", new UTF8Encoding(false));
            File.Move(tmp, ConfigPath, overwrite: true);
        }
        catch { }
    }
}
