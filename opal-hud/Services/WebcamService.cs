using System.IO;
using System.Runtime.InteropServices;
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
/// </summary>
public sealed class WebcamService : IDisposable
{
    private readonly SemaphoreSlim _lifecycle = new(1, 1);
    private MediaCapture? _capture;
    private MediaFrameReader? _reader;
    private volatile bool _running;
    private long _lastPreviewTickMs;
    private long _lastStreamTickMs;
    private int _processingFrame;

    public bool IsRunning => _running;
    public string CameraName { get; private set; } = "Webcam";
    public string? LastError { get; private set; }

    public event Action<BitmapSource>? PreviewFrameReady;
    public event Action<string>? StreamJpegReady;

    public async Task<bool> StartAsync()
    {
        await _lifecycle.WaitAsync().ConfigureAwait(false);
        try
        {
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

            MediaCapture? cap = null;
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
                    attempt.Dispose();
                }
            }

            if (cap is null)
            {
                LastError = "Camera access denied or busy";
                return false;
            }

            if (!cap.FrameSources.TryGetValue(chosenInfo.Id, out var frameSource))
            {
                frameSource = cap.FrameSources.Values.FirstOrDefault(s => s.Info.SourceKind == MediaFrameSourceKind.Color);
            }
            if (frameSource is null)
            {
                cap.Dispose();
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

            var reader = await cap.CreateFrameReaderAsync(frameSource, MediaEncodingSubtypes.Bgra8)
                .AsTask()
                .ConfigureAwait(false);
            reader.AcquisitionMode = MediaFrameReaderAcquisitionMode.Realtime;
            reader.FrameArrived += OnFrameArrived;

            var status = await reader.StartAsync().AsTask().ConfigureAwait(false);
            if (status != MediaFrameReaderStartStatus.Success)
            {
                reader.FrameArrived -= OnFrameArrived;
                reader.Dispose();
                cap.Dispose();
                LastError = $"Camera start failed ({status})";
                return false;
            }

            _capture = cap;
            _reader = reader;
            _lastPreviewTickMs = 0;
            _lastStreamTickMs = 0;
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
            _lifecycle.Release();
        }
    }

    public async Task StopAsync()
    {
        await _lifecycle.WaitAsync().ConfigureAwait(false);
        try
        {
            await StopInternalAsync().ConfigureAwait(false);
        }
        finally
        {
            _lifecycle.Release();
        }
    }

    private async Task StopInternalAsync()
    {
        _running = false;
        var reader = _reader;
        _reader = null;
        if (reader is not null)
        {
            try { reader.FrameArrived -= OnFrameArrived; } catch { }
            try { await reader.StopAsync().AsTask().ConfigureAwait(false); } catch { }
            try { reader.Dispose(); } catch { }
        }
        var cap = _capture;
        _capture = null;
        if (cap is not null)
        {
            try { cap.Dispose(); } catch { }
        }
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
            using var frame = sender.TryAcquireLatestFrame();
            var rawBmp = frame?.VideoMediaFrame?.SoftwareBitmap;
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

                byte[] bgra = CopyBgraBytes(bmp, w, h);
                if (bgra.Length == 0) return;

                var bs = BitmapSource.Create(w, h, 96, 96, PixelFormats.Bgra32, null, bgra, w * 4);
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

    private static byte[] CopyBgraBytes(SoftwareBitmap bmp, int width, int height)
    {
        using var buffer = bmp.LockBuffer(BitmapBufferAccessMode.Read);
        using var reference = buffer.CreateReference();
        var desc = buffer.GetPlaneDescription(0);
        byte[] dst = new byte[width * height * 4];

        var byteAccess = reference as IMemoryBufferByteAccess;
        if (byteAccess is null) return Array.Empty<byte>();

        byteAccess.GetBuffer(out IntPtr srcPtr, out uint capacity);
        if (srcPtr == IntPtr.Zero || capacity == 0) return Array.Empty<byte>();

        int rowBytes = width * 4;
        for (int y = 0; y < height; y++)
        {
            int srcOffset = desc.StartIndex + y * desc.Stride;
            if (srcOffset + rowBytes > capacity) break;
            Marshal.Copy(IntPtr.Add(srcPtr, srcOffset), dst, y * rowBytes, rowBytes);
        }
        return dst;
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
        try { StopAsync().GetAwaiter().GetResult(); } catch { }
        _lifecycle.Dispose();
    }

    [ComImport]
    [Guid("5B0D3235-4DBA-4D44-865E-8F1D0E4FD04D")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMemoryBufferByteAccess
    {
        void GetBuffer(out IntPtr buffer, out uint capacity);
    }
}
