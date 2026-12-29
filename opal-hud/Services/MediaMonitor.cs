using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Windows.Media.Control;
using Color = System.Windows.Media.Color;

namespace Opal.Services;

public sealed record MediaSnapshot(
    bool HasSession,
    bool IsPlaying,
    string Title,
    string Artist,
    string SourceApp,
    BitmapSource? AlbumArt,
    Color AccentColor,
    TimeSpan Position,
    TimeSpan Duration,
    bool CanNext,
    bool CanPrevious);

public sealed class MediaMonitor
{
    private static readonly TimeSpan WinRtTimeout = TimeSpan.FromMilliseconds(1200);
    private const int MaxThumbnailBytes = 4 * 1024 * 1024;

    private volatile GlobalSystemMediaTransportControlsSessionManager? _manager;
    private volatile GlobalSystemMediaTransportControlsSession? _currentSession;
    private string _lastArtKey = string.Empty;
    private BitmapSource? _cachedArt;
    private Color _cachedAccent = Color.FromRgb(48, 209, 88);
    private MediaSnapshot _lastGood = Empty;

    public static MediaSnapshot Empty => new(
        false, false, string.Empty, string.Empty, string.Empty,
        null, Color.FromRgb(245, 245, 247), TimeSpan.Zero, TimeSpan.Zero, false, false);

    private static async Task<(bool Ok, T? Value)> WithTimeoutAsync<T>(Task<T> task, TimeSpan timeout)
    {
        using var cts = new CancellationTokenSource();
        var delayTask = Task.Delay(timeout, cts.Token);
        var completed = await Task.WhenAny(task, delayTask).ConfigureAwait(false);
        if (completed != task)
        {
            // Observe any fault and safely dispose timed-out WinRT stream/handles if they arrive later
            _ = task.ContinueWith(static t =>
            {
                if (t.IsCompletedSuccessfully)
                {
                    if (t.Result is IDisposable disp)
                    {
                        try { disp.Dispose(); } catch { }
                    }
                }
                else
                {
                    _ = t.Exception;
                }
            }, TaskScheduler.Default);
            return (false, default);
        }

        cts.Cancel();
        return (true, await task.ConfigureAwait(false));
    }

    private void ResetManagerState()
    {
        _manager = null;
        _currentSession = null;
    }

    public async Task<MediaSnapshot> PollAsync()
    {
        try
        {
            var mgr = _manager;
            if (mgr is null)
            {
                var mgrRes = await WithTimeoutAsync(
                    GlobalSystemMediaTransportControlsSessionManager.RequestAsync().AsTask(),
                    WinRtTimeout).ConfigureAwait(false);
                if (!mgrRes.Ok || mgrRes.Value is null) return _lastGood;
                mgr = mgrRes.Value;
                _manager = mgr;
            }

            var session = PickBestSession(mgr);
            _currentSession = session;
            if (session is null) { _lastGood = Empty; return Empty; }

            var playback = session.GetPlaybackInfo();
            var status = playback?.PlaybackStatus;
            bool isPlaying = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing;
            bool isPaused = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Paused;
            if (!isPlaying && !isPaused) { _lastGood = Empty; return Empty; }

            var propsRes = await WithTimeoutAsync(session.TryGetMediaPropertiesAsync().AsTask(), WinRtTimeout).ConfigureAwait(false);
            if (!propsRes.Ok || propsRes.Value is null) return _lastGood;

            var props = propsRes.Value;
            string title = props.Title?.Trim() ?? string.Empty;
            string artist = props.Artist?.Trim() ?? string.Empty;
            if (string.IsNullOrEmpty(title) && string.IsNullOrEmpty(artist)) { _lastGood = Empty; return Empty; }

            string sourceApp = FormatSourceApp(session.SourceAppUserModelId);
            string artKey = $"{sourceApp}|{title}|{artist}";

            bool trackChanged = artKey != _lastArtKey;
            bool needsArtRetry = !trackChanged && _cachedArt is null && props.Thumbnail is not null;

            if (trackChanged || needsArtRetry)
            {
                if (trackChanged)
                {
                    _cachedArt = null;
                    _cachedAccent = sourceApp.Equals("Spotify", StringComparison.OrdinalIgnoreCase)
                        ? Color.FromRgb(48, 214, 108)
                        : Color.FromRgb(235, 235, 245);
                }

                if (props.Thumbnail is null)
                {
                    _lastArtKey = artKey;
                }
                else
                {
                    try
                    {
                        var thumbRes = await WithTimeoutAsync(props.Thumbnail.OpenReadAsync().AsTask(), WinRtTimeout).ConfigureAwait(false);
                        if (thumbRes.Ok && thumbRes.Value is not null)
                        {
                            using var stream = thumbRes.Value;
                            using var netStream = stream.AsStreamForRead();
                            using var ms = await ReadBoundedStreamAsync(netStream, MaxThumbnailBytes, WinRtTimeout).ConfigureAwait(false);
                            if (ms is not null && ms.Length > 0)
                            {
                                ms.Position = 0;
                                var bmp = new BitmapImage();
                                bmp.BeginInit();
                                bmp.CacheOption = BitmapCacheOption.OnLoad;
                                bmp.DecodePixelWidth = 128;
                                bmp.StreamSource = ms;
                                bmp.EndInit();
                                bmp.Freeze();

                                _cachedArt = bmp;
                                _cachedAccent = ExtractVibrantAccent(bmp, _cachedAccent);
                                _lastArtKey = artKey;
                            }
                        }
                    }
                    catch { }
                }
            }

            var tl = session.GetTimelineProperties();
            TimeSpan duration = tl?.EndTime ?? TimeSpan.Zero;
            TimeSpan position = tl?.Position ?? TimeSpan.Zero;
            if (isPlaying && tl is not null && tl.LastUpdatedTime != DateTimeOffset.MinValue)
            {
                var elapsed = DateTimeOffset.UtcNow - tl.LastUpdatedTime.ToUniversalTime();
                if (elapsed > TimeSpan.Zero && elapsed < TimeSpan.FromHours(4)) position += elapsed;
            }
            if (duration > TimeSpan.Zero && position > duration) position = duration;
            if (position < TimeSpan.Zero) position = TimeSpan.Zero;

            bool canNext = playback?.Controls?.IsNextEnabled ?? true;
            bool canPrev = playback?.Controls?.IsPreviousEnabled ?? true;

            _lastGood = new MediaSnapshot(true, isPlaying, title, artist, sourceApp, _cachedArt, _cachedAccent, position, duration, canNext, canPrev);
            return _lastGood;
        }
        catch (COMException)
        {
            ResetManagerState();
            return _lastGood;
        }
        catch (ObjectDisposedException)
        {
            ResetManagerState();
            return _lastGood;
        }
        catch
        {
            return _lastGood;
        }
    }

    private static async Task<MemoryStream?> ReadBoundedStreamAsync(Stream source, int maxBytes, TimeSpan timeout)
    {
        using var cts = new CancellationTokenSource(timeout);
        var ms = new MemoryStream(16 * 1024);
        byte[] chunk = new byte[16 * 1024];
        int total = 0;
        try
        {
            while (true)
            {
                int read = await source.ReadAsync(chunk, 0, chunk.Length, cts.Token).ConfigureAwait(false);
                if (read <= 0) break;
                total += read;
                if (total > maxBytes)
                {
                    ms.Dispose();
                    return null;
                }
                ms.Write(chunk, 0, read);
            }
            return ms;
        }
        catch
        {
            ms.Dispose();
            return null;
        }
    }

    public Task TogglePlayPauseAsync() => Task.Run(async () =>
    {
        try
        {
            var mgr = _manager;
            var s = _currentSession ?? (mgr is not null ? PickBestSession(mgr) : null);
            if (s is not null) await WithTimeoutAsync(s.TryTogglePlayPauseAsync().AsTask(), WinRtTimeout).ConfigureAwait(false);
        }
        catch (COMException) { ResetManagerState(); }
        catch (ObjectDisposedException) { ResetManagerState(); }
        catch { }
    });

    public Task NextAsync() => Task.Run(async () =>
    {
        try
        {
            var mgr = _manager;
            var s = _currentSession ?? (mgr is not null ? PickBestSession(mgr) : null);
            if (s is not null) await WithTimeoutAsync(s.TrySkipNextAsync().AsTask(), WinRtTimeout).ConfigureAwait(false);
        }
        catch (COMException) { ResetManagerState(); }
        catch (ObjectDisposedException) { ResetManagerState(); }
        catch { }
    });

    public Task PreviousAsync() => Task.Run(async () =>
    {
        try
        {
            var mgr = _manager;
            var s = _currentSession ?? (mgr is not null ? PickBestSession(mgr) : null);
            if (s is not null) await WithTimeoutAsync(s.TrySkipPreviousAsync().AsTask(), WinRtTimeout).ConfigureAwait(false);
        }
        catch (COMException) { ResetManagerState(); }
        catch (ObjectDisposedException) { ResetManagerState(); }
        catch { }
    });

    private static GlobalSystemMediaTransportControlsSession? PickBestSession(GlobalSystemMediaTransportControlsSessionManager manager)
    {
        var sessions = manager.GetSessions();
        if (sessions is null || sessions.Count == 0) return manager.GetCurrentSession();

        GlobalSystemMediaTransportControlsSession? bestPlaying = null;
        GlobalSystemMediaTransportControlsSession? bestPausedSpotify = null;
        GlobalSystemMediaTransportControlsSession? bestPausedAny = null;

        foreach (var s in sessions)
        {
            var st = s.GetPlaybackInfo()?.PlaybackStatus;
            bool isSpotify = (s.SourceAppUserModelId ?? string.Empty).Contains("spotify", StringComparison.OrdinalIgnoreCase);

            if (st == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Playing)
            {
                if (isSpotify) return s;
                bestPlaying ??= s;
            }
            else if (st == GlobalSystemMediaTransportControlsSessionPlaybackStatus.Paused)
            {
                if (isSpotify) bestPausedSpotify ??= s;
                bestPausedAny ??= s;
            }
        }
        return bestPlaying ?? bestPausedSpotify ?? bestPausedAny ?? manager.GetCurrentSession();
    }

    private static string FormatSourceApp(string? aumid)
    {
        if (string.IsNullOrWhiteSpace(aumid)) return "Media";
        string lower = aumid.ToLowerInvariant();
        if (lower.Contains("spotify")) return "Spotify";
        if (lower.Contains("chrome")) return "Chrome";
        if (lower.Contains("msedge") || lower.Contains("edge")) return "Edge";
        if (lower.Contains("firefox")) return "Firefox";
        if (lower.Contains("applemusic")) return "Apple Music";
        if (lower.Contains("vlc")) return "VLC";
        int bang = aumid.IndexOf('!');
        string clean = bang > 0 ? aumid[..bang] : aumid;
        if (clean.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) clean = clean[..^4];
        int dot = clean.LastIndexOf('.');
        if (dot >= 0 && dot + 1 < clean.Length) clean = clean[(dot + 1)..];
        return clean.Length > 14 ? clean[..14] : clean;
    }

    private static Color ExtractVibrantAccent(BitmapSource bmp, Color fallback)
    {
        try
        {
            var formatted = new FormatConvertedBitmap(bmp, PixelFormats.Bgra32, null, 0);
            int w = formatted.PixelWidth, h = formatted.PixelHeight;
            if (w <= 0 || h <= 0) return fallback;
            byte[] pixels = new byte[w * h * 4];
            formatted.CopyPixels(pixels, w * 4, 0);

            double sumR = 0, sumG = 0, sumB = 0, weightSum = 0;
            int step = Math.Max(1, (w * h) / 400);
            for (int i = 0; i < w * h; i += step)
            {
                int idx = i * 4;
                byte b = pixels[idx], g = pixels[idx + 1], r = pixels[idx + 2];
                int max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b));
                double sat = max == 0 ? 0 : (max - min) / (double)max;
                double lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
                if (lum < 0.16) continue;
                double weight = 0.25 + sat * sat * 2.5;
                sumR += r * weight; sumG += g * weight; sumB += b * weight; weightSum += weight;
            }
            if (weightSum < 1.0) return fallback;
            double avgR = sumR / weightSum, avgG = sumG / weightSum, avgB = sumB / weightSum;
            double avgLum = (0.299 * avgR + 0.587 * avgG + 0.114 * avgB) / 255.0;
            if (avgLum < 0.58)
            {
                double boost = 0.68 / Math.Max(0.15, avgLum);
                avgR = Math.Min(255, avgR * boost); avgG = Math.Min(255, avgG * boost); avgB = Math.Min(255, avgB * boost);
            }
            return Color.FromRgb((byte)avgR, (byte)avgG, (byte)avgB);
        }
        catch { return fallback; }
    }
}
