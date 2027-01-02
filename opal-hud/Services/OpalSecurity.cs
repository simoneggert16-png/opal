using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;

namespace Opal.Services;

/// <summary>
/// Hardened local-only security layer for Opal:
/// - Fail-closed Windows DPAPI (CurrentUser scope) encryption at rest for API keys (zero plaintext secrets on disk)
/// - Strict per-user NTFS ACLs on %LOCALAPPDATA%\Opal, %LOCALAPPDATA%\DeskDive, and ~/.config/deskdive
/// - Reparse-point rejection and zeroed secret buffers
/// - Zero open TCP/UDP ports (pure local pipes + sanitized inbox)
/// - Multi-architecture detection (Windows x64, ARM64, x86)
/// </summary>
public static class OpalSecurity
{
    private const string DpapiPrefix = "dpapi:";
    public const uint WDA_EXCLUDEFROMCAPTURE = NativeMethods.WDA_EXCLUDEFROMCAPTURE;
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("Opal.LiquidGlass.Win11.DPAPI.v1");

    /// <summary>
    /// Marks a window so Windows desktop capture (and Opal's own screen capture) excludes it from screenshots.
    /// </summary>
    public static bool ExcludeWindowFromCapture(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return false;
        try
        {
            return NativeMethods.SetWindowDisplayAffinity(hwnd, NativeMethods.WDA_EXCLUDEFROMCAPTURE);
        }
        catch
        {
            return false;
        }
    }

    /// <summary>
    /// Encrypts a secret with Windows DPAPI (CurrentUser scope). Fails CLOSED by throwing
    /// <see cref="CryptographicException"/> on DPAPI failure — never returns plaintext.
    /// </summary>
    public static string ProtectSecret(string? plainText)
    {
        if (string.IsNullOrWhiteSpace(plainText)) return string.Empty;
        string trimmed = plainText.Trim();
        if (trimmed.StartsWith(DpapiPrefix, StringComparison.Ordinal)) return trimmed;

        byte[] raw = Encoding.UTF8.GetBytes(trimmed);
        try
        {
            byte[] enc = ProtectedData.Protect(raw, Entropy, DataProtectionScope.CurrentUser);
            return DpapiPrefix + Convert.ToBase64String(enc);
        }
        catch (CryptographicException)
        {
            throw;
        }
        catch (Exception ex)
        {
            throw new CryptographicException("Failed to protect secret via Windows DPAPI.", ex);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(raw);
        }
    }

    /// <summary>
    /// Non-throwing wrapper around <see cref="ProtectSecret"/>. Returns false and empty output on DPAPI failure.
    /// </summary>
    public static bool TryProtectSecret(string? plainText, out string protectedValue)
    {
        try
        {
            protectedValue = ProtectSecret(plainText);
            return true;
        }
        catch
        {
            protectedValue = string.Empty;
            return false;
        }
    }

    public static string UnprotectSecret(string? stored)
    {
        if (string.IsNullOrWhiteSpace(stored)) return string.Empty;
        string trimmed = stored.Trim();
        if (!trimmed.StartsWith(DpapiPrefix, StringComparison.Ordinal)) return trimmed;

        byte[]? raw = null;
        try
        {
            byte[] enc = Convert.FromBase64String(trimmed[DpapiPrefix.Length..]);
            raw = ProtectedData.Unprotect(enc, Entropy, DataProtectionScope.CurrentUser);
            return Encoding.UTF8.GetString(raw);
        }
        catch
        {
            return string.Empty;
        }
        finally
        {
            if (raw is not null)
                CryptographicOperations.ZeroMemory(raw);
        }
    }

    public static bool IsProtectedFormat(string? stored) =>
        !string.IsNullOrWhiteSpace(stored) && stored.Trim().StartsWith(DpapiPrefix, StringComparison.Ordinal);

    private static bool IsReparsePoint(string path)
    {
        try
        {
            var attrs = File.GetAttributes(path);
            return (attrs & FileAttributes.ReparsePoint) != 0;
        }
        catch
        {
            return false;
        }
    }

    /// <summary>
    /// Restricts a local Opal config/log directory strictly to the current Windows user SID + SYSTEM.
    /// Rejects reparse points / symlinks and creates missing directories with the hardened ACL applied directly.
    /// </summary>
    public static bool HardenUserDirectory(string dirPath)
    {
        if (string.IsNullOrWhiteSpace(dirPath)) return false;
        try
        {
            string fullPath = Path.GetFullPath(dirPath);
            if (File.Exists(fullPath)) return false;

            using var identity = WindowsIdentity.GetCurrent();
            var currentSid = identity.User;
            if (currentSid is null) return false;

            var sec = new DirectorySecurity();
            sec.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);

            sec.AddAccessRule(new FileSystemAccessRule(
                currentSid,
                FileSystemRights.FullControl,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit,
                PropagationFlags.None,
                AccessControlType.Allow));

            var systemSid = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
            sec.AddAccessRule(new FileSystemAccessRule(
                systemSid,
                FileSystemRights.FullControl,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit,
                PropagationFlags.None,
                AccessControlType.Allow));

            if (Directory.Exists(fullPath))
            {
                if (IsReparsePoint(fullPath)) return false;
                var di = new DirectoryInfo(fullPath);
                di.SetAccessControl(sec);
            }
            else
            {
                // Verify existing ancestor is not a reparse point before creating
                string? parent = Path.GetDirectoryName(fullPath);
                if (!string.IsNullOrEmpty(parent) && Directory.Exists(parent) && IsReparsePoint(parent))
                    return false;

                var di = FileSystemAclExtensions.CreateDirectory(sec, fullPath);
                if ((di.Attributes & FileAttributes.ReparsePoint) != 0) return false;
            }

            return true;
        }
        catch
        {
            return false;
        }
    }

    /// <summary>
    /// Restricts an individual file strictly to the current Windows user SID + SYSTEM (protected ACL).
    /// Rejects reparse points / symlinks and aborts if the current user SID cannot be resolved.
    /// </summary>
    public static bool HardenUserFile(string filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath)) return false;
        try
        {
            string fullPath = Path.GetFullPath(filePath);
            if (!File.Exists(fullPath)) return false;
            if (IsReparsePoint(fullPath)) return false;

            string? parent = Path.GetDirectoryName(fullPath);
            if (!string.IsNullOrEmpty(parent) && Directory.Exists(parent) && IsReparsePoint(parent))
                return false;

            using var identity = WindowsIdentity.GetCurrent();
            var currentSid = identity.User;
            if (currentSid is null) return false;

            var sec = new FileSecurity();
            sec.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
            sec.AddAccessRule(new FileSystemAccessRule(
                currentSid,
                FileSystemRights.FullControl,
                AccessControlType.Allow));

            var systemSid = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
            sec.AddAccessRule(new FileSystemAccessRule(
                systemSid,
                FileSystemRights.FullControl,
                AccessControlType.Allow));

            var fi = new FileInfo(fullPath);
            fi.SetAccessControl(sec);
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static void HardenExistingFilesInDirectory(string dirPath)
    {
        try
        {
            if (!Directory.Exists(dirPath) || IsReparsePoint(dirPath)) return;
            foreach (string file in Directory.EnumerateFiles(dirPath))
            {
                HardenUserFile(file);
            }
        }
        catch { }
    }

    private static void HardenDirectoryAndSubdirs(string rootPath, params string[] subDirs)
    {
        if (!HardenUserDirectory(rootPath)) return;
        HardenExistingFilesInDirectory(rootPath);
        foreach (string sub in subDirs)
        {
            string subPath = Path.Combine(rootPath, sub);
            if (Directory.Exists(subPath) && HardenUserDirectory(subPath))
                HardenExistingFilesInDirectory(subPath);
        }
    }

    public static void HardenDefaultOpalDirectories()
    {
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string userProfile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

        string localOpal = Path.Combine(localAppData, "Opal");
        string localDeskDive = Path.Combine(localAppData, "DeskDive");
        string deskdiveCfg = Path.Combine(userProfile, ".config", "deskdive");

        HardenDirectoryAndSubdirs(localOpal, "logs", "tmp", "VirtualScreen");

        if (Directory.Exists(localDeskDive))
            HardenDirectoryAndSubdirs(localDeskDive, "logs", "tmp");

        if (Directory.Exists(deskdiveCfg))
            HardenDirectoryAndSubdirs(deskdiveCfg, "logs");
    }

    public static string SanitizeInboxLine(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return string.Empty;
        const int maxChars = 400;
        string trimmed = raw.Trim();
        var sb = new StringBuilder(Math.Min(trimmed.Length, maxChars));

        for (int i = 0; i < trimmed.Length; i++)
        {
            char ch = trimmed[i];
            if (char.IsHighSurrogate(ch))
            {
                if (i + 1 < trimmed.Length && char.IsLowSurrogate(trimmed[i + 1]))
                {
                    char low = trimmed[i + 1];
                    int cp = char.ConvertToUtf32(ch, low);
                    var cat = CharUnicodeInfo.GetUnicodeCategory(cp);
                    i++; // consume low surrogate either way
                    if (cat == UnicodeCategory.Control || cat == UnicodeCategory.Format)
                        continue;
                    if (sb.Length + 2 > maxChars)
                        break;
                    sb.Append(ch);
                    sb.Append(low);
                }
                // Drop lone high surrogates
                continue;
            }

            if (char.IsLowSurrogate(ch))
            {
                // Drop lone low surrogates
                continue;
            }

            if (char.IsControl(ch) && ch != '\t') continue;
            if (CharUnicodeInfo.GetUnicodeCategory(ch) == UnicodeCategory.Format) continue;
            if (sb.Length + 1 > maxChars) break;
            sb.Append(ch);
        }

        return sb.ToString().Trim();
    }

    public static string GetArchitectureLabel() => RuntimeInformation.ProcessArchitecture switch
    {
        Architecture.Arm64 => "Windows ARM64 (Native)",
        Architecture.X86 => "Windows x86 (32-bit Native)",
        _ => "Windows x64 (Native)"
    };
}
