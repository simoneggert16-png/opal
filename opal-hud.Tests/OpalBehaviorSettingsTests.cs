using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using Opal.Services;
using Xunit;

namespace Opal.Tests;

public sealed class OpalBehaviorSettingsTests
{
    [Fact]
    public void Defaults_MatchSpecification()
    {
        var defaults = new OpalBehaviorSettings();
        Assert.False(defaults.KeepMouseFree);
        Assert.False(defaults.SilentReplies);
        Assert.True(defaults.AutoEscalateHardTasks);
        Assert.True(defaults.ShowLatencyChip);
    }

    [Fact]
    public void SaveAndLoad_RoundTripsAtomicallyWithHardenedAcl()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"opal_beh_test_{Guid.NewGuid():N}");
        string filePath = Path.Combine(tempDir, "behavior_prefs.json");
        try
        {
            var prefs = new OpalBehaviorSettings
            {
                KeepMouseFree = true,
                SilentReplies = true,
                AutoEscalateHardTasks = false,
                ShowLatencyChip = false
            };

            prefs.Save(filePath);
            Assert.True(File.Exists(filePath));

            var loaded = OpalBehaviorSettings.Load(filePath);
            Assert.True(loaded.KeepMouseFree);
            Assert.True(loaded.SilentReplies);
            Assert.False(loaded.AutoEscalateHardTasks);
            Assert.False(loaded.ShowLatencyChip);

            // Verify strict protected NTFS ACL on saved file
            FileSecurity sec = new FileInfo(filePath).GetAccessControl();
            Assert.True(sec.AreAccessRulesProtected);
            using var id = WindowsIdentity.GetCurrent();
            var rules = sec.GetAccessRules(true, true, typeof(SecurityIdentifier))
                .OfType<FileSystemAccessRule>()
                .ToList();
            Assert.Contains(rules, r => r.IdentityReference.Equals(id.User) && r.FileSystemRights.HasFlag(FileSystemRights.FullControl));

            // Corrupt JSON falls back cleanly to defaults
            File.WriteAllText(filePath, "{broken-json");
            var fallback = OpalBehaviorSettings.Load(filePath);
            Assert.False(fallback.KeepMouseFree);
            Assert.False(fallback.SilentReplies);
            Assert.True(fallback.AutoEscalateHardTasks);
            Assert.True(fallback.ShowLatencyChip);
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
