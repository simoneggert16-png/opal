using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows.Input;

namespace Opal.Services;

/// <summary>
/// Universal mouse-button &amp; keyboard-shortcut configuration for Opal.
/// Supports EVERY mouse (XButton1, XButton2, Middle, BrowserBack, or any custom key mapped by
/// Logitech Options+, G-Hub, Razer Synapse, Corsair iCUE, SteelSeries GG) and every Win32 hotkey chord.
/// Persisted in %LOCALAPPDATA%\Opal\input_bindings.json and applied live with zero restart.
/// </summary>
public sealed class OpalInputBindings
{
    /// <summary>Mouse/key trigger for Opal Voice: "XButton1" | "XButton2" | "Middle" | "None" | "Key:&lt;vk&gt;".</summary>
    [JsonPropertyName("voice_mouse_trigger")]
    public string VoiceMouseTrigger { get; set; } = "XButton1";

    /// <summary>Mouse/key trigger for Flow Dictation: "XButton2" | "XButton1" | "Middle" | "None" | "Key:&lt;vk&gt;".</summary>
    [JsonPropertyName("flow_mouse_trigger")]
    public string FlowMouseTrigger { get; set; } = "XButton2";

    [JsonPropertyName("hotkey_toggle_island")]
    public string ToggleIslandHotkey { get; set; } = "Ctrl+Shift+Space";

    [JsonPropertyName("hotkey_toggle_voice")]
    public string ToggleVoiceHotkey { get; set; } = "Ctrl+Alt+Space";

    [JsonPropertyName("hotkey_toggle_flow")]
    public string ToggleFlowHotkey { get; set; } = "Ctrl+Shift+D";

    [JsonPropertyName("hotkey_toggle_cursor")]
    public string ToggleCursorHotkey { get; set; } = "Ctrl+Alt+C";

    [JsonPropertyName("hotkey_toggle_vscreen")]
    public string ToggleVirtualScreenHotkey { get; set; } = "Ctrl+Alt+V";

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "input_bindings.json");

    public static OpalInputBindings Load()
    {
        try
        {
            if (File.Exists(SettingsPath))
            {
                var parsed = JsonSerializer.Deserialize<OpalInputBindings>(File.ReadAllText(SettingsPath), JsonOpts);
                if (parsed is not null) return parsed;
            }
        }
        catch { }
        return new OpalInputBindings();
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

    public static string FormatTriggerLabel(string? trigger)
    {
        if (string.IsNullOrWhiteSpace(trigger) || trigger.Equals("None", StringComparison.OrdinalIgnoreCase))
            return "Disabled";
        if (trigger.Equals("XButton1", StringComparison.OrdinalIgnoreCase)) return "Rear Side Button (Mouse 4)";
        if (trigger.Equals("XButton2", StringComparison.OrdinalIgnoreCase)) return "Forward Side Button (Mouse 5)";
        if (trigger.Equals("Middle", StringComparison.OrdinalIgnoreCase)) return "Middle Mouse Button";
        if (trigger.StartsWith("Key:", StringComparison.OrdinalIgnoreCase) &&
            uint.TryParse(trigger[4..], out uint vk))
        {
            var wpfKey = KeyInterop.KeyFromVirtualKey((int)vk);
            return $"Mouse / Key ({wpfKey})";
        }
        return trigger;
    }

    public static bool TryParseHotkey(string? chord, out uint modifiers, out uint vk)
    {
        modifiers = NativeMethods.MOD_NOREPEAT;
        vk = 0;
        if (string.IsNullOrWhiteSpace(chord) || chord.Equals("None", StringComparison.OrdinalIgnoreCase))
            return false;

        string[] parts = chord.Split('+', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        foreach (string p in parts)
        {
            if (p.Equals("Ctrl", StringComparison.OrdinalIgnoreCase) || p.Equals("Control", StringComparison.OrdinalIgnoreCase))
                modifiers |= NativeMethods.MOD_CONTROL;
            else if (p.Equals("Alt", StringComparison.OrdinalIgnoreCase))
                modifiers |= NativeMethods.MOD_ALT;
            else if (p.Equals("Shift", StringComparison.OrdinalIgnoreCase))
                modifiers |= NativeMethods.MOD_SHIFT;
            else if (p.Equals("Win", StringComparison.OrdinalIgnoreCase))
                modifiers |= NativeMethods.MOD_WIN;
            else if (p.Equals("Space", StringComparison.OrdinalIgnoreCase))
                vk = NativeMethods.VK_SPACE;
            else if (Enum.TryParse<Key>(p, ignoreCase: true, out var key))
                vk = (uint)KeyInterop.VirtualKeyFromKey(key);
        }
        return vk != 0;
    }

    public static string FormatKeyChord(ModifierKeys mods, Key key)
    {
        if (key is Key.LeftCtrl or Key.RightCtrl or Key.LeftAlt or Key.RightAlt
            or Key.LeftShift or Key.RightShift or Key.LWin or Key.RWin or Key.System)
            return string.Empty;

        var parts = new List<string>(4);
        if (mods.HasFlag(ModifierKeys.Control)) parts.Add("Ctrl");
        if (mods.HasFlag(ModifierKeys.Alt)) parts.Add("Alt");
        if (mods.HasFlag(ModifierKeys.Shift)) parts.Add("Shift");
        if (mods.HasFlag(ModifierKeys.Windows)) parts.Add("Win");
        parts.Add(key.ToString());
        return string.Join("+", parts);
    }
}
