using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using Opal.Services;
using Xunit;

namespace Opal.Tests;

public sealed class OpalSecurityTests
{
    [Fact]
    public void ProtectAndUnprotect_RoundTripsSecretWithDpapiPrefix()
    {
        const string secret = "gsk_test_secret_987654321_XYZ";

        string encrypted = OpalSecurity.ProtectSecret(secret);

        Assert.NotEqual(secret, encrypted);
        Assert.True(OpalSecurity.IsProtectedFormat(encrypted));
        Assert.Equal(secret, OpalSecurity.UnprotectSecret(encrypted));
    }

    [Fact]
    public void TryProtectSecret_SucceedsForValidAndEmptyInputs()
    {
        Assert.True(OpalSecurity.TryProtectSecret("AIzaSy_Test_Key_1234", out string protectedVal));
        Assert.True(OpalSecurity.IsProtectedFormat(protectedVal));
        Assert.Equal("AIzaSy_Test_Key_1234", OpalSecurity.UnprotectSecret(protectedVal));

        Assert.True(OpalSecurity.TryProtectSecret("   ", out string emptyProtected));
        Assert.Equal(string.Empty, emptyProtected);
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData("", false)]
    [InlineData("   ", false)]
    [InlineData("gsk_plaintext_key", false)]
    [InlineData("DPAPI:uppercase_prefix", false)]
    [InlineData("dpapi:AAAA", true)]
    [InlineData("  dpapi:AAAA  ", true)]
    public void IsProtectedFormat_MatchesExactPrefix(string? input, bool expected)
    {
        Assert.Equal(expected, OpalSecurity.IsProtectedFormat(input));
    }

    [Fact]
    public void ProtectSecret_IsIdempotentOnAlreadyProtectedValues()
    {
        string once = OpalSecurity.ProtectSecret("my-super-secret-token");
        string twice = OpalSecurity.ProtectSecret(once);

        Assert.Equal(once, twice);
        Assert.Equal("my-super-secret-token", OpalSecurity.UnprotectSecret(twice));
    }

    [Fact]
    public void UnprotectSecret_ReturnsEmptyOnCorruptBase64OrTamperedCiphertext()
    {
        Assert.Equal(string.Empty, OpalSecurity.UnprotectSecret("dpapi:!!!not-valid-base64!!!"));

        string valid = OpalSecurity.ProtectSecret("tamper-target-secret");
        byte[] cipherBytes = Convert.FromBase64String(valid["dpapi:".Length..]);
        cipherBytes[^1] ^= 0xFF;
        string tampered = "dpapi:" + Convert.ToBase64String(cipherBytes);

        Assert.Equal(string.Empty, OpalSecurity.UnprotectSecret(tampered));
    }

    [Fact]
    public void UnprotectSecret_ReadsLegacyPlaintextValue()
    {
        const string legacy = "  gsk_legacy_plaintext_key  ";
        Assert.Equal("gsk_legacy_plaintext_key", OpalSecurity.UnprotectSecret(legacy));
    }

    [Fact]
    public void SanitizeInboxLine_FiltersControlsAndBidiFormatCharsButPreservesTab()
    {
        string raw = "  Hello\0\r\n\x1B\tWorld\u202E\u2066\u2069\u200F!  ";
        string clean = OpalSecurity.SanitizeInboxLine(raw);

        Assert.Equal("Hello\tWorld!", clean);
    }

    [Fact]
    public void SanitizeInboxLine_CapsAt400CharsWithoutSplittingSurrogatePairs()
    {
        string prefix399 = new string('a', 399);
        string withBoundaryEmoji = prefix399 + "\U0001F600" + "tail"; // 😀 = 2 UTF-16 code units at [399..400]

        string sanitized = OpalSecurity.SanitizeInboxLine(withBoundaryEmoji);

        Assert.Equal(399, sanitized.Length);
        Assert.False(char.IsHighSurrogate(sanitized[^1]));
        Assert.False(char.IsLowSurrogate(sanitized[^1]));

        string prefix398 = new string('b', 398);
        string exactFitEmoji = prefix398 + "\U0001F600" + "tail";

        string exactSanitized = OpalSecurity.SanitizeInboxLine(exactFitEmoji);

        Assert.Equal(400, exactSanitized.Length);
        Assert.EndsWith("\U0001F600", exactSanitized, StringComparison.Ordinal);
    }

    [Fact]
    public void HardenUserDirectoryAndFile_AppliesProtectedUserAndSystemOnlyAcls()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"opal_sec_test_{Guid.NewGuid():N}");
        string tempFile = Path.Combine(tempDir, "secret.json");

        try
        {
            Assert.True(OpalSecurity.HardenUserDirectory(tempDir));
            Assert.True(Directory.Exists(tempDir));

            using var identity = WindowsIdentity.GetCurrent();
            var userSid = identity.User;
            Assert.NotNull(userSid);
            var systemSid = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
            var everyoneSid = new SecurityIdentifier(WellKnownSidType.WorldSid, null);
            var usersSid = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);

            DirectorySecurity dirSec = new DirectoryInfo(tempDir).GetAccessControl();
            Assert.True(dirSec.AreAccessRulesProtected);

            var dirRules = dirSec.GetAccessRules(includeExplicit: true, includeInherited: true, typeof(SecurityIdentifier))
                .OfType<FileSystemAccessRule>()
                .ToList();

            Assert.Contains(dirRules, r => r.IdentityReference.Equals(userSid)
                && r.AccessControlType == AccessControlType.Allow
                && r.FileSystemRights.HasFlag(FileSystemRights.FullControl));
            Assert.Contains(dirRules, r => r.IdentityReference.Equals(systemSid)
                && r.AccessControlType == AccessControlType.Allow
                && r.FileSystemRights.HasFlag(FileSystemRights.FullControl));
            Assert.DoesNotContain(dirRules, r => r.IdentityReference.Equals(everyoneSid) || r.IdentityReference.Equals(usersSid));

            File.WriteAllText(tempFile, "{\"test\":true}");
            Assert.True(OpalSecurity.HardenUserFile(tempFile));

            FileSecurity fileSec = new FileInfo(tempFile).GetAccessControl();
            Assert.True(fileSec.AreAccessRulesProtected);

            var fileRules = fileSec.GetAccessRules(includeExplicit: true, includeInherited: true, typeof(SecurityIdentifier))
                .OfType<FileSystemAccessRule>()
                .ToList();

            Assert.Contains(fileRules, r => r.IdentityReference.Equals(userSid)
                && r.AccessControlType == AccessControlType.Allow
                && r.FileSystemRights.HasFlag(FileSystemRights.FullControl));
            Assert.Contains(fileRules, r => r.IdentityReference.Equals(systemSid)
                && r.AccessControlType == AccessControlType.Allow
                && r.FileSystemRights.HasFlag(FileSystemRights.FullControl));
            Assert.DoesNotContain(fileRules, r => r.IdentityReference.Equals(everyoneSid) || r.IdentityReference.Equals(usersSid));
        }
        finally
        {
            try
            {
                if (Directory.Exists(tempDir))
                    Directory.Delete(tempDir, recursive: true);
            }
            catch { }
        }
    }
}
