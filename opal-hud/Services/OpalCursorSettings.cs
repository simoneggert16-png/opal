using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using Color = System.Windows.Media.Color;

namespace Opal.Services;

public sealed class OpalCursorSettings
{
    /// <summary>Master toggle to enable/disable the real-time Opal Signature Obsidian Cursor overlay.</summary>
    [JsonPropertyName("enabled")]
    public bool Enabled { get; set; } = true;

    /// <summary>"Auto" (shows smoothly whenever Opal acts/clicks/types) or "Always" (follows cursor 24/7).</summary>
    [JsonPropertyName("mode")]
    public string Mode { get; set; } = "Auto";

    /// <summary>Show compact obsidian Liquid Glass action pill beside pointer ("Opal · Clicking").</summary>
    [JsonPropertyName("show_badge")]
    public bool ShowActionBadge { get; set; } = true;

    /// <summary>Accent tint on rim &amp; jewel dot: "Pure" (Default B&amp;W) | "Ice" | "Emerald" | "Amber" | "Crimson".</summary>
    [JsonPropertyName("accent")]
    public string Accent { get; set; } = "Pure";

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "cursor_settings.json");

    public static OpalCursorSettings Load()
    {
        try
        {
            if (File.Exists(SettingsPath))
            {
                var parsed = JsonSerializer.Deserialize<OpalCursorSettings>(File.ReadAllText(SettingsPath), JsonOpts);
                if (parsed is not null) return parsed;
            }
        }
        catch { }
        return new OpalCursorSettings();
    }

    public void Save()
    {
        try
        {
            string? dir = Path.GetDirectoryName(SettingsPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            string tmp = SettingsPath + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(this, JsonOpts));
            File.Move(tmp, SettingsPath, overwrite: true);
        }
        catch { }
    }

    public Color GetAccentColor() => Accent?.ToLowerInvariant() switch
    {
        "ice" => Color.FromRgb(56, 189, 248),
        "emerald" => Color.FromRgb(52, 211, 153),
        "amber" => Color.FromRgb(251, 191, 36),
        "crimson" => Color.FromRgb(251, 113, 133),
        _ => Color.FromRgb(245, 245, 247) // Pure Stealth Monochrome Black & White default!
    };
}
