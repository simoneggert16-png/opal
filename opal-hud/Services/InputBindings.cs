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
    private static readonly Dictionary<string, Key> KeyAliases = new(StringComparer.OrdinalIgnoreCase)
    {
        ["-"] = Key.OemMinus,
        ["Minus"] = Key.OemMinus,
        ["="] = Key.OemPlus,
        ["+"] = Key.OemPlus,
        ["Plus"] = Key.OemPlus,
        [","] = Key.OemComma,
        ["."] = Key.OemPeriod,
        ["/"] = Key.OemQuestion,
        [";"] = Key.OemSemicolon,
        ["["] = Key.OemOpenBrackets,
        ["]"] = Key.OemCloseBrackets,
        ["`"] = Key.Oem3,
        ["\\"] = Key.OemPipe,
        ["'"] = Key.OemQuotes,
        ["Esc"] = Key.Escape,
        ["Escape"] = Key.Escape,
        ["Del"] = Key.Delete,
        ["Delete"] = Key.Delete,
        ["Backspace"] = Key.Back,
        ["PgUp"] = Key.PageUp,
        ["PgDn"] = Key.PageDown,
        ["NumpadEnter"] = Key.Return,
        ["Enter"] = Key.Return,
        ["Space"] = Key.Space
    };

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

    [JsonPropertyName("hotkey_toggle_mute")]
    public string ToggleMuteHotkey { get; set; } = "Ctrl+Alt+M";

    private static readonly object SaveLock = new();

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true
    };

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "input_bindings.json");

    public static OpalInputBindings Load() => Load(SettingsPath);

    public static OpalInputBindings Load(string path)
    {
        try
        {
            if (File.Exists(path))
            {
                using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                var parsed = JsonSerializer.Deserialize<OpalInputBindings>(fs, JsonOpts);
                if (parsed is not null)
                {
                    if (string.IsNullOrWhiteSpace(parsed.ToggleMuteHotkey))
                        parsed.ToggleMuteHotkey = "Ctrl+Alt+M";
                    return parsed;
                }
            }
        }
        catch { }
        return new OpalInputBindings();
    }

    public void Save() => Save(SettingsPath);

    public void Save(string path)
    {
        lock (SaveLock)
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
                File.WriteAllText(tmp, JsonSerializer.Serialize(this, JsonOpts) + "\n", new System.Text.UTF8Encoding(false));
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
            string keyLabel = wpfKey == Key.None ? $"0x{vk:X2}" : wpfKey.ToString();
            return $"Mouse / Key ({keyLabel})";
        }
        return trigger;
    }

    private static bool IsModifierKey(Key key) =>
        key is Key.None or Key.LeftCtrl or Key.RightCtrl or Key.LeftAlt or Key.RightAlt
            or Key.LeftShift or Key.RightShift or Key.LWin or Key.RWin or Key.System;

    private static bool IsModifierToken(string token) =>
        token.Equals("Ctrl", StringComparison.OrdinalIgnoreCase)
        || token.Equals("Control", StringComparison.OrdinalIgnoreCase)
        || token.Equals("Alt", StringComparison.OrdinalIgnoreCase)
        || token.Equals("Shift", StringComparison.OrdinalIgnoreCase)
        || token.Equals("Win", StringComparison.OrdinalIgnoreCase)
        || token.Equals("Windows", StringComparison.OrdinalIgnoreCase);

    private static bool IsStandaloneHotkeyKey(Key key) =>
        (key is >= Key.F1 and <= Key.F24 && key != Key.F12)
        || key is Key.Pause or Key.Scroll
            or Key.MediaNextTrack or Key.MediaPreviousTrack
            or Key.MediaStop or Key.MediaPlayPause or Key.SelectMedia;

    private static bool TryParseKeyToken(string token, out Key key)
    {
        key = Key.None;
        if (string.IsNullOrWhiteSpace(token) || IsModifierToken(token))
            return false;

        if (token.Length == 1 && token[0] is >= '0' and <= '9')
        {
            key = Key.D0 + (token[0] - '0');
            return true;
        }

        if (KeyAliases.TryGetValue(token, out var aliased))
        {
            key = aliased;
            return true;
        }

        // Only allow named enum tokens starting with a letter (blocks numeric Enum.TryParse like "1" -> Key.Cancel).
        if (char.IsLetter(token[0])
            && Enum.TryParse<Key>(token, ignoreCase: true, out var parsed)
            && Enum.IsDefined(typeof(Key), parsed)
            && !IsModifierKey(parsed))
        {
            key = parsed;
            return true;
        }

        return false;
    }

    public static bool TryParseHotkey(string? chord, out uint modifiers, out uint vk)
    {
        modifiers = 0;
        vk = 0;
        if (string.IsNullOrWhiteSpace(chord))
            return false;

        string s = chord.Trim();
        if (s.Equals("None", StringComparison.OrdinalIgnoreCase))
            return false;

        // Parse from the right so chords ending in "+" (e.g. "Ctrl++", "Ctrl+Shift++") work cleanly.
        string modPrefix;
        string keyToken;
        if (s.EndsWith("+", StringComparison.Ordinal))
        {
            string beforeTrailingPlus = s[..^1].TrimEnd();
            if (beforeTrailingPlus.Length == 0)
            {
                modPrefix = string.Empty;
                keyToken = "+";
            }
            else if (beforeTrailingPlus.EndsWith("+", StringComparison.Ordinal))
            {
                modPrefix = beforeTrailingPlus[..^1];
                keyToken = "+";
            }
            else
            {
                // Dangling trailing '+' with no key (e.g. "Ctrl+")
                return false;
            }
        }
        else
        {
            int lastPlus = s.LastIndexOf('+');
            if (lastPlus < 0)
            {
                modPrefix = string.Empty;
                keyToken = s;
            }
            else
            {
                modPrefix = s[..lastPlus];
                keyToken = s[(lastPlus + 1)..].Trim();
            }
        }

        if (string.IsNullOrWhiteSpace(keyToken))
            return false;

        uint parsedMods = NativeMethods.MOD_NOREPEAT;
        if (modPrefix.Length > 0)
        {
            string[] modParts = modPrefix.Split('+');
            foreach (string rawPart in modParts)
            {
                string p = rawPart.Trim();
                if (p.Length == 0) return false;
                if (p.Equals("Ctrl", StringComparison.OrdinalIgnoreCase) || p.Equals("Control", StringComparison.OrdinalIgnoreCase))
                    parsedMods |= NativeMethods.MOD_CONTROL;
                else if (p.Equals("Alt", StringComparison.OrdinalIgnoreCase))
                    parsedMods |= NativeMethods.MOD_ALT;
                else if (p.Equals("Shift", StringComparison.OrdinalIgnoreCase))
                    parsedMods |= NativeMethods.MOD_SHIFT;
                else if (p.Equals("Win", StringComparison.OrdinalIgnoreCase) || p.Equals("Windows", StringComparison.OrdinalIgnoreCase))
                    parsedMods |= NativeMethods.MOD_WIN;
                else
                    // Duplicate non-modifier key (e.g. "Ctrl+A+B") or unrecognized modifier token
                    return false;
            }
        }

        if (!TryParseKeyToken(keyToken, out Key key))
            return false;

        uint parsedVk = (uint)KeyInterop.VirtualKeyFromKey(key);
        if (parsedVk == 0 || key == Key.F12 || parsedVk == NativeMethods.VK_F12)
            return false;

        bool hasPrimaryMod = (parsedMods & (NativeMethods.MOD_CONTROL | NativeMethods.MOD_ALT | NativeMethods.MOD_WIN)) != 0;
        if (!hasPrimaryMod && !IsStandaloneHotkeyKey(key))
            return false;

        modifiers = parsedMods;
        vk = parsedVk;
        return true;
    }

    public static string FormatKeyChord(ModifierKeys mods, Key key)
    {
        if (IsModifierKey(key) || key == Key.F12)
            return string.Empty;

        bool hasPrimaryMod = (mods & (ModifierKeys.Control | ModifierKeys.Alt | ModifierKeys.Windows)) != 0;
        if (!hasPrimaryMod && !IsStandaloneHotkeyKey(key))
            return string.Empty;

        var parts = new List<string>(5);
        if (mods.HasFlag(ModifierKeys.Control)) parts.Add("Ctrl");
        if (mods.HasFlag(ModifierKeys.Alt)) parts.Add("Alt");
        if (mods.HasFlag(ModifierKeys.Shift)) parts.Add("Shift");
        if (mods.HasFlag(ModifierKeys.Windows)) parts.Add("Win");
        parts.Add(FormatKeyToken(key));
        return string.Join("+", parts);
    }

    private static string FormatKeyToken(Key key) => key switch
    {
        >= Key.D0 and <= Key.D9 => ((char)('0' + (key - Key.D0))).ToString(),
        Key.OemMinus => "-",
        Key.OemPlus => "+",
        Key.OemComma => ",",
        Key.OemPeriod => ".",
        Key.OemQuestion => "/",
        Key.OemSemicolon => ";",
        Key.OemOpenBrackets => "[",
        Key.OemCloseBrackets => "]",
        Key.Oem3 => "`",
        Key.OemPipe => "\\",
        Key.OemQuotes => "'",
        Key.Return => "Enter",
        Key.Back => "Backspace",
        _ => key.ToString()
    };
}
