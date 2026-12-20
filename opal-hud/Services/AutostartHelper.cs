using System.Diagnostics;
using System.IO;
using Microsoft.Win32;

namespace Opal.Services;

/// <summary>
/// Manages permanent Windows login autostart via HKCU\...\Run and cleans up legacy SkyIsland entries.
/// </summary>
public static class AutostartHelper
{
    private const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string ValueName = "Opal";
    private const string LegacyValueName = "SkyIsland";

    public static bool IsEnabled()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: false);
            var val = key?.GetValue(ValueName) as string;
            return !string.IsNullOrWhiteSpace(val);
        }
        catch
        {
            return false;
        }
    }

    public static void SetEnabled(bool enabled, string? explicitExePath = null)
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: true);
            if (key is null) return;

            // Remove legacy SkyIsland autostart if present
            key.DeleteValue(LegacyValueName, throwOnMissingValue: false);

            if (enabled)
            {
                string exe = explicitExePath ?? Environment.ProcessPath ?? Process.GetCurrentProcess().MainModule?.FileName ?? string.Empty;
                if (!string.IsNullOrWhiteSpace(exe) && File.Exists(exe))
                {
                    key.SetValue(ValueName, $"\"{exe}\"");
                }
            }
            else
            {
                key.DeleteValue(ValueName, throwOnMissingValue: false);
            }
        }
        catch { }
    }
}
