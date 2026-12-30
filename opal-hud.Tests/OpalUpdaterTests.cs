using System.Runtime.InteropServices;
using System.Text.Json;
using Opal.Services;
using Xunit;

namespace Opal.Tests;

public sealed class OpalUpdaterTests
{
    [Theory]
    [InlineData("2.0.1", "2.0.0", 1)]
    [InlineData("v2.1.0", "2.0.9", 1)]
    [InlineData("3.0.0", "2.9.9", 1)]
    [InlineData("2.0.0", "2.0.0", 0)]
    [InlineData("v2.0.0", "2.0.0", 0)]
    [InlineData("1.9.9", "2.0.0", -1)]
    [InlineData("2.1.0", "2.1.0-beta.1", 1)]
    [InlineData("2.1.0-beta.1", "2.1.0", -1)]
    [InlineData("2.1.0-beta.2", "2.1.0-beta.1", 1)]
    public void CompareSemVer_OrdersReleasesCorrectly(string a, string b, int expectedSign)
    {
        int cmp = OpalUpdaterService.CompareSemVer(a, b);
        Assert.Equal(expectedSign, Math.Sign(cmp));
    }

    [Theory]
    [InlineData("https://github.com/simoneggert16-png/opal/releases/download/v2.0.1/Opal-Setup-x64.exe", true)]
    [InlineData("https://github.com/simoneggert16-png/opal/releases/download/v2.0.1/SHA256SUMS.txt", true)]
    [InlineData("http://github.com/simoneggert16-png/opal/releases/download/v2.0.1/Opal-Setup-x64.exe", false)]
    [InlineData("https://evil.example/simoneggert16-png/opal/releases/download/v2.0.1/Opal-Setup-x64.exe", false)]
    [InlineData("https://github.com/other-user/opal/releases/download/v2.0.1/Opal-Setup-x64.exe", false)]
    [InlineData("https://user:pass@github.com/simoneggert16-png/opal/releases/download/v2.0.1/Opal-Setup-x64.exe", false)]
    [InlineData("", false)]
    public void IsTrustedReleaseDownloadUrl_StrictlyEnforcesOrigin(string url, bool expected)
    {
        Assert.Equal(expected, OpalUpdaterService.IsTrustedReleaseDownloadUrl(url));
    }

    [Fact]
    public void ExtractExpectedSha256_ParsesSingleFileAndMultiLineSums()
    {
        const string h1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        const string h2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        Assert.Equal(h1, OpalUpdaterService.ExtractExpectedSha256(h1, "Opal-Setup-x64.exe"));
        Assert.Equal(h1, OpalUpdaterService.ExtractExpectedSha256($"{h1}  Opal-Setup-x64.exe", "Opal-Setup-x64.exe"));
        Assert.Null(OpalUpdaterService.ExtractExpectedSha256($"{h1}  Opal-Setup-arm64.exe", "Opal-Setup-x64.exe"));

        string sums = $"{h1}  Opal-Setup-x64.exe\n{h2} *Opal-Setup-arm64.exe\n";
        Assert.Equal(h1, OpalUpdaterService.ExtractExpectedSha256(sums, "Opal-Setup-x64.exe"));
        Assert.Equal(h2, OpalUpdaterService.ExtractExpectedSha256(sums, "Opal-Setup-arm64.exe"));
        Assert.Null(OpalUpdaterService.ExtractExpectedSha256(sums, "Opal-Setup-x86.exe"));
        Assert.Null(OpalUpdaterService.ExtractExpectedSha256("not-a-hash  Opal-Setup-x64.exe", "Opal-Setup-x64.exe"));
    }

    [Fact]
    public void ParseReleaseJson_SelectsMatchingArchitectureAndRequiresChecksum()
    {
        string json = """
        {
          "tag_name": "v2.1.0",
          "name": "Opal v2.1.0",
          "body": "- Faster spotlight\n- New updater",
          "html_url": "https://github.com/simoneggert16-png/opal/releases/tag/v2.1.0",
          "prerelease": false,
          "published_at": "2026-12-30T01:00:00Z",
          "assets": [
            {
              "name": "Opal-Setup-x64.exe",
              "size": 12345678,
              "browser_download_url": "https://github.com/simoneggert16-png/opal/releases/download/v2.1.0/Opal-Setup-x64.exe"
            },
            {
              "name": "Opal-Setup-arm64.exe",
              "size": 12000000,
              "browser_download_url": "https://github.com/simoneggert16-png/opal/releases/download/v2.1.0/Opal-Setup-arm64.exe"
            },
            {
              "name": "SHA256SUMS.txt",
              "size": 256,
              "browser_download_url": "https://github.com/simoneggert16-png/opal/releases/download/v2.1.0/SHA256SUMS.txt"
            }
          ]
        }
        """;

        using var doc = JsonDocument.Parse(json);
        var x64 = OpalUpdaterService.ParseReleaseJson(doc.RootElement, Architecture.X64);
        Assert.NotNull(x64);
        Assert.Equal("2.1.0", x64!.Version);
        Assert.Equal("Opal-Setup-x64.exe", x64.AssetName);
        Assert.Equal("SHA256SUMS.txt", x64.ChecksumAssetName);

        var arm = OpalUpdaterService.ParseReleaseJson(doc.RootElement, Architecture.Arm64);
        Assert.NotNull(arm);
        Assert.Equal("Opal-Setup-arm64.exe", arm!.AssetName);

        var x86 = OpalUpdaterService.ParseReleaseJson(doc.RootElement, Architecture.X86);
        Assert.Null(x86); // No x86 asset in JSON -> fail closed
    }

    [Fact]
    public void ParseReleaseJson_FailsClosedWhenChecksumMissing()
    {
        string json = """
        {
          "tag_name": "v2.1.0",
          "assets": [
            {
              "name": "Opal-Setup-x64.exe",
              "size": 12345678,
              "browser_download_url": "https://github.com/simoneggert16-png/opal/releases/download/v2.1.0/Opal-Setup-x64.exe"
            }
          ]
        }
        """;
        using var doc = JsonDocument.Parse(json);
        Assert.Null(OpalUpdaterService.ParseReleaseJson(doc.RootElement, Architecture.X64));
    }
}
