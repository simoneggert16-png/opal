using System.IO;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.Media.Capture;
using Windows.Media.Capture.Frames;
using Windows.Media.MediaProperties;

namespace Opal.Services;

/// <summary>
/// Privacy-first Windows 11 native WinRT webcam capture for Opal Live Camera sharing.
/// Only acquires the RGB color camera (skipping Windows Hello IR sensors) while explicitly
/// toggled ON, and immediately disposes MediaCapture on Stop so the hardware LED turns off.
/// Uses CsWinRT SoftwareBitmap.CopyToBuffer with a reusable pixel buffer (zero IMemoryBufferByteAccess COM casts).
/// </summary>
public sealed class WebcamService : IDisposable
{
    private readonly SemaphoreSlim _lifecycle = new(1, 1);
    private MediaCapture? _capture;
    private MediaFrameReader? _reader;
    private byte[]? _frameBuffer;
    private volatile bool _running;
    private long _lastPreviewTickMs;
    private long _lastStreamTickMs;
    private int _processingFrame;
    private int _disposed;

    public bool IsRunning => _running;
    public string CameraName { get; private set; } = "Webcam";
    public string? LastError { get; private set; }

    public event Action<BitmapSource>? PreviewFrameReady;
    public event Action<string>? StreamJpegReady;

    public async Task<bool> StartAsync()
    {
        if (Volatile.Read(ref _disposed) != 0) return false;
        await _lifecycle.WaitAsync().ConfigureAwait(false);
        MediaCapture? cap = null;
        MediaFrameReader? reader = null;
        try
        {
            if (Volatile.Read(ref _disposed) != 0) return false;
            if (_running) return true;
            LastError = null;

            var groups = await MediaFrameSourceGroup.FindAllAsync().AsTask().ConfigureAwait(false);
            MediaFrameSourceGroup? chosenGroup = null;
            MediaFrameSourceInfo? chosenInfo = null;
            int bestScore = -1;

            foreach (var group in groups)
            {
                string gName = group.DisplayName ?? "";
                bool isIr = gName.Contains("IR", StringComparison.OrdinalIgnoreCase)
                         || gName.Contains("Infrared", StringComparison.OrdinalIgnoreCase)
                         || gName.Contains("Depth", StringComparison.OrdinalIgnoreCase);

                foreach (var info in group.SourceInfos)
                {
                    if (info.SourceKind != MediaFrameSourceKind.Color) continue;
                    if (info.MediaStreamType != MediaStreamType.VideoPreview
                        && info.MediaStreamType != MediaStreamType.VideoRecord)
                        continue;

                    int score = isIr ? 10 : 100;
                    if (info.MediaStreamType == MediaStreamType.VideoPreview) score += 20;
                    if (gName.Contains("HP", StringComparison.OrdinalIgnoreCase)
                        || gName.Contains("Integrated", StringComparison.OrdinalIgnoreCase)
                        || gName.Contains("Webcam", StringComparison.OrdinalIgnoreCase))
                        score += 10;

                    if (score > bestScore)
                    {
                        bestScore = score;
                        chosenGroup = group;
                        chosenInfo = info;
                    }
                }
            }

            if (chosenGroup is null || chosenInfo is null)
            {
                LastError = "No color webcam found";
                return false;
            }

            CameraName = string.IsNullOrWhiteSpace(chosenGroup.DisplayName)
                ? "Windows Webcam"
                : chosenGroup.DisplayName;

            foreach (var sharing in new[] { MediaCaptureSharingMode.ExclusiveControl, MediaCaptureSharingMode.SharedReadOnly })
            {
                var attempt = new MediaCapture();
                var settings = new MediaCaptureInitializationSettings
                {
                    SourceGroup = chosenGroup,
                    SharingMode = sharing,
                    MemoryPreference = MediaCaptureMemoryPreference.Cpu,
                    StreamingCaptureMode = StreamingCaptureMode.Video
                };
                try
                {
                    await attempt.InitializeAsync(settings).AsTask().ConfigureAwait(false);
                    cap = attempt;
                    break;
                }
                catch
                {
                    try { attempt.Dispose(); } catch { }
                }
            }

            if (cap is null)
            {
                LastError = "Camera access denied or busy";
                return false;
            }

            cap.Failed += OnCaptureFailed;

            if (!cap.FrameSources.TryGetValue(chosenInfo.Id, out var frameSource))
            {
                frameSource = cap.FrameSources.Values.FirstOrDefault(s => s.Info.SourceKind == MediaFrameSourceKind.Color);
            }
            if (frameSource is null)
            {
                LastError = "Color video stream unavailable";
                return false;
            }

            // Pick an efficient ~640-960px format so live preview + 1 FPS encode stay silky & cool.
            var preferredFormat = frameSource.SupportedFormats
                .Where(f => f.VideoFormat is not null && f.VideoFormat.Width >= 320 && f.VideoFormat.Width <= 1280)
                .OrderBy(f => Math.Abs((int)f.VideoFormat.Width - 640))
                .FirstOrDefault();
            if (preferredFormat is not null)
            {
                try { await frameSource.SetFormatAsync(preferredFormat).AsTask().ConfigureAwait(false); }
                catch { }
            }

            reader = await cap.CreateFrameReaderAsync(frameSource, MediaEncodingSubtypes.Bgra8)
                .AsTask()
                .ConfigureAwait(false);
            reader.AcquisitionMode = MediaFrameReaderAcquisitionMode.Realtime;
            reader.FrameArrived += OnFrameArrived;

            var status = await reader.StartAsync().AsTask().ConfigureAwait(false);
            if (status != MediaFrameReaderStartStatus.Success)
            {
                LastError = $"Camera start failed ({status})";
                return false;
            }

            _capture = cap;
            _reader = reader;
            cap = null;
            reader = null;
            Volatile.Write(ref _lastPreviewTickMs, 0);
            Volatile.Write(ref _lastStreamTickMs, 0);
            _running = true;
            return true;
        }
        catch (Exception ex)
        {
            LastError = ex.Message;
            await StopInternalAsync().ConfigureAwait(false);
            return false;
        }
        finally
        {
            // Clean up partially initialized reader/capture if StartAsync failed before ownership transfer
            if (reader is not null)
            {
                try { reader.FrameArrived -= OnFrameArrived; } catch { }
                try { await reader.StopAsync().AsTask().ConfigureAwait(false); } catch { }
                try { reader.Dispose(); } catch { }
            }
            if (cap is not null)
            {
                try { cap.Failed -= OnCaptureFailed; } catch { }
                try { cap.Dispose(); } catch { }
            }
            _lifecycle.Release();
        }
    }

    private void OnCaptureFailed(MediaCapture sender, MediaCaptureFailedEventArgs errorEventArgs)
    {
        LastError = string.IsNullOrWhiteSpace(errorEventArgs.Message) ? "Camera capture failed" : errorEventArgs.Message;
        _running = false;
        if (Volatile.Read(ref _disposed) == 0)
        {
            _ = Task.Run(StopAsync);
        }
    }

    public async Task StopAsync()
    {
        if (Volatile.Read(ref _disposed) != 0 && _capture is null && _reader is null) return;
        bool acquired = false;
        try
        {
            await _lifecycle.WaitAsync().ConfigureAwait(false);
            acquired = true;
            await StopInternalAsync().ConfigureAwait(false);
        }
        catch (ObjectDisposedException) { }
        finally
        {
            if (acquired)
            {
                try { _lifecycle.Release(); } catch (ObjectDisposedException) { }
            }
        }
    }

    private async Task StopInternalAsync()
    {
        _running = false;
        var reader = Interlocked.Exchange(ref _reader, null);
        if (reader is not null)
        {
            try { reader.FrameArrived -= OnFrameArrived; } catch { }
            try { await reader.StopAsync().AsTask().ConfigureAwait(false); } catch { }
            try { reader.Dispose(); } catch { }
        }

        // Wait for any in-flight OnFrameArrived callback to finish before disposing MediaCapture
        int waitMs = 0;
        while (Volatile.Read(ref _processingFrame) != 0 && waitMs < 500)
        {
            await Task.Delay(5).ConfigureAwait(false);
            waitMs += 5;
        }

        var cap = Interlocked.Exchange(ref _capture, null);
        if (cap is not null)
        {
            try { cap.Failed -= OnCaptureFailed; } catch { }
            try { cap.Dispose(); } catch { }
        }

        _frameBuffer = null;
    }

    private void OnFrameArrived(MediaFrameReader sender, MediaFrameArrivedEventArgs args)
    {
        if (!_running) return;
        long nowMs = Environment.TickCount64;
        bool wantPreview = (nowMs - Volatile.Read(ref _lastPreviewTickMs)) >= 66; // ~15 FPS preview
        bool wantStream = (nowMs - Volatile.Read(ref _lastStreamTickMs)) >= 950;  // ~1 FPS Gemini Live
        if (!wantPreview && !wantStream) return;
        if (Interlocked.Exchange(ref _processingFrame, 1) != 0) return;

        try
        {
            if (!_running) return;
            using var frame = sender.TryAcquireLatestFrame();
            using var rawBmp = frame?.VideoMediaFrame?.SoftwareBitmap;
            if (rawBmp is null) return;

            SoftwareBitmap? converted = null;
            SoftwareBitmap bmp = rawBmp;
            if (rawBmp.BitmapPixelFormat != BitmapPixelFormat.Bgra8 || rawBmp.BitmapAlphaMode == BitmapAlphaMode.Straight)
            {
                converted = SoftwareBitmap.Convert(rawBmp, BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied);
                bmp = converted;
            }

            try
            {
                int w = bmp.PixelWidth;
                int h = bmp.PixelHeight;
                if (w <= 0 || h <= 0) return;

                int byteCount = w * h * 4;
                byte[] dst = _frameBuffer is not null && _frameBuffer.Length == byteCount
                    ? _frameBuffer
                    : (_frameBuffer = new byte[byteCount]);

                bmp.CopyToBuffer(dst.AsBuffer());

                var pixelFormat = bmp.BitmapAlphaMode == BitmapAlphaMode.Ignore
                    ? PixelFormats.Bgr32
                    : PixelFormats.Pbgra32;

                var bs = BitmapSource.Create(w, h, 96, 96, pixelFormat, null, dst, w * 4);
                bs.Freeze();

                if (wantPreview)
                {
                    Volatile.Write(ref _lastPreviewTickMs, nowMs);
                    PreviewFrameReady?.Invoke(bs);
                }

                if (wantStream)
                {
                    Volatile.Write(ref _lastStreamTickMs, nowMs);
                    string b64 = EncodeJpegBase64(bs, maxWidth: 768, quality: 78);
                    if (!string.IsNullOrEmpty(b64))
                    {
                        StreamJpegReady?.Invoke(b64);
                    }
                }
            }
            finally
            {
                converted?.Dispose();
            }
        }
        catch { }
        finally
        {
            Interlocked.Exchange(ref _processingFrame, 0);
        }
    }

    private static string EncodeJpegBase64(BitmapSource source, int maxWidth, int quality)
    {
        BitmapSource toEncode = source;
        if (source.PixelWidth > maxWidth)
        {
            double scale = (double)maxWidth / source.PixelWidth;
            var transformed = new TransformedBitmap(source, new ScaleTransform(scale, scale));
            transformed.Freeze();
            toEncode = transformed;
        }
        var encoder = new JpegBitmapEncoder { QualityLevel = quality };
        encoder.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(toEncode));
        using var ms = new MemoryStream(32 * 1024);
        encoder.Save(ms);
        return Convert.ToBase64String(ms.GetBuffer(), 0, (int)ms.Length);
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        _running = false;
        bool completed = false;
        try
        {
            // Offload StopAsync to thread pool so STA UI threads never deadlock waiting on WinRT tasks
            completed = Task.Run(StopAsync).Wait(1500);
        }
        catch { }
        if (completed)
        {
            try { _lifecycle.Dispose(); } catch { }
        }
    }
}
