using System.IO;
using System.Windows.Input;
using Opal.Services;
using Xunit;

namespace Opal.Tests;

public sealed class OpalInputBindingsTests
{
    private const uint MOD_ALT = 0x0001;
    private const uint MOD_CONTROL = 0x0002;
    private const uint MOD_SHIFT = 0x0004;
    private const uint MOD_WIN = 0x0008;
    private const uint MOD_NOREPEAT = 0x4000;

    private const uint VK_CANCEL = 0x03;
    private const uint VK_SPACE = 0x20;
    private const uint VK_C = 0x43;
    private const uint VK_D = 0x44;
    private const uint VK_M = 0x4D;
    private const uint VK_V = 0x56;
    private const uint VK_OEM_PLUS = 0xBB;

    [Fact]
    public void DefaultHotkeys_AllSixParseWithNoRepeatAndExactModifiersAndVk()
    {
        var defaults = new OpalInputBindings();

        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleIslandHotkey, out uint m1, out uint vk1));
        Assert.Equal(MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, m1);
        Assert.Equal(VK_SPACE, vk1);

        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleVoiceHotkey, out uint m2, out uint vk2));
        Assert.Equal(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, m2);
        Assert.Equal(VK_SPACE, vk2);

        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleFlowHotkey, out uint m3, out uint vk3));
        Assert.Equal(MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, m3);
        Assert.Equal(VK_D, vk3);

        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleCursorHotkey, out uint m4, out uint vk4));
        Assert.Equal(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, m4);
        Assert.Equal(VK_C, vk4);

        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleVirtualScreenHotkey, out uint m5, out uint vk5));
        Assert.Equal(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, m5);
        Assert.Equal(VK_V, vk5);

        Assert.Equal("Ctrl+Alt+M", defaults.ToggleMuteHotkey);
        Assert.True(OpalInputBindings.TryParseHotkey(defaults.ToggleMuteHotkey, out uint m6, out uint vk6));
        Assert.Equal(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, m6);
        Assert.Equal(VK_M, vk6);
    }

    [Theory]
    [InlineData(ModifierKeys.Control, Key.D1, "Ctrl+1")]
    [InlineData(ModifierKeys.Control, Key.OemMinus, "Ctrl+-")]
    [InlineData(ModifierKeys.Control | ModifierKeys.Shift, Key.Return, "Ctrl+Shift+Enter")]
    [InlineData(ModifierKeys.Alt, Key.OemComma, "Alt+,")]
    [InlineData(ModifierKeys.Control, Key.OemPeriod, "Ctrl+.")]
    [InlineData(ModifierKeys.Control, Key.Back, "Ctrl+Backspace")]
    public void FormatKeyChord_UsesHumanReadableTokens(ModifierKeys mods, Key key, string expected)
    {
        string formatted = OpalInputBindings.FormatKeyChord(mods, key);
        Assert.Equal(expected, formatted);
        Assert.True(OpalInputBindings.TryParseHotkey(formatted, out _, out _));
    }

    [Fact]
    public void SaveAndLoad_RoundTripsToggleMuteHotkeyAtomically()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"opal_bindings_test_{Guid.NewGuid():N}");
        string filePath = Path.Combine(tempDir, "input_bindings.json");
        try
        {
            var bindings = new OpalInputBindings { ToggleMuteHotkey = "Ctrl+Shift+M" };
            bindings.Save(filePath);
            var loaded = OpalInputBindings.Load(filePath);
            Assert.Equal("Ctrl+Shift+M", loaded.ToggleMuteHotkey);

            // Missing ToggleMuteHotkey falls back to Ctrl+Alt+M
            File.WriteAllText(filePath, "{\"hotkey_toggle_voice\":\"Ctrl+Alt+Space\"}");
            var legacy = OpalInputBindings.Load(filePath);
            Assert.Equal("Ctrl+Alt+M", legacy.ToggleMuteHotkey);
        }
        finally
        {
            try { if (Directory.Exists(tempDir)) Directory.Delete(tempDir, recursive: true); } catch { }
        }
    }

    [Theory]
    [InlineData("0", 0x30u)]
    [InlineData("1", 0x31u)]
    [InlineData("2", 0x32u)]
    [InlineData("3", 0x33u)]
    [InlineData("4", 0x34u)]
    [InlineData("5", 0x35u)]
    [InlineData("6", 0x36u)]
    [InlineData("7", 0x37u)]
    [InlineData("8", 0x38u)]
    [InlineData("9", 0x39u)]
    public void TryParseHotkey_DigitsMapToAsciiDigitVksNotKeyCancel(string digit, uint expectedVk)
    {
        bool ok = OpalInputBindings.TryParseHotkey($"Ctrl+{digit}", out uint mods, out uint vk);

        Assert.True(ok);
        Assert.Equal(MOD_CONTROL | MOD_NOREPEAT, mods);
        Assert.Equal(expectedVk, vk);
        Assert.NotEqual(VK_CANCEL, vk);
    }

    [Fact]
    public void TryParseHotkey_SupportsCtrlPlusPlus()
    {
        Assert.True(OpalInputBindings.TryParseHotkey("Ctrl++", out uint mods, out uint vk));
        Assert.Equal(MOD_CONTROL | MOD_NOREPEAT, mods);
        Assert.Equal(VK_OEM_PLUS, vk);

        Assert.True(OpalInputBindings.TryParseHotkey("Ctrl+Shift++", out uint mods2, out uint vk2));
        Assert.Equal(MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, mods2);
        Assert.Equal(VK_OEM_PLUS, vk2);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("None")]
    [InlineData("Ctrl+NotARealKey")]
    [InlineData("SuperDuper+A")]
    [InlineData("A")]
    [InlineData("Space")]
    [InlineData("D")]
    [InlineData("0")]
    [InlineData("Shift+A")]
    [InlineData("Shift+Space")]
    [InlineData("F12")]
    [InlineData("Ctrl+F12")]
    [InlineData("Ctrl+Shift+F12")]
    [InlineData("Ctrl+A+B")]
    [InlineData("Ctrl+")]
    [InlineData("Ctrl+Alt")]
    public void TryParseHotkey_RejectsUnknownBareShiftOnlyF12AndDuplicateKeys(string? invalidChord)
    {
        bool ok = OpalInputBindings.TryParseHotkey(invalidChord, out uint mods, out uint vk);

        Assert.False(ok);
        Assert.Equal(0u, mods);
        Assert.Equal(0u, vk);
    }

    [Theory]
    [InlineData(ModifierKeys.Control | ModifierKeys.Shift, Key.D, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x44u)]
    [InlineData(ModifierKeys.Control | ModifierKeys.Alt, Key.Space, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x20u)]
    [InlineData(ModifierKeys.Control, Key.D5, MOD_CONTROL | MOD_NOREPEAT, 0x35u)]
    [InlineData(ModifierKeys.Control, Key.OemPlus, MOD_CONTROL | MOD_NOREPEAT, 0xBBu)]
    [InlineData(ModifierKeys.Windows | ModifierKeys.Alt, Key.V, MOD_WIN | MOD_ALT | MOD_NOREPEAT, 0x56u)]
    [InlineData(ModifierKeys.None, Key.F8, MOD_NOREPEAT, 0x77u)]
    public void FormatKeyChord_RoundTripsThroughTryParseHotkey(
        ModifierKeys inputMods, Key inputKey, uint expectedMods, uint expectedVk)
    {
        string chord = OpalInputBindings.FormatKeyChord(inputMods, inputKey);
        Assert.False(string.IsNullOrEmpty(chord));

        Assert.True(OpalInputBindings.TryParseHotkey(chord, out uint parsedMods, out uint parsedVk));
        Assert.Equal(expectedMods, parsedMods);
        Assert.Equal(expectedVk, parsedVk);
    }

    [Theory]
    [InlineData(ModifierKeys.Control, Key.LeftCtrl)]
    [InlineData(ModifierKeys.None, Key.A)]
    [InlineData(ModifierKeys.Shift, Key.A)]
    [InlineData(ModifierKeys.Control, Key.F12)]
    [InlineData(ModifierKeys.None, Key.F12)]
    public void FormatKeyChord_ReturnsEmptyForDisallowedOrModifierOnlyKeys(ModifierKeys mods, Key key)
    {
        Assert.Equal(string.Empty, OpalInputBindings.FormatKeyChord(mods, key));
    }

    [Theory]
    [InlineData(null, "Disabled")]
    [InlineData("", "Disabled")]
    [InlineData("None", "Disabled")]
    [InlineData("XButton1", "Rear Side Button (Mouse 4)")]
    [InlineData("XButton2", "Forward Side Button (Mouse 5)")]
    [InlineData("Middle", "Middle Mouse Button")]
    [InlineData("Key:112", "Mouse / Key (F1)")]
    [InlineData("CustomTrigger", "CustomTrigger")]
    public void FormatTriggerLabel_FormatsKnownAndCustomTriggers(string? raw, string expected)
    {
        Assert.Equal(expected, OpalInputBindings.FormatTriggerLabel(raw));
    }
}
