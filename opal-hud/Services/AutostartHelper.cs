using System.Diagnostics;
using System.IO;
using Microsoft.Win32;

namespace Opal.Services;

/// <summary>
/// Manages permanent Windows login autostart via HKCU\...\Run and cleans up legacy SkyIsland entries.
/// Verifies target executable existence and Windows Task Manager StartupApproved\Run status.
/// </summary>
public static class AutostartHelper
{
    private const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string StartupApprovedRunPath = @"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    private const string ValueName = "Opal";
    private const string LegacyValueName = "SkyIsland";

    public static bool IsEnabled()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: false);
            var rawVal = key?.GetValue(ValueName) as string;
            if (string.IsNullOrWhiteSpace(rawVal)) return false;

            string exePath = ExtractExecutablePath(rawVal);
            if (string.IsNullOrWhiteSpace(exePath) || !File.Exists(exePath))
                return false;

            // Respect Windows Task Manager / Settings Startup Apps disable state
            using var approvedKey = Registry.CurrentUser.OpenSubKey(StartupApprovedRunPath, writable: false);
            if (approvedKey?.GetValue(ValueName) is byte[] state && state.Length >= 1)
            {
                // In StartupApproved\Run: 0x02/0x06/0x00 = enabled (even); 0x03/0x07/odd = disabled
                if ((state[0] & 0x01) != 0)
                    return false;
            }

            return true;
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
            using var key = Registry.CurrentUser.CreateSubKey(RunKeyPath, writable: true);
            if (key is null) return;

            // Remove legacy SkyIsland autostart if present
            key.DeleteValue(LegacyValueName, throwOnMissingValue: false);

            if (enabled)
            {
                string exe = ResolveExecutablePath(explicitExePath);
                if (!string.IsNullOrWhiteSpace(exe) && File.Exists(exe))
                {
                    string normalized = Path.GetFullPath(exe);
                    key.SetValue(ValueName, $"\"{normalized}\"", RegistryValueKind.String);

                    // Clear any previous Task Manager disabled state when user explicitly enables autostart
                    try
                    {
                        using var approvedKey = Registry.CurrentUser.OpenSubKey(StartupApprovedRunPath, writable: true);
                        if (approvedKey?.GetValue(ValueName) is byte[] state && state.Length >= 1 && (state[0] & 0x01) != 0)
                        {
                            approvedKey.DeleteValue(ValueName, throwOnMissingValue: false);
                        }
                    }
                    catch { }
                }
            }
            else
            {
                key.DeleteValue(ValueName, throwOnMissingValue: false);
            }
        }
        catch { }
    }

    private static string ResolveExecutablePath(string? explicitExePath)
    {
        if (!string.IsNullOrWhiteSpace(explicitExePath))
            return explicitExePath.Trim().Trim('"');

        if (!string.IsNullOrWhiteSpace(Environment.ProcessPath))
            return Environment.ProcessPath;

        using var proc = Process.GetCurrentProcess();
        return proc.MainModule?.FileName ?? string.Empty;
    }

    private static string ExtractExecutablePath(string commandLine)
    {
        string trimmed = commandLine.Trim();
        if (trimmed.Length == 0) return string.Empty;
        if (trimmed[0] == '"')
        {
            int endQuote = trimmed.IndexOf('"', 1);
            return endQuote > 1 ? trimmed[1..endQuote] : trimmed.Trim('"');
        }
        int space = trimmed.IndexOf(' ');
        return space > 0 ? trimmed[..space] : trimmed;
    }
}
