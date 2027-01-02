using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace Opal.Services;

public sealed record OpalReleaseInfo(
    string TagName,
    string Version,
    string Title,
    string ReleaseNotes,
    string HtmlUrl,
    bool IsPreRelease,
    DateTimeOffset PublishedAt,
    string AssetName,
    string DownloadUrl,
    long AssetSizeBytes,
    string ChecksumAssetName,
    string ChecksumUrl,
    string ArchitectureLabel);

public sealed record UpdateCheckResult(
    bool Success,
    bool UpdateAvailable,
    string CurrentVersion,
    OpalReleaseInfo? Release,
    string Message);

/// <summary>
/// Security-hardened in-app updater for Opal.exe using GitHub Releases as a $0 CDN.
/// Enforces strict URL origin allowlisting, fail-closed SHA-256 verification before execution,
/// ACL-hardened private staging directory, and NTFS reparse-point rejection.
/// </summary>
public sealed class OpalUpdaterService : IDisposable
{
    public const string RepoOwner = "simoneggert16-png";
    public const string RepoName = "opal";
    public const long MaxInstallerBytes = 512L * 1024 * 1024;
    private const string LatestReleaseApi = $"https://api.github.com/repos/{RepoOwner}/{RepoName}/releases/latest";
    private const string AllReleasesApi = $"https://api.github.com/repos/{RepoOwner}/{RepoName}/releases?per_page=10";
    private const string TrustedDownloadPrefix = $"https://github.com/{RepoOwner}/{RepoName}/releases/download/";

    private static readonly Regex Sha256HexRegex = new("^[0-9a-f]{64}$", RegexOptions.Compiled | RegexOptions.IgnoreCase);
    private static readonly Regex SafeAssetNameRegex = new("^[A-Za-z0-9._-]+$", RegexOptions.Compiled);

    private readonly HttpClient _http;
    private readonly CancellationTokenSource _bgCts = new();
    private readonly object _stateGate = new();
    private string? _lastEtag;
    private bool? _lastIncludePreReleases;
    private OpalReleaseInfo? _latestAvailable;
    private bool _disposed;

    public event Action<OpalReleaseInfo>? UpdateAvailable;

    public OpalReleaseInfo? LatestAvailable
    {
        get { lock (_stateGate) return _latestAvailable; }
    }

    public static string ExtractInformationalVersion(string? infoVersion, Version? assemblyVersion)
    {
        if (!string.IsNullOrWhiteSpace(infoVersion))
        {
            string s = infoVersion.Trim().TrimStart('v', 'V');
            int plus = s.IndexOf('+');
            if (plus >= 0) s = s[..plus].Trim();
            if (!string.IsNullOrWhiteSpace(s)) return s;
        }
        return assemblyVersion is not null
            ? $"{assemblyVersion.Major}.{assemblyVersion.Minor}.{Math.Max(0, assemblyVersion.Build)}"
            : "2.0.0";
    }

    public static string CurrentVersion
    {
        get
        {
            var asm = Assembly.GetExecutingAssembly();
            string? info = asm.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion;
            return ExtractInformationalVersion(info, asm.GetName().Version);
        }
    }

    public static string CurrentArchToken => MapArchitectureToken(RuntimeInformation.OSArchitecture);

    public OpalUpdaterService()
        : this(new HttpClientHandler
        {
            AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate,
            AllowAutoRedirect = true,
            MaxAutomaticRedirections = 5
        }, cleanupStaleDirs: true)
    {
    }

    internal OpalUpdaterService(HttpMessageHandler handler, bool cleanupStaleDirs = false)
    {
        _http = new HttpClient(handler)
        {
            Timeout = TimeSpan.FromSeconds(25)
        };
        _http.DefaultRequestHeaders.UserAgent.ParseAdd($"Opal-Updater/{CurrentVersion}");
        _http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
        if (cleanupStaleDirs) CleanupStaleUpdateDirs();
    }

    public void StartBackgroundPolling(Func<bool>? includePreReleases = null)
    {
        _ = Task.Run(async () =>
        {
            CancellationToken ct = _bgCts.Token;
            try
            {
                await Task.Delay(TimeSpan.FromSeconds(18), ct).ConfigureAwait(false);
                while (!ct.IsCancellationRequested)
                {
                    bool pre = false;
                    try { pre = includePreReleases?.Invoke() ?? false; } catch { }
                    var res = await CheckForUpdateAsync(pre, ct).ConfigureAwait(false);
                    if (res.UpdateAvailable && res.Release is not null)
                    {
                        UpdateAvailable?.Invoke(res.Release);
                    }
                    await Task.Delay(TimeSpan.FromHours(6), ct).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException) { }
            catch { }
        });
    }

    public async Task<UpdateCheckResult> CheckForUpdateAsync(bool includePreReleases = false, CancellationToken ct = default)
    {
        string current = CurrentVersion;
        try
        {
            string? etagToSend = null;
            lock (_stateGate)
            {
                if (_lastIncludePreReleases != includePreReleases)
                {
                    _lastIncludePreReleases = includePreReleases;
                    _lastEtag = null;
                    _latestAvailable = null;
                }
                else if (!includePreReleases)
                {
                    etagToSend = _lastEtag;
                }
            }

            string url = includePreReleases ? AllReleasesApi : LatestReleaseApi;
            using var req = new HttpRequestMessage(HttpMethod.Get, url);
            if (!string.IsNullOrEmpty(etagToSend))
            {
                req.Headers.TryAddWithoutValidation("If-None-Match", etagToSend);
            }

            using var resp = await _http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct).ConfigureAwait(false);
            if (resp.StatusCode == HttpStatusCode.NotModified)
            {
                OpalReleaseInfo? cached;
                lock (_stateGate)
                {
                    cached = _lastIncludePreReleases == includePreReleases ? _latestAvailable : null;
                }
                if (cached is not null && CompareSemVer(cached.Version, current) > 0)
                {
                    return new UpdateCheckResult(true, true, current, cached, $"Opal v{cached.Version} is available.");
                }
                return new UpdateCheckResult(true, false, current, null, $"Opal v{current} is up to date.");
            }

            if (resp.StatusCode == HttpStatusCode.NotFound)
            {
                lock (_stateGate) { _latestAvailable = null; }
                return new UpdateCheckResult(true, false, current, null, $"Opal v{current} is up to date.");
            }

            if (!resp.IsSuccessStatusCode)
            {
                return new UpdateCheckResult(false, false, current, null, $"GitHub check failed (HTTP {(int)resp.StatusCode}).");
            }

            if (!includePreReleases && resp.Headers.ETag is not null)
            {
                lock (_stateGate) { _lastEtag = resp.Headers.ETag.Tag; }
            }

            string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            using var doc = JsonDocument.Parse(body);

            JsonElement releaseEl;
            if (doc.RootElement.ValueKind == JsonValueKind.Array)
            {
                JsonElement? picked = null;
                foreach (var item in doc.RootElement.EnumerateArray())
                {
                    bool draft = item.TryGetProperty("draft", out var d) && d.ValueKind == JsonValueKind.True;
                    if (draft) continue;
                    picked = item;
                    break;
                }
                if (picked is null)
                {
                    return new UpdateCheckResult(true, false, current, null, $"Opal v{current} is up to date.");
                }
                releaseEl = picked.Value;
            }
            else
            {
                releaseEl = doc.RootElement;
            }

            var parsed = ParseReleaseJson(releaseEl, RuntimeInformation.OSArchitecture);
            if (parsed is null)
            {
                return new UpdateCheckResult(true, false, current, null,
                    $"Latest release has no verified {CurrentArchToken} installer with SHA-256 checksums yet.");
            }

            bool newer = CompareSemVer(parsed.Version, current) > 0;
            lock (_stateGate)
            {
                _latestAvailable = newer ? parsed : null;
            }

            return newer
                ? new UpdateCheckResult(true, true, current, parsed, $"Opal v{parsed.Version} is ready to install.")
                : new UpdateCheckResult(true, false, current, parsed, $"You are running the latest version (v{current}).");
        }
        catch (OperationCanceledException)
        {
            return new UpdateCheckResult(false, false, current, null, "Update check cancelled.");
        }
        catch (Exception ex)
        {
            return new UpdateCheckResult(false, false, current, null, $"Could not reach GitHub: {ex.Message}");
        }
    }

    /// <summary>
    /// Downloads the release installer into a hardened private temp folder, verifies SHA-256 fail-closed,
    /// and returns the verified local installer path ready for silent relaunch.
    /// </summary>
    public async Task<string> DownloadAndVerifyUpdateAsync(
        OpalReleaseInfo release,
        IProgress<(double Progress, string Status)>? progress = null,
        CancellationToken ct = default)
    {
        if (!IsTrustedReleaseDownloadUrl(release.DownloadUrl))
        {
            throw new InvalidOperationException("Refused untrusted release installer URL.");
        }
        if (!IsTrustedReleaseDownloadUrl(release.ChecksumUrl))
        {
            throw new InvalidOperationException("Refused untrusted SHA-256 checksum URL.");
        }
        if (!SafeAssetNameRegex.IsMatch(release.AssetName) ||
            !release.AssetName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
        {
            throw new InvalidOperationException($"Refused invalid installer asset filename: {release.AssetName}");
        }

        progress?.Report((0.02, $"Fetching SHA-256 checksum ({release.ChecksumAssetName})…"));

        // 1. Fetch and validate expected 64-hex SHA-256 BEFORE downloading the binary
        string checksumContent = await _http.GetStringAsync(release.ChecksumUrl, ct).ConfigureAwait(false);
        string? expectedHash = ExtractExpectedSha256(checksumContent, release.AssetName, release.ChecksumAssetName);
        if (string.IsNullOrEmpty(expectedHash) || !Sha256HexRegex.IsMatch(expectedHash))
        {
            throw new InvalidOperationException(
                $"Fail-closed security block: no valid SHA-256 hash found for {release.AssetName} in {release.ChecksumAssetName}.");
        }

        // 2. Stage in ACL-hardened private directory (never shared %TEMP%)
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string opalRoot = Path.Combine(local, "Opal");
        string tmpRoot = Path.Combine(opalRoot, "tmp");
        OpalSecurity.HardenUserDirectory(opalRoot);
        OpalSecurity.HardenUserDirectory(tmpRoot);

        string stageDir = Path.Combine(tmpRoot, $"update_{Guid.NewGuid():N}");
        OpalSecurity.HardenUserDirectory(stageDir);

        string destExe = Path.Combine(stageDir, release.AssetName);
        try
        {
            progress?.Report((0.05, $"Downloading {release.AssetName}…"));

            using var req = new HttpRequestMessage(HttpMethod.Get, release.DownloadUrl);
            using var resp = await _http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct).ConfigureAwait(false);
            resp.EnsureSuccessStatusCode();

            long total = resp.Content.Headers.ContentLength ?? release.AssetSizeBytes;
            if (total > MaxInstallerBytes)
            {
                throw new InvalidOperationException($"Refused installer exceeding maximum allowed size ({MaxInstallerBytes / (1024 * 1024)} MB).");
            }
            using var src = await resp.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
            using (var fs = new FileStream(destExe, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, useAsync: true))
            {
                byte[] buffer = new byte[81920];
                long downloaded = 0;
                int read;
                while ((read = await src.ReadAsync(buffer, ct).ConfigureAwait(false)) > 0)
                {
                    if (downloaded + read > MaxInstallerBytes)
                    {
                        throw new InvalidOperationException($"Aborted download: installer exceeded maximum allowed size ({MaxInstallerBytes / (1024 * 1024)} MB).");
                    }
                    await fs.WriteAsync(buffer.AsMemory(0, read), ct).ConfigureAwait(false);
                    downloaded += read;
                    if (total > 0)
                    {
                        double pct = 0.05 + 0.85 * Math.Clamp((double)downloaded / total, 0.0, 1.0);
                        double dlMb = downloaded / (1024.0 * 1024.0);
                        double totMb = total / (1024.0 * 1024.0);
                        progress?.Report((pct, $"Downloading {release.AssetName} ({dlMb:0.1} / {totMb:0.1} MB)…"));
                    }
                }
                await fs.FlushAsync(ct).ConfigureAwait(false);
            }

            // 3. Cryptographic SHA-256 verification (fail-closed)
            progress?.Report((0.93, "Verifying SHA-256 cryptographic checksum…"));
            string actualHash;
            using (var fs = new FileStream(destExe, FileMode.Open, FileAccess.Read, FileShare.Read))
            using (var sha = SHA256.Create())
            {
                byte[] digest = await sha.ComputeHashAsync(fs, ct).ConfigureAwait(false);
                actualHash = Convert.ToHexString(digest).ToLowerInvariant();
            }

            if (!CryptographicOperations.FixedTimeEquals(
                    System.Text.Encoding.ASCII.GetBytes(actualHash),
                    System.Text.Encoding.ASCII.GetBytes(expectedHash.ToLowerInvariant())))
            {
                throw new CryptographicException(
                    $"SHA-256 mismatch for {release.AssetName}. Expected {expectedHash[..12]}…, got {actualHash[..12]}…");
            }

            progress?.Report((1.0, $"Verified SHA-256 ({actualHash[..12]}…) · Launching installer…"));
            return destExe;
        }
        catch
        {
            try
            {
                if (Directory.Exists(stageDir)) Directory.Delete(stageDir, recursive: true);
            }
            catch { }
            throw;
        }
    }

    public static void LaunchVerifiedInstallerAndExit(string verifiedInstallerPath, Action exitAppAction)
    {
        if (string.IsNullOrWhiteSpace(verifiedInstallerPath) || !File.Exists(verifiedInstallerPath))
        {
            throw new FileNotFoundException("Verified update installer not found.", verifiedInstallerPath);
        }
        if ((File.GetAttributes(verifiedInstallerPath) & FileAttributes.ReparsePoint) != 0)
        {
            throw new InvalidOperationException("Refused symlink/reparse-point update installer.");
        }

        var psi = new ProcessStartInfo
        {
            FileName = verifiedInstallerPath,
            WorkingDirectory = Path.GetDirectoryName(verifiedInstallerPath) ?? Environment.CurrentDirectory,
            UseShellExecute = false
        };
        psi.ArgumentList.Add("--silent");
        psi.ArgumentList.Add("--relaunch");

        using var proc = Process.Start(psi)
            ?? throw new InvalidOperationException("Failed to launch Opal update installer.");

        exitAppAction();
    }

    public static bool IsTrustedReleaseDownloadUrl(string? url)
    {
        if (string.IsNullOrWhiteSpace(url)) return false;
        if (!url.StartsWith(TrustedDownloadPrefix, StringComparison.Ordinal)) return false;
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri)) return false;
        return uri.Scheme == Uri.UriSchemeHttps &&
               string.Equals(uri.Host, "github.com", StringComparison.OrdinalIgnoreCase) &&
               string.IsNullOrEmpty(uri.UserInfo) &&
               string.IsNullOrEmpty(uri.Fragment);
    }

    public static string MapArchitectureToken(Architecture arch) => arch switch
    {
        Architecture.Arm64 => "arm64",
        Architecture.X86 => "x86",
        _ => "x64"
    };

    public static OpalReleaseInfo? ParseReleaseJson(JsonElement root, Architecture arch)
    {
        if (!root.TryGetProperty("tag_name", out var tagEl) || tagEl.ValueKind != JsonValueKind.String)
        {
            return null;
        }
        string tag = tagEl.GetString()!.Trim();
        string version = tag.TrimStart('v', 'V');
        if (string.IsNullOrWhiteSpace(version)) return null;

        string title = root.TryGetProperty("name", out var nameEl) && nameEl.ValueKind == JsonValueKind.String
            ? (nameEl.GetString() ?? tag).Trim()
            : tag;
        if (string.IsNullOrEmpty(title)) title = tag;

        string notes = root.TryGetProperty("body", out var bodyEl) && bodyEl.ValueKind == JsonValueKind.String
            ? (bodyEl.GetString() ?? "").Trim()
            : "";

        string htmlUrl = root.TryGetProperty("html_url", out var htmlEl) && htmlEl.ValueKind == JsonValueKind.String
            ? (htmlEl.GetString() ?? $"https://github.com/{RepoOwner}/{RepoName}/releases/latest")
            : $"https://github.com/{RepoOwner}/{RepoName}/releases/latest";

        bool isPre = root.TryGetProperty("prerelease", out var preEl) && preEl.ValueKind == JsonValueKind.True;
        DateTimeOffset published = DateTimeOffset.UtcNow;
        if (root.TryGetProperty("published_at", out var pubEl) && pubEl.ValueKind == JsonValueKind.String)
        {
            DateTimeOffset.TryParse(pubEl.GetString(), out published);
        }

        if (!root.TryGetProperty("assets", out var assetsEl) || assetsEl.ValueKind != JsonValueKind.Array)
        {
            return null;
        }

        var assets = new Dictionary<string, (string Url, long Size)>(StringComparer.OrdinalIgnoreCase);
        foreach (var asset in assetsEl.EnumerateArray())
        {
            string? aName = asset.TryGetProperty("name", out var an) && an.ValueKind == JsonValueKind.String ? an.GetString() : null;
            string? aUrl = asset.TryGetProperty("browser_download_url", out var au) && au.ValueKind == JsonValueKind.String ? au.GetString() : null;
            long aSize = asset.TryGetProperty("size", out var asz) && asz.ValueKind == JsonValueKind.Number && asz.TryGetInt64(out var s) ? s : 0;
            if (!string.IsNullOrWhiteSpace(aName) && IsTrustedReleaseDownloadUrl(aUrl))
            {
                assets[aName!] = (aUrl!, aSize);
            }
        }

        string archToken = MapArchitectureToken(arch);
        string[] candidateNames = archToken == "x64"
            ? new[] { "Opal-Setup-x64.exe", "Opal-Setup.exe" }
            : new[] { $"Opal-Setup-{archToken}.exe" };

        string? pickedName = candidateNames.FirstOrDefault(c => assets.ContainsKey(c));
        if (pickedName is null) return null;

        // Fail-closed: require either per-file .sha256 or SHA256SUMS.txt
        string perFileSha = $"{pickedName}.sha256";
        string? checksumName = assets.ContainsKey(perFileSha)
            ? perFileSha
            : (assets.ContainsKey("SHA256SUMS.txt") ? "SHA256SUMS.txt" : null);
        if (checksumName is null) return null;

        var binary = assets[pickedName];
        var checksum = assets[checksumName];
        string archLabel = archToken switch
        {
            "arm64" => "Windows ARM64",
            "x86" => "Windows x86",
            _ => "Windows x64"
        };

        return new OpalReleaseInfo(
            TagName: tag,
            Version: version,
            Title: title,
            ReleaseNotes: notes,
            HtmlUrl: htmlUrl,
            IsPreRelease: isPre,
            PublishedAt: published,
            AssetName: pickedName,
            DownloadUrl: binary.Url,
            AssetSizeBytes: binary.Size,
            ChecksumAssetName: checksumName,
            ChecksumUrl: checksum.Url,
            ArchitectureLabel: archLabel);
    }

    public static string? ExtractExpectedSha256(string checksumText, string assetName, string? checksumAssetName = null)
    {
        if (string.IsNullOrWhiteSpace(checksumText) || string.IsNullOrWhiteSpace(assetName))
        {
            return null;
        }

        var lines = checksumText
            .Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);

        bool allowBareHash = checksumAssetName is null
            || checksumAssetName.EndsWith(".sha256", StringComparison.OrdinalIgnoreCase);

        // Single-line per-file .sha256 (bare "<64hex>" allowed ONLY for *.sha256 filenames, never SHA256SUMS.txt)
        if (lines.Length == 1)
        {
            var singleParts = lines[0].Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
            if (singleParts.Length == 1 && allowBareHash && Sha256HexRegex.IsMatch(singleParts[0]))
            {
                return singleParts[0].ToLowerInvariant();
            }
            if (singleParts.Length >= 2 && Sha256HexRegex.IsMatch(singleParts[0]))
            {
                string fileToken = singleParts[^1].TrimStart('*');
                if (string.Equals(Path.GetFileName(fileToken), assetName, StringComparison.OrdinalIgnoreCase))
                {
                    return singleParts[0].ToLowerInvariant();
                }
            }
        }

        // Multi-line SHA256SUMS.txt
        foreach (string line in lines)
        {
            var parts = line.Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length < 2) continue;
            if (!Sha256HexRegex.IsMatch(parts[0])) continue;
            string fileToken = parts[^1].TrimStart('*');
            if (string.Equals(Path.GetFileName(fileToken), assetName, StringComparison.OrdinalIgnoreCase))
            {
                return parts[0].ToLowerInvariant();
            }
        }

        return null;
    }

    /// <summary>
    /// Compares two semantic versions (e.g. "2.0.1" vs "2.0.0", "2.1.0-beta.1" vs "2.1.0").
    /// Returns > 0 if a > b, 0 if equal, &lt; 0 if a &lt; b.
    /// </summary>
    public static int CompareSemVer(string? a, string? b)
    {
        var pa = ParseSemVer(a);
        var pb = ParseSemVer(b);
        if (pa.Major != pb.Major) return pa.Major.CompareTo(pb.Major);
        if (pa.Minor != pb.Minor) return pa.Minor.CompareTo(pb.Minor);
        if (pa.Patch != pb.Patch) return pa.Patch.CompareTo(pb.Patch);

        bool aPre = !string.IsNullOrEmpty(pa.Pre);
        bool bPre = !string.IsNullOrEmpty(pb.Pre);
        if (!aPre && !bPre) return 0;
        if (!aPre && bPre) return 1;  // 2.1.0 > 2.1.0-beta.1
        if (aPre && !bPre) return -1; // 2.1.0-beta.1 < 2.1.0
        return string.Compare(pa.Pre, pb.Pre, StringComparison.OrdinalIgnoreCase);
    }

    private static (int Major, int Minor, int Patch, string Pre) ParseSemVer(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return (0, 0, 0, "");
        string s = raw.Trim().TrimStart('v', 'V');
        int plus = s.IndexOf('+');
        if (plus >= 0) s = s[..plus];
        string pre = "";
        int dash = s.IndexOf('-');
        if (dash >= 0)
        {
            pre = s[(dash + 1)..];
            s = s[..dash];
        }
        var parts = s.Split('.');
        int major = parts.Length > 0 && int.TryParse(parts[0], out var mj) ? mj : 0;
        int minor = parts.Length > 1 && int.TryParse(parts[1], out var mn) ? mn : 0;
        int patch = parts.Length > 2 && int.TryParse(parts[2], out var pt) ? pt : 0;
        return (major, minor, patch, pre);
    }

    private static void CleanupStaleUpdateDirs()
    {
        try
        {
            string tmpRoot = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Opal", "tmp");
            if (!Directory.Exists(tmpRoot)) return;
            foreach (string dir in Directory.EnumerateDirectories(tmpRoot, "update_*"))
            {
                try
                {
                    var di = new DirectoryInfo(dir);
                    if ((di.Attributes & FileAttributes.ReparsePoint) != 0) continue;
                    if (DateTime.UtcNow - di.CreationTimeUtc > TimeSpan.FromMinutes(10))
                    {
                        di.Delete(recursive: true);
                    }
                }
                catch { }
            }
        }
        catch { }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        try { _bgCts.Cancel(); } catch { }
        try { _bgCts.Dispose(); } catch { }
        try { _http.Dispose(); } catch { }
    }
}
