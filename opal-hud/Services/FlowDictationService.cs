using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using Application = System.Windows.Application;
using Clipboard = System.Windows.Clipboard;

namespace Opal.Services;

public enum FlowPhase
{
    Idle,
    Listening,
    Processing,
    Pasted,
    Error
}

public enum FlowProviderMode
{
    Auto,
    LocalWhisper,
    Gemini,
    Groq
}

public sealed class FlowSettings
{
    public string Provider { get; set; } = "Auto"; // Auto | LocalWhisper | Gemini | Groq
    public string LocalWhisperModel { get; set; } = "small"; // base | small | medium | large-v3-turbo
    public bool SmartAiCleanup { get; set; } = true;
    public bool ContextAwareTone { get; set; } = true;
    public bool SwissGermanToHighGerman { get; set; } =
        System.Globalization.CultureInfo.CurrentCulture.Name.Equals("de-CH", StringComparison.OrdinalIgnoreCase);
    public bool SwissOrthographySs { get; set; } =
        System.Globalization.CultureInfo.CurrentCulture.Name.Equals("de-CH", StringComparison.OrdinalIgnoreCase);
    public bool PreserveClipboard { get; set; } = true;
    public string CustomVocabulary { get; set; } = "Opal, DeskDive, Antigravity, Claude Code, Codex, Windows 11, Whisper";
    public string GroqApiKey { get; set; } = "";
}

public sealed record FlowSnapshot(
    FlowPhase Phase,
    string StatusText,
    string DetailText,
    string LastTranscript,
    string EngineBadge);

/// <summary>
/// Built-in Opal Flow Dictation (full feature parity with Simon's MX Voice Flow):
/// - 100% Local Offline Whisper (`faster-whisper` warm persistent worker, $0.00, zero API key!)
/// - Google Gemini Transcribe 1 Smart Mode (`gemini-transcribe-1`, disfluency + self-correction cleanup)
/// - Groq Free Cloud (`whisper-large-v3-turbo` + `llama-3.3-70b-versatile` context-aware tone polish)
/// - Context-aware app formatting (Coding / Chat / Document), custom vocabulary, Swiss-German &amp; `ss`
///   orthography, voice paragraph commands, and atomic cursor paste with clipboard preservation.
/// </summary>
public sealed class FlowDictationService : IDisposable
{
    private const int SampleRate = 16000;
    private const short BitsPerSample = 16;
    private const short Channels = 1;
    private const int BufferMs = 40;
    private const int BufferCount = 6;
    private const int CALLBACK_FUNCTION = 0x00030000;
    private const int MM_WIM_DATA = 0x3C0;
    private const uint INPUT_KEYBOARD = 1;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const uint KEYEVENTF_UNICODE = 0x0004;
    private const ushort VK_CONTROL = 0x11;
    private const ushort VK_V = 0x56;

    private static readonly float[] BellWeights = { 0.45f, 0.72f, 0.94f, 1.00f, 0.94f, 0.72f, 0.45f };
    private static readonly string[] KnownHallucinations =
    {
        "untertitel der amara.org",
        "untertitel von",
        "vielen dank fürs zuschauen",
        "danke fürs zuschauen",
        "thank you for watching",
        "thanks for watching",
        "subtitles by",
        "amara.org"
    };

    private static readonly JsonSerializerOptions JsonOpts = new() { WriteIndented = true, PropertyNameCaseInsensitive = true };

    public static string SettingsPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "flow_settings.json");

    private readonly object _lifecycleLock = new();
    private readonly object _streamLock = new();
    private readonly SemaphoreSlim _localWorkerLock = new(1, 1);
    private readonly WaveInProc _callbackDelegate;
    private readonly HttpClient _http;
    private readonly float[] _liveBars = new float[7];

    private FlowSettings _settings;
    private Process? _localWorker;
    private string _localWorkerModel = "";
    private IntPtr _hWaveIn = IntPtr.Zero;
    private WAVEHDR[]? _headers;
    private GCHandle[]? _headerPins;
    private byte[][]? _buffers;
    private GCHandle[]? _bufferPins;
    private MemoryStream? _pcmStream;
    private volatile bool _isRecording;
    private volatile bool _isProcessing;
    private float _maxPeak;
    private IntPtr _targetHwnd = IntPtr.Zero;
    private string _targetAppName = "Desktop";
    private string _targetStyleCategory = "general";
    private long _recordStartTick;
    private CancellationTokenSource? _activeCts;
    private CancellationTokenSource? _toastClearCts;

    private FlowSnapshot _snapshot = new(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Local Whisper + Cloud", "", "");

    public event Action<FlowSnapshot>? StateChanged;

    public FlowSnapshot Snapshot => _snapshot;
    public FlowSettings Settings => _settings;
    public bool IsActive => _isRecording || _isProcessing;
    public bool IsRecording => _isRecording;

    public FlowDictationService()
    {
        _settings = LoadSettings();
        _callbackDelegate = OnWaveInCallback;
        var handler = new SocketsHttpHandler
        {
            PooledConnectionLifetime = TimeSpan.FromMinutes(10),
            PooledConnectionIdleTimeout = TimeSpan.FromMinutes(5),
            EnableMultipleHttp2Connections = true
        };
        _http = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(22) };

        // Pre-warm cloud TLS or local faster-whisper worker cleanly in background
        _ = Task.Run(async () =>
        {
            try
            {
                var mode = ParseProvider(_settings.Provider);
                var (geminiKey, groqKey) = LoadCloudKeys(_settings);
                if (mode == FlowProviderMode.LocalWhisper ||
                    (mode == FlowProviderMode.Auto && string.IsNullOrWhiteSpace(geminiKey) && string.IsNullOrWhiteSpace(groqKey)))
                {
                    await PrewarmLocalWorkerAsync().ConfigureAwait(false);
                }
                else if (!string.IsNullOrWhiteSpace(geminiKey))
                {
                    using var req = new HttpRequestMessage(HttpMethod.Head, "https://generativelanguage.googleapis.com/");
                    await _http.SendAsync(req).ConfigureAwait(false);
                }
            }
            catch { }
        });
    }

    public static FlowProviderMode ParseProvider(string? raw) => (raw ?? "Auto").Trim().ToLowerInvariant() switch
    {
        "local" or "localwhisper" or "whisper" or "offline" => FlowProviderMode.LocalWhisper,
        "gemini" => FlowProviderMode.Gemini,
        "groq" => FlowProviderMode.Groq,
        _ => FlowProviderMode.Auto
    };

    public FlowProviderMode ActiveProviderMode => ParseProvider(_settings.Provider);

    public void UpdateSettings(Action<FlowSettings> mutate)
    {
        bool restartLocal = false;
        string prevModel = _settings.LocalWhisperModel;
        mutate(_settings);
        if (!string.Equals(prevModel, _settings.LocalWhisperModel, StringComparison.OrdinalIgnoreCase))
            restartLocal = true;
        SaveSettings(_settings);

        if (restartLocal) StopLocalWorker();
        if (ParseProvider(_settings.Provider) == FlowProviderMode.LocalWhisper)
        {
            _ = Task.Run(PrewarmLocalWorkerAsync);
        }
    }

    public static FlowSettings LoadSettings()
    {
        try
        {
            if (File.Exists(SettingsPath))
            {
                var loaded = JsonSerializer.Deserialize<FlowSettings>(File.ReadAllText(SettingsPath), JsonOpts);
                if (loaded is not null) return loaded;
            }
        }
        catch { }

        var fresh = new FlowSettings();
        // Gracefully import non-secret vocabulary & orthography prefs from MXVoiceFlow if present on this PC
        try
        {
            string mxPath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MXVoiceFlow", "settings.json");
            if (File.Exists(mxPath))
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(mxPath));
                var r = doc.RootElement;
                if (r.TryGetProperty("CustomVocabulary", out var cv) && !string.IsNullOrWhiteSpace(cv.GetString()))
                    fresh.CustomVocabulary = cv.GetString()!;
                if (r.TryGetProperty("SwissOrthographySs", out var sw) && sw.ValueKind is JsonValueKind.True or JsonValueKind.False)
                    fresh.SwissOrthographySs = sw.GetBoolean();
                if (r.TryGetProperty("LocalWhisperModel", out var lm) && !string.IsNullOrWhiteSpace(lm.GetString()))
                    fresh.LocalWhisperModel = lm.GetString()!;
            }
        }
        catch { }

        SaveSettings(fresh);
        return fresh;
    }

    public static void SaveSettings(FlowSettings settings)
    {
        try
        {
            string? dir = Path.GetDirectoryName(SettingsPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            File.WriteAllText(SettingsPath, JsonSerializer.Serialize(settings, JsonOpts));
        }
        catch { }
    }

    public float[] GetLiveBarsCopy()
    {
        var copy = new float[7];
        lock (_streamLock) { Array.Copy(_liveBars, copy, 7); }
        return copy;
    }

    public void ToggleDictation()
    {
        if (_isRecording) _ = StopAndTranscribeAsync();
        else if (!_isProcessing) StartRecording();
    }

    public void OnHybridButtonDown()
    {
        if (_isProcessing) return;
        if (_isRecording) { _ = StopAndTranscribeAsync(); return; }
        StartRecording();
    }

    public void OnHybridButtonUp()
    {
        if (!_isRecording) return;
        if (Environment.TickCount64 - _recordStartTick >= 320)
            _ = StopAndTranscribeAsync();
    }

    public void Cancel()
    {
        _activeCts?.Cancel();
        lock (_lifecycleLock)
        {
            if (_isRecording || _hWaveIn != IntPtr.Zero)
            {
                _isRecording = false;
                CloseWaveDeviceUnlocked();
                lock (_streamLock)
                {
                    _pcmStream?.Dispose();
                    _pcmStream = null;
                    Array.Clear(_liveBars, 0, _liveBars.Length);
                }
            }
        }
        _isProcessing = false;
        Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Dictation cancelled", "", ""));
    }

    public bool StartRecording()
    {
        _toastClearCts?.Cancel();
        lock (_lifecycleLock)
        {
            if (_isRecording || _isProcessing) return false;
            CaptureForegroundTarget();

            lock (_streamLock)
            {
                _pcmStream?.Dispose();
                _pcmStream = new MemoryStream(SampleRate * 2 * 30);
                _maxPeak = 0f;
                Array.Clear(_liveBars, 0, _liveBars.Length);
            }

            short blockAlign = (short)(Channels * (BitsPerSample / 8));
            var fmt = new WAVEFORMATEX
            {
                wFormatTag = 1,
                nChannels = Channels,
                nSamplesPerSec = SampleRate,
                nAvgBytesPerSec = SampleRate * blockAlign,
                nBlockAlign = blockAlign,
                wBitsPerSample = BitsPerSample,
                cbSize = 0
            };

            int micId = ResolveBestPhysicalMicId();
            int res = waveInOpen(out _hWaveIn, micId, ref fmt, _callbackDelegate, IntPtr.Zero, CALLBACK_FUNCTION);
            if (res != 0 && micId != -1)
                res = waveInOpen(out _hWaveIn, -1, ref fmt, _callbackDelegate, IntPtr.Zero, CALLBACK_FUNCTION);

            if (res != 0 || _hWaveIn == IntPtr.Zero)
            {
                _hWaveIn = IntPtr.Zero;
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "No microphone", "Check Windows audio input", "", ""), 2400);
                return false;
            }

            int bufBytes = (SampleRate * blockAlign * BufferMs) / 1000;
            _headers = new WAVEHDR[BufferCount];
            _headerPins = new GCHandle[BufferCount];
            _buffers = new byte[BufferCount][];
            _bufferPins = new GCHandle[BufferCount];

            for (int i = 0; i < BufferCount; i++)
            {
                _buffers[i] = new byte[bufBytes];
                _bufferPins[i] = GCHandle.Alloc(_buffers[i], GCHandleType.Pinned);
                _headers[i] = new WAVEHDR
                {
                    lpData = _bufferPins[i].AddrOfPinnedObject(),
                    dwBufferLength = (uint)bufBytes,
                    dwUser = (IntPtr)i
                };
                _headerPins[i] = GCHandle.Alloc(_headers[i], GCHandleType.Pinned);
                waveInPrepareHeader(_hWaveIn, _headerPins[i].AddrOfPinnedObject(), (uint)Marshal.SizeOf<WAVEHDR>());
                waveInAddBuffer(_hWaveIn, _headerPins[i].AddrOfPinnedObject(), (uint)Marshal.SizeOf<WAVEHDR>());
            }

            _isRecording = true;
            _recordStartTick = Environment.TickCount64;
            if (waveInStart(_hWaveIn) != 0)
            {
                _isRecording = false;
                CloseWaveDeviceUnlocked();
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Mic busy", "Could not start recording", "", ""), 2200);
                return false;
            }
        }

        string engineHint = ActiveProviderMode == FlowProviderMode.LocalWhisper ? "Offline Whisper" : _targetAppName;
        Publish(new FlowSnapshot(FlowPhase.Listening, $"Flow · {engineHint}", "Speak now — press Ctrl+Shift+D or release to paste", "", ""));
        return true;
    }

    public async Task StopAndTranscribeAsync()
    {
        byte[] wavBytes;
        double durationSec;
        float peak;

        lock (_lifecycleLock)
        {
            if (!_isRecording) return;
            _isRecording = false;
            CloseWaveDeviceUnlocked();

            byte[] pcm;
            lock (_streamLock)
            {
                pcm = _pcmStream?.ToArray() ?? Array.Empty<byte>();
                _pcmStream?.Dispose();
                _pcmStream = null;
                peak = _maxPeak;
                Array.Clear(_liveBars, 0, _liveBars.Length);
            }

            durationSec = pcm.Length / (double)(SampleRate * 2);
            wavBytes = BuildWav(pcm);
        }

        if (durationSec < 0.22 || peak < 0.004f)
        {
            Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Local Whisper + Cloud", "", ""));
            return;
        }

        _isProcessing = true;
        _activeCts?.Cancel();
        _activeCts = new CancellationTokenSource(TimeSpan.FromSeconds(25));
        var ct = _activeCts.Token;

        var mode = ParseProvider(_settings.Provider);
        string procLabel = mode == FlowProviderMode.LocalWhisper ? "Flow · Local Whisper…" : "Flow · Polishing…";
        Publish(new FlowSnapshot(FlowPhase.Processing, procLabel, $"Transcribing {durationSec:0.0}s for {_targetAppName}", "", ""));

        try
        {
            var (geminiKey, groqKey) = LoadCloudKeys(_settings);
            var vocab = ParseCustomVocabulary(_settings.CustomVocabulary);

            string? text = null;
            string badge = "";
            string? error = null;

            // 1. Explicit 100% Local Offline Whisper ($0.00, zero cloud!)
            if (mode == FlowProviderMode.LocalWhisper)
            {
                var (ok, res, err) = await TryLocalFasterWhisperAsync(wavBytes, _settings, ct).ConfigureAwait(false);
                if (ok) { text = res; badge = $"Local Whisper ({_settings.LocalWhisperModel})"; }
                else error = err;
            }
            else
            {
                // 2. Primary Cloud: Gemini Transcribe 1 Smart Mode
                if ((mode is FlowProviderMode.Auto or FlowProviderMode.Gemini) && !string.IsNullOrWhiteSpace(geminiKey))
                {
                    var (ok, res, err) = await TryGeminiTranscribe1Async(wavBytes, geminiKey, vocab, _settings, ct).ConfigureAwait(false);
                    if (ok) { text = res; badge = "Gemini Transcribe 1"; }
                    else error = err;
                }

                // 3. Fast Cloud Alternative: Groq Whisper Turbo + Llama 3.3 70B Tone Cleanup
                if (text is null && (mode is FlowProviderMode.Auto or FlowProviderMode.Groq) && !string.IsNullOrWhiteSpace(groqKey))
                {
                    var (ok, res, err) = await TryGroqPipelineAsync(wavBytes, groqKey, vocab, _settings, _targetAppName, _targetStyleCategory, ct).ConfigureAwait(false);
                    if (ok) { text = res; badge = "Groq Whisper Turbo"; }
                    else error ??= err;
                }

                // 4. Automatic Offline Fallback to Local Whisper in Auto mode!
                if (text is null && mode == FlowProviderMode.Auto)
                {
                    var (ok, res, err) = await TryLocalFasterWhisperAsync(wavBytes, _settings, ct).ConfigureAwait(false);
                    if (ok) { text = res; badge = $"Local Whisper ({_settings.LocalWhisperModel})"; }
                    else error ??= err;
                }
            }

            if (text is null)
            {
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Flow error", error ?? "No cloud key or faster-whisper installed", "", ""), 3200);
                return;
            }

            if (string.IsNullOrWhiteSpace(text))
            {
                Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "No speech detected", "", badge));
                return;
            }

            PasteTextIntoTarget(text, _targetHwnd, _settings.PreserveClipboard);
            string preview = text.Length > 48 ? text[..48].TrimEnd() + "…" : text;
            PublishTransient(new FlowSnapshot(FlowPhase.Pasted, $"Pasted · {badge}", preview, text, badge), 2100);
        }
        catch (OperationCanceledException)
        {
            Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Cancelled", "", ""));
        }
        catch (Exception ex)
        {
            PublishTransient(new FlowSnapshot(FlowPhase.Error, "Flow error", ex.Message, "", ""), 2800);
        }
        finally
        {
            _isProcessing = false;
        }
    }

    private async Task PrewarmLocalWorkerAsync()
    {
        await _localWorkerLock.WaitAsync().ConfigureAwait(false);
        try
        {
            await EnsureLocalWorkerStartedAsync(_settings.LocalWhisperModel, CancellationToken.None).ConfigureAwait(false);
        }
        catch { }
        finally { _localWorkerLock.Release(); }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryLocalFasterWhisperAsync(
        byte[] wavBytes, FlowSettings settings, CancellationToken ct)
    {
        await _localWorkerLock.WaitAsync(ct).ConfigureAwait(false);
        string tempWav = Path.Combine(Path.GetTempPath(), $"opalflow_{Guid.NewGuid():N}.wav");
        try
        {
            await File.WriteAllBytesAsync(tempWav, wavBytes, ct).ConfigureAwait(false);
            if (!await EnsureLocalWorkerStartedAsync(settings.LocalWhisperModel, ct).ConfigureAwait(false))
            {
                return (false, "", "Install Python faster-whisper (`pip install faster-whisper`) for offline mode");
            }

            var reqJson = JsonSerializer.Serialize(new
            {
                wav_path = tempWav,
                vocab = settings.CustomVocabulary
            });
            await _localWorker!.StandardInput.WriteLineAsync(reqJson).ConfigureAwait(false);
            await _localWorker.StandardInput.FlushAsync(ct).ConfigureAwait(false);

            string? line = await _localWorker.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (string.IsNullOrWhiteSpace(line))
                return (false, "", "Local Whisper worker returned no response");

            using var doc = JsonDocument.Parse(line);
            if (doc.RootElement.TryGetProperty("error", out var errProp))
                return (false, "", errProp.GetString() ?? "Local Whisper error");

            string raw = doc.RootElement.TryGetProperty("text", out var tProp) ? (tProp.GetString() ?? "").Trim() : "";
            if (IsEmptyOrHallucination(raw)) return (true, "", null);

            string cleaned = settings.SmartAiCleanup ? ApplyLocalSmartCleanup(raw) : raw;
            cleaned = ApplyFinalRules(cleaned, settings);
            return (true, cleaned, null);
        }
        catch (Exception ex)
        {
            return (false, "", $"Local Whisper: {ex.Message}");
        }
        finally
        {
            try { if (File.Exists(tempWav)) File.Delete(tempWav); } catch { }
            _localWorkerLock.Release();
        }
    }

    private async Task<bool> EnsureLocalWorkerStartedAsync(string modelSize, CancellationToken ct)
    {
        if (_localWorker is not null && !_localWorker.HasExited &&
            string.Equals(_localWorkerModel, modelSize, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        StopLocalWorker();

        string? scriptPath = FindLocalWorkerScript();
        if (scriptPath is null) return false;

        string pyExe = ResolvePythonExe();
        try
        {
            _localWorker = Process.Start(new ProcessStartInfo
            {
                FileName = pyExe,
                Arguments = $"\"{scriptPath}\" --model {modelSize}",
                UseShellExecute = false,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
                StandardInputEncoding = new UTF8Encoding(false),
                StandardOutputEncoding = Encoding.UTF8
            });
            if (_localWorker is null || _localWorker.HasExited) return false;

            // Wait for warm-up ready signal from faster-whisper
            string? readyLine = await _localWorker.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (string.IsNullOrWhiteSpace(readyLine))
            {
                StopLocalWorker();
                return false;
            }
            using var doc = JsonDocument.Parse(readyLine);
            if (doc.RootElement.TryGetProperty("status", out var st) && st.GetString() == "ready")
            {
                _localWorkerModel = modelSize;
                return true;
            }
            StopLocalWorker();
            return false;
        }
        catch
        {
            StopLocalWorker();
            return false;
        }
    }

    private void StopLocalWorker()
    {
        try
        {
            if (_localWorker is not null && !_localWorker.HasExited)
                _localWorker.Kill(entireProcessTree: true);
        }
        catch { }
        _localWorker = null;
        _localWorkerModel = "";
    }

    private static string? FindLocalWorkerScript()
    {
        string[] candidates =
        {
            Path.Combine(AppContext.BaseDirectory, "local_stt_worker.py"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "local_stt_worker.py"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".gemini", "antigravity", "scratch", "OpalRepo", "opal-hud", "local_stt_worker.py")
        };
        return candidates.FirstOrDefault(File.Exists);
    }

    private static string ResolvePythonExe()
    {
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string[] candidates =
        {
            Path.Combine(local, "Programs", "Python", "Python312", "python.exe"),
            Path.Combine(local, "Programs", "Python", "Python313", "python.exe"),
            Path.Combine(local, "Programs", "Python", "Python311", "python.exe"),
        };
        foreach (var c in candidates)
            if (File.Exists(c)) return c;
        return "python";
    }

    private async Task<(bool Ok, string Text, string? Error)> TryGeminiTranscribe1Async(
        byte[] wavBytes, string apiKey, string[] vocab, FlowSettings settings, CancellationToken ct)
    {
        try
        {
            object modeField = settings.SmartAiCleanup ? (object)"smart" : new { type = "verbatim" };
            var payload = new
            {
                model = "gemini-transcribe-1",
                store = false,
                input = new object[]
                {
                    new { type = "audio", data = Convert.ToBase64String(wavBytes), mime_type = "audio/wav" }
                },
                generation_config = new
                {
                    transcription_config = new { mode = modeField, custom_vocabulary = vocab }
                }
            };

            using var req = new HttpRequestMessage(HttpMethod.Post, "https://generativelanguage.googleapis.com/v1beta/interactions")
            {
                Content = new StringContent(JsonSerializer.Serialize(payload), Encoding.UTF8, "application/json")
            };
            req.Headers.Add("x-goog-api-key", apiKey.Trim());
            req.Headers.Add("Api-Revision", "2026-05-20");

            using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
            string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            if (!resp.IsSuccessStatusCode) return (false, "", $"Gemini HTTP {(int)resp.StatusCode}");

            string raw = ExtractInteractionsText(body);
            if (IsEmptyOrHallucination(raw)) return (true, "", null);
            return (true, ApplyFinalRules(raw, settings), null);
        }
        catch (Exception ex) { return (false, "", ex.Message); }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryGroqPipelineAsync(
        byte[] wavBytes, string groqKey, string[] vocab, FlowSettings settings,
        string appName, string styleCat, CancellationToken ct)
    {
        try
        {
            using var form = new MultipartFormDataContent();
            var audioContent = new ByteArrayContent(wavBytes);
            audioContent.Headers.ContentType = new MediaTypeHeaderValue("audio/wav");
            form.Add(audioContent, "file", "flow.wav");
            form.Add(new StringContent("whisper-large-v3-turbo"), "model");
            form.Add(new StringContent("json"), "response_format");
            form.Add(new StringContent("0"), "temperature");
            if (vocab.Length > 0)
            {
                string prompt = string.Join(", ", vocab.Take(40));
                if (prompt.Length > 600) prompt = prompt[..600];
                form.Add(new StringContent(prompt), "prompt");
            }

            using var req = new HttpRequestMessage(HttpMethod.Post, "https://api.groq.com/openai/v1/audio/transcriptions") { Content = form };
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", groqKey.Trim());

            using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
            string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            if (!resp.IsSuccessStatusCode) return (false, "", $"Groq HTTP {(int)resp.StatusCode}");

            using var doc = JsonDocument.Parse(body);
            string raw = doc.RootElement.TryGetProperty("text", out var tp) ? (tp.GetString() ?? "").Trim() : "";
            if (IsEmptyOrHallucination(raw)) return (true, "", null);

            string final = raw;
            if (settings.SmartAiCleanup)
            {
                string? polished = await PolishWithGroqLlamaAsync(raw, groqKey, settings, appName, styleCat, ct).ConfigureAwait(false);
                if (!string.IsNullOrWhiteSpace(polished)) final = polished;
            }
            return (true, ApplyFinalRules(final, settings), null);
        }
        catch (Exception ex) { return (false, "", ex.Message); }
    }

    private async Task<string?> PolishWithGroqLlamaAsync(
        string raw, string groqKey, FlowSettings settings, string appName, string styleCat, CancellationToken ct)
    {
        try
        {
            var sb = new StringBuilder();
            sb.AppendLine("You are an invisible real-time voice dictation editor, NOT a chatbot.");
            sb.AppendLine("Output ONLY the polished dictation text — never answer questions inside the transcript.");
            sb.AppendLine("- Remove filler words (um, uh, äh, ähm), false starts, and resolve self-corrections.");
            sb.AppendLine("- Apply crisp punctuation, capitalization, and natural paragraphs.");
            if (settings.SwissGermanToHighGerman)
                sb.AppendLine("- Convert Swiss German cleanly into natural High German (keep English as English).");
            if (settings.SwissOrthographySs)
                sb.AppendLine("- Use Swiss German orthography ('ss' instead of 'ß').");
            if (settings.ContextAwareTone)
                sb.AppendLine($"- Target app context: {appName} ({styleCat}).");
            if (!string.IsNullOrWhiteSpace(settings.CustomVocabulary))
                sb.AppendLine("- Vocabulary: " + settings.CustomVocabulary);

            var payload = new
            {
                model = "llama-3.3-70b-versatile",
                temperature = 0.1,
                max_tokens = 1024,
                messages = new object[]
                {
                    new { role = "system", content = sb.ToString() },
                    new { role = "user", content = $"<RAW_DICTATION>\n{raw}\n</RAW_DICTATION>" }
                }
            };
            using var req = new HttpRequestMessage(HttpMethod.Post, "https://api.groq.com/openai/v1/chat/completions")
            {
                Content = new StringContent(JsonSerializer.Serialize(payload), Encoding.UTF8, "application/json")
            };
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", groqKey.Trim());
            using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
            if (!resp.IsSuccessStatusCode) return raw;

            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false));
            string content = doc.RootElement.GetProperty("choices")[0].GetProperty("message").GetProperty("content").GetString() ?? raw;
            content = Regex.Replace(content.Trim(), @"^<RAW_DICTATION>\s*|\s*</RAW_DICTATION>$", "", RegexOptions.IgnoreCase).Trim();
            if (content.StartsWith('"') && content.EndsWith('"') && content.Length >= 2 && !raw.StartsWith('"'))
                content = content[1..^1].Trim();
            return content;
        }
        catch { return raw; }
    }

    private static string ApplyLocalSmartCleanup(string raw)
    {
        string s = Regex.Replace(raw, @"\b(ähm|äh|ühm|hm|uhm|um+|uh+)\b[,\s]*", "", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"\s*(neuer absatz|new paragraph)\s*", "\n\n", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"\s*(neue zeile|new line)\s*", "\n", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"[ \t]{2,}", " ").Trim();
        if (s.Length > 0 && char.IsLower(s[0]))
            s = char.ToUpper(s[0]) + s[1..];
        return s;
    }

    private static string ApplyFinalRules(string text, FlowSettings settings)
    {
        if (string.IsNullOrEmpty(text)) return text;
        string s = text.Trim();
        if (settings.SwissOrthographySs)
            s = s.Replace("ß", "ss").Replace("ẞ", "SS");
        return s;
    }

    private static string[] ParseCustomVocabulary(string raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return Array.Empty<string>();
        return raw.Split(new[] { ',', ';', '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries)
            .Select(x => x.Trim()).Where(x => x.Length > 0 && x.Length <= 80)
            .Distinct(StringComparer.OrdinalIgnoreCase).Take(250).ToArray();
    }

    private static (string GeminiKey, string GroqKey) LoadCloudKeys(FlowSettings settings)
    {
        string gemini = Environment.GetEnvironmentVariable("GEMINI_API_KEY") ?? "";
        string groq = !string.IsNullOrWhiteSpace(settings.GroqApiKey)
            ? settings.GroqApiKey
            : (Environment.GetEnvironmentVariable("GROQ_API_KEY") ?? "");

        try
        {
            string envFile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config", "deskdive", "env");
            if (File.Exists(envFile))
            {
                foreach (var raw in File.ReadAllLines(envFile))
                {
                    string line = raw.Trim();
                    if (line.Length == 0 || line.StartsWith('#')) continue;
                    int eq = line.IndexOf('=');
                    if (eq <= 0) continue;
                    string k = line[..eq].Trim();
                    string v = line[(eq + 1)..].Trim().Trim('"').Trim('\'');
                    if (k.Equals("GEMINI_API_KEY", StringComparison.OrdinalIgnoreCase) && string.IsNullOrWhiteSpace(gemini)) gemini = v;
                    if (k.Equals("GROQ_API_KEY", StringComparison.OrdinalIgnoreCase) && string.IsNullOrWhiteSpace(groq)) groq = v;
                }
            }
        }
        catch { }

        return (gemini, groq);
    }

    private static string ExtractInteractionsText(string json)
    {
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        if (root.TryGetProperty("output_text", out var ot) && ot.ValueKind == JsonValueKind.String)
        {
            var s = ot.GetString();
            if (!string.IsNullOrEmpty(s)) return s.Trim();
        }
        if (root.TryGetProperty("steps", out var steps) && steps.ValueKind == JsonValueKind.Array)
        {
            var sb = new StringBuilder();
            foreach (var step in steps.EnumerateArray())
            {
                if (!step.TryGetProperty("type", out var st) || st.GetString() != "model_output") continue;
                if (step.TryGetProperty("content", out var arr) && arr.ValueKind == JsonValueKind.Array)
                {
                    foreach (var item in arr.EnumerateArray())
                        if (item.TryGetProperty("text", out var t) && t.ValueKind == JsonValueKind.String)
                            sb.Append(t.GetString());
                }
            }
            return sb.ToString().Trim();
        }
        return "";
    }

    private static bool IsEmptyOrHallucination(string text)
    {
        if (string.IsNullOrWhiteSpace(text)) return true;
        string lower = text.Trim().ToLowerInvariant();
        if (lower.Length <= 1) return true;
        foreach (var h in KnownHallucinations)
            if (lower.Contains(h)) return true;
        return false;
    }

    private void CaptureForegroundTarget()
    {
        _targetHwnd = NativeMethods.GetForegroundWindow();
        _targetAppName = "Desktop";
        _targetStyleCategory = "general";
        if (_targetHwnd == IntPtr.Zero) return;
        NativeMethods.GetWindowThreadProcessId(_targetHwnd, out uint pid);
        if (pid == 0) return;
        try
        {
            using var p = Process.GetProcessById((int)pid);
            string n = (p.ProcessName ?? "").ToLowerInvariant();
            _targetAppName = n switch
            {
                "chrome" => "Chrome", "msedge" => "Edge", "brave" => "Brave", "firefox" => "Firefox",
                "code" => "VS Code", "antigravity" => "Antigravity", "whatsapp" => "WhatsApp",
                "discord" => "Discord", "slack" => "Slack", "onenote" => "OneNote", "winword" => "Word",
                "excel" => "Excel", "outlook" => "Outlook", "notion" => "Notion", "obsidian" => "Obsidian",
                "notepad" => "Notepad", "windowsterminal" => "Terminal",
                _ => string.IsNullOrWhiteSpace(p.ProcessName) ? "App" : p.ProcessName
            };
            _targetStyleCategory = n switch
            {
                "antigravity" or "code" or "cursor" or "windowsterminal" or "pwsh" or "powershell" or "cmd" or "devenv" => "coding",
                "whatsapp" or "discord" or "telegram" or "slack" or "teams" => "chat",
                "winword" or "onenote" or "outlook" or "obsidian" or "notion" => "document",
                _ => "general"
            };
        }
        catch { }
    }

    private static void PasteTextIntoTarget(string text, IntPtr targetHwnd, bool preserveClipboard)
    {
        if (string.IsNullOrEmpty(text)) return;
        if (targetHwnd != IntPtr.Zero && NativeMethods.GetForegroundWindow() != targetHwnd)
        {
            SetForegroundWindow(targetHwnd);
            Thread.Sleep(35);
        }

        string? prevText = null;
        bool hadPrev = false;
        bool clipOk = false;

        Application.Current?.Dispatcher.Invoke(() =>
        {
            try
            {
                if (preserveClipboard && Clipboard.ContainsText())
                {
                    prevText = Clipboard.GetText();
                    hadPrev = true;
                }
                Clipboard.SetDataObject(text, copy: true);
                clipOk = true;
            }
            catch { clipOk = false; }
        });

        if (clipOk)
        {
            Thread.Sleep(25);
            SendCtrlV();
            if (preserveClipboard && hadPrev && prevText is not null)
            {
                string saved = prevText;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    Thread.Sleep(180);
                    Application.Current?.Dispatcher.Invoke(() =>
                    {
                        try { Clipboard.SetDataObject(saved, copy: true); } catch { }
                    });
                });
            }
        }
        else SendUnicodeText(text);
    }

    private static void SendCtrlV()
    {
        var down = new[] { MakeKey(VK_CONTROL, false), MakeKey(VK_V, false) };
        SendInput((uint)down.Length, down, Marshal.SizeOf<INPUT>());
        Thread.Sleep(15);
        var up = new[] { MakeKey(VK_V, true), MakeKey(VK_CONTROL, true) };
        SendInput((uint)up.Length, up, Marshal.SizeOf<INPUT>());
    }

    private static void SendUnicodeText(string text)
    {
        var inputs = new List<INPUT>(text.Length * 2);
        foreach (char ch in text)
        {
            inputs.Add(new INPUT { type = INPUT_KEYBOARD, u = new INPUTUNION { ki = new KEYBDINPUT { wScan = ch, dwFlags = KEYEVENTF_UNICODE } } });
            inputs.Add(new INPUT { type = INPUT_KEYBOARD, u = new INPUTUNION { ki = new KEYBDINPUT { wScan = ch, dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } } });
        }
        if (inputs.Count > 0) SendInput((uint)inputs.Count, inputs.ToArray(), Marshal.SizeOf<INPUT>());
    }

    private static INPUT MakeKey(ushort vk, bool keyUp) => new()
    {
        type = INPUT_KEYBOARD,
        u = new INPUTUNION { ki = new KEYBDINPUT { wVk = vk, dwFlags = keyUp ? KEYEVENTF_KEYUP : 0 } }
    };

    private void OnWaveInCallback(IntPtr hwi, uint uMsg, IntPtr dwInstance, IntPtr dwParam1, IntPtr dwParam2)
    {
        if (uMsg != MM_WIM_DATA || dwParam1 == IntPtr.Zero || !_isRecording) return;
        var hdr = Marshal.PtrToStructure<WAVEHDR>(dwParam1);
        int idx = (int)hdr.dwUser;
        int recorded = (int)hdr.dwBytesRecorded;

        var buffers = _buffers;
        if (recorded > 0 && buffers is not null && idx >= 0 && idx < buffers.Length)
        {
            var buf = buffers[idx];
            float localPeak = 0f;
            int totalSamples = recorded / 2;
            int perBar = Math.Max(1, totalSamples / 7);
            var bars = new float[7];
            for (int b = 0; b < 7; b++)
            {
                int s0 = b * perBar;
                int s1 = Math.Min(totalSamples, s0 + perBar);
                double sq = 0;
                for (int s = s0; s < s1; s++)
                {
                    float norm = Math.Abs(BitConverter.ToInt16(buf, s * 2) / 32768f);
                    if (norm > localPeak) localPeak = norm;
                    sq += norm * norm;
                }
                float rms = (float)Math.Sqrt(sq / Math.Max(1, s1 - s0));
                bars[b] = Math.Clamp((float)Math.Pow(Math.Min(1f, rms * 11.5f), 0.62) * BellWeights[b], 0f, 1f);
            }

            lock (_streamLock)
            {
                if (_isRecording && _pcmStream is not null)
                {
                    _pcmStream.Write(buf, 0, recorded);
                    if (localPeak > _maxPeak) _maxPeak = localPeak;
                    Array.Copy(bars, _liveBars, 7);
                }
            }
        }

        if (_isRecording && hwi != IntPtr.Zero)
        {
            try { waveInAddBuffer(hwi, dwParam1, (uint)Marshal.SizeOf<WAVEHDR>()); } catch { }
        }
    }

    private static int ResolveBestPhysicalMicId()
    {
        int count = waveInGetNumDevs();
        for (int i = 0; i < count; i++)
        {
            var caps = new WAVEINCAPS();
            if (waveInGetDevCaps((IntPtr)i, ref caps, (uint)Marshal.SizeOf<WAVEINCAPS>()) == 0)
            {
                string lower = (caps.szPname ?? "").ToLowerInvariant();
                if (!lower.Contains("oculus") && !lower.Contains("mixed reality") && !lower.Contains("virtual") && !lower.Contains("steam streaming"))
                    return i;
            }
        }
        return -1;
    }

    private static byte[] BuildWav(byte[] pcm)
    {
        using var ms = new MemoryStream(44 + pcm.Length);
        using var bw = new BinaryWriter(ms, Encoding.ASCII);
        short blockAlign = (short)(Channels * (BitsPerSample / 8));
        bw.Write(Encoding.ASCII.GetBytes("RIFF"));
        bw.Write(36 + pcm.Length);
        bw.Write(Encoding.ASCII.GetBytes("WAVE"));
        bw.Write(Encoding.ASCII.GetBytes("fmt "));
        bw.Write(16);
        bw.Write((short)1);
        bw.Write(Channels);
        bw.Write(SampleRate);
        bw.Write(SampleRate * blockAlign);
        bw.Write(blockAlign);
        bw.Write(BitsPerSample);
        bw.Write(Encoding.ASCII.GetBytes("data"));
        bw.Write(pcm.Length);
        bw.Write(pcm);
        return ms.ToArray();
    }

    private void CloseWaveDeviceUnlocked()
    {
        IntPtr handle = _hWaveIn;
        _hWaveIn = IntPtr.Zero;
        if (handle != IntPtr.Zero)
        {
            try { waveInStop(handle); } catch { }
            try { waveInReset(handle); } catch { }
            if (_headerPins is not null)
                for (int i = 0; i < _headerPins.Length; i++)
                    if (_headerPins[i].IsAllocated)
                    {
                        try { waveInUnprepareHeader(handle, _headerPins[i].AddrOfPinnedObject(), (uint)Marshal.SizeOf<WAVEHDR>()); } catch { }
                        _headerPins[i].Free();
                    }
            if (_bufferPins is not null)
                for (int i = 0; i < _bufferPins.Length; i++)
                    if (_bufferPins[i].IsAllocated) _bufferPins[i].Free();
            try { waveInClose(handle); } catch { }
        }
        _headerPins = null; _bufferPins = null; _headers = null; _buffers = null;
    }

    private void Publish(FlowSnapshot snap)
    {
        _snapshot = snap;
        StateChanged?.Invoke(snap);
    }

    private void PublishTransient(FlowSnapshot snap, int clearAfterMs)
    {
        Publish(snap);
        _toastClearCts?.Cancel();
        var cts = new CancellationTokenSource();
        _toastClearCts = cts;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(clearAfterMs, cts.Token).ConfigureAwait(false);
                if (!cts.IsCancellationRequested && !_isRecording && !_isProcessing)
                    Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Local Whisper + Cloud", snap.LastTranscript, snap.EngineBadge));
            }
            catch (OperationCanceledException) { }
        });
    }

    public void Dispose()
    {
        Cancel();
        StopLocalWorker();
        _toastClearCts?.Cancel();
        _activeCts?.Dispose();
        _localWorkerLock.Dispose();
        _http.Dispose();
    }

    private delegate void WaveInProc(IntPtr hwi, uint uMsg, IntPtr dwInstance, IntPtr dwParam1, IntPtr dwParam2);

    [StructLayout(LayoutKind.Sequential)]
    private struct WAVEFORMATEX { public ushort wFormatTag; public short nChannels; public int nSamplesPerSec; public int nAvgBytesPerSec; public short nBlockAlign; public short wBitsPerSample; public short cbSize; }
    [StructLayout(LayoutKind.Sequential)]
    private struct WAVEHDR { public IntPtr lpData; public uint dwBufferLength; public uint dwBytesRecorded; public IntPtr dwUser; public uint dwFlags; public uint dwLoops; public IntPtr lpNext; public IntPtr reserved; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct WAVEINCAPS { public ushort wMid; public ushort wPid; public uint vDriverVersion; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string szPname; public uint dwFormats; public ushort wChannels; public ushort wReserved1; }
    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Explicit)]
    private struct INPUTUNION { [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public MOUSEINPUT mi; }
    [StructLayout(LayoutKind.Sequential)]
    private struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    private struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [DllImport("winmm.dll")] private static extern int waveInGetNumDevs();
    [DllImport("winmm.dll", CharSet = CharSet.Unicode)] private static extern int waveInGetDevCaps(IntPtr uDeviceID, ref WAVEINCAPS pwic, uint cbwic);
    [DllImport("winmm.dll")] private static extern int waveInOpen(out IntPtr phwi, int uDeviceID, ref WAVEFORMATEX pwfx, WaveInProc dwCallback, IntPtr dwInstance, int fdwOpen);
    [DllImport("winmm.dll")] private static extern int waveInPrepareHeader(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInUnprepareHeader(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInAddBuffer(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInStart(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInStop(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInReset(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInClose(IntPtr hwi);
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
}
