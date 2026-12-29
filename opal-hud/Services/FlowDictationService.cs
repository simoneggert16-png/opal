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
    EditingListening,
    Processing,
    Pasted,
    Error
}

public sealed record FlowMicDevice(int DeviceId, string Name)
{
    public override string ToString() => Name;
}

public sealed record FlowSnapshot(
    FlowPhase Phase,
    string StatusText,
    string DetailText,
    string LastTranscript,
    string EngineBadge,
    bool IsEditMode = false);

/// <summary>
/// Built-in Opal Flow Pro (Wispr Flow-grade speech-to-text &amp; opt-in voice editing for Windows 11):
/// - Custom Dictionary (Wörterbibliothek) + exact Wrong-&gt;Right auto-corrections
/// - Voice Snippets (short spoken triggers -&gt; full reusable text blocks)
/// - Opt-in Speech Text Editing: when VoiceEditEnabled is ON and text is highlighted in any app,
///   spoken instructions rewrite/translate/shorten/polish the selection directly in place!
/// - Smart AI Cleanup vs. exact Verbatim mode, App-Aware Tone, Swiss-German -&gt; High German,
///   Swiss 'ss', Auto-Translate to English, Whisper quiet-voice boost, and Local History log.
/// - Primary: Gemini Transcribe 1 + Gemini Flash (uses existing GEMINI_API_KEY out of the box),
///   Optional: Groq Cloud (Whisper v3 Turbo + Llama 3.3 70B).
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
    private const ushort VK_C = 0x43;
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

    private readonly object _lifecycleLock = new();
    private readonly object _streamLock = new();
    private readonly SemaphoreSlim _localWorkerLock = new(1, 1);
    private readonly WaveInProc _callbackDelegate;
    private readonly HttpClient _http;
    private readonly float[] _liveBars = new float[7];

    private FlowSettings _settings = FlowSettings.Load();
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
    private string _targetProcess = "";
    private string _targetTitle = "";
    private string _targetAppName = "Desktop";
    private string _targetStyleCategory = "general";
    private string? _capturedSelection;
    private bool _activeSessionIsEdit;
    private long _recordStartTick;
    private CancellationTokenSource? _activeCts;
    private CancellationTokenSource? _toastClearCts;

    private FlowSnapshot _snapshot = new(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Speak into any Windows app", "", "");

    public event Action<FlowSnapshot>? StateChanged;
    public event Action? HistoryUpdated;

    public FlowSnapshot Snapshot => _snapshot;
    public FlowSettings Settings => _settings;
    public bool IsActive => _isRecording || _isProcessing;
    public bool IsRecording => _isRecording;

    public FlowDictationService()
    {
        _callbackDelegate = OnWaveInCallback;
        var handler = new SocketsHttpHandler
        {
            PooledConnectionLifetime = TimeSpan.FromMinutes(10),
            PooledConnectionIdleTimeout = TimeSpan.FromMinutes(5),
            EnableMultipleHttp2Connections = true
        };
        _http = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(22) };

        _ = Task.Run(async () =>
        {
            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Head, "https://generativelanguage.googleapis.com/");
                await _http.SendAsync(req).ConfigureAwait(false);
            }
            catch { }
        });
    }

    public static string SettingsPath => FlowSettings.SettingsPath;
    public static FlowSettings LoadSettings() => FlowSettings.Load();
    public static void SaveSettings(FlowSettings settings) => settings.Save();

    public void ReloadSettings()
    {
        _settings = FlowSettings.Load();
    }

    public void UpdateSettings(FlowSettings updated)
    {
        _settings = updated;
        _settings.Save();
        if (string.Equals(_settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase))
            _ = Task.Run(PrewarmLocalWorkerAsync);
    }

    public void UpdateSettings(Action<FlowSettings> mutate)
    {
        mutate(_settings);
        _settings.Save();
        if (string.Equals(_settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase))
            _ = Task.Run(PrewarmLocalWorkerAsync);
    }

    public void SetVoiceEditEnabled(bool enabled)
    {
        _settings.VoiceEditEnabled = enabled;
        _settings.Save();
    }

    public static List<FlowMicDevice> GetInputDevices()
    {
        var list = new List<FlowMicDevice> { new(-1, "Auto (Best Physical Microphone)") };
        int count = waveInGetNumDevs();
        for (int i = 0; i < count; i++)
        {
            var caps = new WAVEINCAPS();
            if (waveInGetDevCaps((IntPtr)i, ref caps, (uint)Marshal.SizeOf<WAVEINCAPS>()) == 0)
            {
                string name = string.IsNullOrWhiteSpace(caps.szPname) ? $"Microphone {i + 1}" : caps.szPname.Trim();
                list.Add(new FlowMicDevice(i, name));
            }
        }
        return list;
    }

    public float[] GetLiveBarsCopy()
    {
        var copy = new float[7];
        lock (_streamLock) { Array.Copy(_liveBars, copy, 7); }
        return copy;
    }

    public void ToggleDictation()
    {
        if (_isRecording) _ = StopAndProcessAsync();
        else if (!_isProcessing) StartRecording();
    }

    public void OnHybridButtonDown()
    {
        if (_isProcessing) return;
        if (_isRecording) { _ = StopAndProcessAsync(); return; }
        StartRecording();
    }

    public void OnHybridButtonUp()
    {
        if (!_isRecording) return;
        if (Environment.TickCount64 - _recordStartTick >= 320) _ = StopAndProcessAsync();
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
        _capturedSelection = null;
        _activeSessionIsEdit = false;
        Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Dictation cancelled", "", ""));
    }

    public bool StartRecording()
    {
        _toastClearCts?.Cancel();
        _settings = FlowSettings.Load();

        lock (_lifecycleLock)
        {
            if (_isRecording || _isProcessing) return false;

            CaptureForegroundTarget();

            // Opt-in Speech Text Editing: ONLY probe selected text if the user explicitly enabled VoiceEditEnabled!
            _capturedSelection = null;
            _activeSessionIsEdit = false;
            if (_settings.VoiceEditEnabled && _targetHwnd != IntPtr.Zero)
            {
                string? sel = TryCaptureSelectedTextFromTarget(_targetHwnd);
                if (!string.IsNullOrWhiteSpace(sel))
                {
                    _capturedSelection = sel;
                    _activeSessionIsEdit = true;
                }
            }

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

            int micId = ResolveMicId(_settings.MicDeviceId);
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

        if (_activeSessionIsEdit)
        {
            int selChars = _capturedSelection?.Length ?? 0;
            Publish(new FlowSnapshot(
                FlowPhase.EditingListening,
                $"Flow Edit · {_targetAppName}",
                $"Speak how to rewrite {selChars} selected chars (Esc to cancel)",
                "",
                "",
                IsEditMode: true));
        }
        else
        {
            Publish(new FlowSnapshot(
                FlowPhase.Listening,
                $"Flow · {_targetAppName}",
                "Speak now — press Ctrl+Shift+D or release to paste",
                "",
                "",
                IsEditMode: false));
        }
        return true;
    }

    public async Task StopAndProcessAsync()
    {
        byte[] wavBytes;
        double durationSec;
        float peak;
        bool isEdit = _activeSessionIsEdit;
        string? selectedText = _capturedSelection;
        var settings = _settings;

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
            if (settings.WhisperQuietBoost && pcm.Length > 0)
            {
                pcm = ApplyWhisperBoost(pcm, gain: 2.5f);
                peak = Math.Min(1.0f, peak * 2.5f);
            }
            wavBytes = BuildWav(pcm);
        }

        if (durationSec < 0.22 || peak < 0.003f)
        {
            _capturedSelection = null;
            _activeSessionIsEdit = false;
            Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Speak into any Windows app", "", ""));
            return;
        }

        _isProcessing = true;
        _activeCts?.Cancel();
        _activeCts = new CancellationTokenSource(TimeSpan.FromSeconds(22));
        var ct = _activeCts.Token;

        Publish(new FlowSnapshot(
            FlowPhase.Processing,
            isEdit ? "Flow Edit · Rewriting…" : "Flow · Polishing…",
            isEdit ? $"Applying spoken edit to selection in {_targetAppName}" : $"Transcribing {durationSec:0.0}s for {_targetAppName}",
            "",
            "",
            IsEditMode: isEdit));

        try
        {
            var (geminiKey, groqKey) = LoadApiKeys(settings);

            // 1. Transcribe spoken audio first (respecting Custom Dictionary + Local Whisper offline option!)
            var (ok, spokenText, badge, err) = await TranscribeAudioAsync(wavBytes, settings, geminiKey, groqKey, ct).ConfigureAwait(false);
            if (!ok)
            {
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Flow error", err ?? "Add Gemini/Groq key or install faster-whisper", "", ""), 3200);
                return;
            }

            if (string.IsNullOrWhiteSpace(spokenText))
            {
                Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "No speech detected", "", badge));
                return;
            }

            string finalText;
            string modeLabel;
            string instructionLog = "";

            if (isEdit && !string.IsNullOrWhiteSpace(selectedText))
            {
                // 2A. Opt-in Speech Text Editing: rewrite selected text according to spoken instruction!
                instructionLog = spokenText;
                var (editOk, editedText, editBadge, editErr) = await RewriteSelectedTextAsync(
                    selectedText, spokenText, settings, geminiKey, groqKey, ct).ConfigureAwait(false);
                if (!editOk || string.IsNullOrWhiteSpace(editedText))
                {
                    PublishTransient(new FlowSnapshot(FlowPhase.Error, "Edit error", editErr ?? "Could not rewrite selection", "", ""), 3000);
                    return;
                }
                finalText = ApplyPostRules(editedText, settings);
                badge = editBadge;
                modeLabel = "Edit";
            }
            else
            {
                // 2B. Check Voice Snippets (exact or near-exact trigger phrase match!)
                string? snippetHit = TryMatchSnippet(spokenText, settings.Snippets);
                if (snippetHit is not null)
                {
                    finalText = snippetHit;
                    modeLabel = "Snippet";
                }
                else
                {
                    // 2C. Optional LLM Tone / Translation / Swiss-German polish when needed beyond raw STT
                    bool needsLlmPass = NeedsLlmPostPass(settings, badge);
                    string polished = spokenText;
                    if (needsLlmPass)
                    {
                        var llmOut = await PolishDictationAsync(spokenText, settings, geminiKey, groqKey, ct).ConfigureAwait(false);
                        if (!string.IsNullOrWhiteSpace(llmOut)) polished = llmOut;
                    }
                    finalText = ApplyPostRules(polished, settings);
                    modeLabel = "Dictate";
                }
            }

            PasteTextIntoTarget(finalText, _targetHwnd, settings.PreserveClipboard);

            // Log to local Flow history (100% local JSON, zero telemetry)
            int words = finalText.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Length;
            FlowSettings.AppendHistory(new FlowHistoryItem
            {
                Timestamp = DateTime.Now,
                App = _targetAppName,
                Mode = modeLabel,
                Instruction = instructionLog,
                Text = finalText,
                Engine = badge,
                Words = words
            });
            HistoryUpdated?.Invoke();

            string preview = finalText.Length > 48 ? finalText[..48].TrimEnd() + "…" : finalText;
            string verb = modeLabel == "Edit" ? "Rewritten" : (modeLabel == "Snippet" ? "Snippet" : "Pasted");
            PublishTransient(new FlowSnapshot(FlowPhase.Pasted, $"{verb} · {_targetAppName}", preview, finalText, badge, isEdit), 2100);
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
            _capturedSelection = null;
            _activeSessionIsEdit = false;
        }
    }

    private static bool NeedsLlmPostPass(FlowSettings s, string sttBadge)
    {
        if (s.TranslateToEnglish) return true;
        if (!s.SmartCleanup) return false;
        if (sttBadge.StartsWith("Local Whisper", StringComparison.OrdinalIgnoreCase))
            return false; // Keep Local Whisper 100% offline & $0 unless user explicitly turns on TranslateToEnglish
        if (!string.Equals(s.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase) &&
            !string.Equals(s.ToneMode, "Verbatim", StringComparison.OrdinalIgnoreCase))
            return true;
        // Groq Whisper is raw STT -> always run Llama cleanup when SmartCleanup is on
        if (sttBadge.Contains("Groq", StringComparison.OrdinalIgnoreCase)) return true;
        // Gemini Transcribe 1 smart mode already handles disfluencies & punctuation natively;
        // only add a fast LLM polish pass if Swiss-German dialect conversion or custom tone is requested
        return s.SwissGermanToHighGerman;
    }

    private async Task<(bool Ok, string Text, string Badge, string? Error)> TranscribeAudioAsync(
        byte[] wavBytes, FlowSettings s, string geminiKey, string groqKey, CancellationToken ct)
    {
        string pref = (s.Provider ?? "Auto").ToLowerInvariant();
        string[] vocab = BuildVocabularyArray(s);
        string? lastErr = null;

        if (pref == "localwhisper")
        {
            var loc = await TryLocalFasterWhisperAsync(wavBytes, s, vocab, ct).ConfigureAwait(false);
            if (loc.Ok) return (true, loc.Text, $"Local Whisper ({s.LocalWhisperModel})", null);
            return (false, "", "", loc.Error);
        }

        if ((pref is "auto" or "gemini") && !string.IsNullOrWhiteSpace(geminiKey))
        {
            var r = await TryGeminiTranscribe1Async(wavBytes, geminiKey, vocab, s.SmartCleanup, ct).ConfigureAwait(false);
            if (r.Ok) return (true, r.Text, "Gemini Transcribe 1", null);
            lastErr = r.Error;
            if (pref == "gemini") return (false, "", "", lastErr);
        }

        if ((pref is "auto" or "groq") && !string.IsNullOrWhiteSpace(groqKey))
        {
            var r = await TryGroqWhisperAsync(wavBytes, groqKey, vocab, s.Language, ct).ConfigureAwait(false);
            if (r.Ok) return (true, r.Text, "Groq Whisper v3", null);
            lastErr = r.Error;
            if (pref == "groq") return (false, "", "", lastErr);
        }

        // Automatic 100% offline fallback to Local Whisper in Auto mode!
        if (pref == "auto")
        {
            var loc = await TryLocalFasterWhisperAsync(wavBytes, s, vocab, ct).ConfigureAwait(false);
            if (loc.Ok) return (true, loc.Text, $"Local Whisper ({s.LocalWhisperModel})", null);
            lastErr ??= loc.Error;
        }

        return (false, "", "", lastErr ?? "Add Gemini/Groq key in Flow Studio or install faster-whisper");
    }

    private async Task PrewarmLocalWorkerAsync()
    {
        await _localWorkerLock.WaitAsync().ConfigureAwait(false);
        try { await EnsureLocalWorkerStartedAsync(_settings.LocalWhisperModel, CancellationToken.None).ConfigureAwait(false); }
        catch { }
        finally { _localWorkerLock.Release(); }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryLocalFasterWhisperAsync(
        byte[] wavBytes, FlowSettings s, string[] vocab, CancellationToken ct)
    {
        await _localWorkerLock.WaitAsync(ct).ConfigureAwait(false);
        string tempWav = Path.Combine(Path.GetTempPath(), $"opalflow_{Guid.NewGuid():N}.wav");
        try
        {
            await File.WriteAllBytesAsync(tempWav, wavBytes, ct).ConfigureAwait(false);
            if (!await EnsureLocalWorkerStartedAsync(s.LocalWhisperModel, ct).ConfigureAwait(false))
                return (false, "", "Install faster-whisper (`pip install faster-whisper`) for offline mode");

            var reqJson = JsonSerializer.Serialize(new
            {
                wav_path = tempWav,
                vocab = string.Join(", ", vocab.Take(80))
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
            string cleaned = s.SmartCleanup ? ApplyLocalSmartCleanup(raw) : raw;
            return (true, cleaned, null);
        }
        catch (Exception ex) { return (false, "", $"Local Whisper: {ex.Message}"); }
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
            return true;

        StopLocalWorker();
        string? scriptPath = FindLocalWorkerScript();
        if (scriptPath is null) return false;

        try
        {
            _localWorker = Process.Start(new ProcessStartInfo
            {
                FileName = ResolvePythonExe(),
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

            string? readyLine = await _localWorker.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (string.IsNullOrWhiteSpace(readyLine)) { StopLocalWorker(); return false; }

            using var doc = JsonDocument.Parse(readyLine);
            if (doc.RootElement.TryGetProperty("status", out var st) && st.GetString() == "ready")
            {
                _localWorkerModel = modelSize;
                return true;
            }
            StopLocalWorker();
            return false;
        }
        catch { StopLocalWorker(); return false; }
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

    private async Task<(bool Ok, string Text, string? Error)> TryGeminiTranscribe1Async(
        byte[] wavBytes, string apiKey, string[] vocab, bool smartMode, CancellationToken ct)
    {
        try
        {
            object modeField = smartMode ? (object)"smart" : new { type = "verbatim" };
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
                    transcription_config = new
                    {
                        mode = modeField,
                        custom_vocabulary = vocab
                    }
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
            return (true, raw, null);
        }
        catch (Exception ex)
        {
            return (false, "", ex.Message);
        }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryGroqWhisperAsync(
        byte[] wavBytes, string groqKey, string[] vocab, string lang, CancellationToken ct)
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
            if (lang is "de" or "en" or "fr" or "it")
            {
                form.Add(new StringContent(lang), "language");
            }
            if (vocab.Length > 0)
            {
                string prompt = "Vocabulary: " + string.Join(", ", vocab.Take(50));
                if (prompt.Length > 750) prompt = prompt[..750];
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
            return (true, raw, null);
        }
        catch (Exception ex)
        {
            return (false, "", ex.Message);
        }
    }

    private async Task<string?> PolishDictationAsync(
        string rawText, FlowSettings s, string geminiKey, string groqKey, CancellationToken ct)
    {
        var sys = new StringBuilder();
        sys.AppendLine("You are an invisible real-time dictation editor — NEVER answer questions, NEVER add commentary.");
        sys.AppendLine("Return ONLY the finalized text to paste.");
        sys.AppendLine("- Remove filler words (um, uh, äh, ähm) and resolve self-corrections.");
        sys.AppendLine("- Fix punctuation, capitalization, and natural paragraph breaks.");
        if (s.TranslateToEnglish)
            sys.AppendLine("- Translate the dictation cleanly into natural, idiomatic English.");
        else if (s.SwissGermanToHighGerman)
            sys.AppendLine("- Convert Swiss German dialect naturally into fluent High German (keep English words/sentences in English).");
        if (s.SwissOrthographySs)
            sys.AppendLine("- Use Swiss German spelling ('ss' instead of 'ß').");

        string tone = s.ToneMode == "Auto" ? _targetStyleCategory : s.ToneMode.ToLowerInvariant();
        if (tone == "casual" || tone == "chat")
            sys.AppendLine($"- Target app: {_targetAppName} (casual, concise messaging style).");
        else if (tone == "professional" || tone == "document")
            sys.AppendLine($"- Target app: {_targetAppName} (clean, professional, well-structured style).");
        else if (tone == "coding")
            sys.AppendLine($"- Target app: {_targetAppName} (preserve code identifiers, flags, camelCase, and file paths verbatim).");

        if (s.Dictionary.Count > 0)
            sys.AppendLine("- Exact custom dictionary terms (preserve exact spelling): " + string.Join(", ", s.Dictionary.Take(120)));

        string userMsg = $"<DICTATION>\n{rawText}\n</DICTATION>";
        var (ok, outText, _, _) = await RunFastTextLlmAsync(sys.ToString(), userMsg, geminiKey, groqKey, s.Provider, ct).ConfigureAwait(false);
        return ok ? CleanWrapperTags(outText, rawText) : rawText;
    }

    private async Task<(bool Ok, string Text, string Badge, string? Error)> RewriteSelectedTextAsync(
        string selectedText, string spokenInstruction, FlowSettings s, string geminiKey, string groqKey, CancellationToken ct)
    {
        var sys = new StringBuilder();
        sys.AppendLine("You are an in-place text editor triggered by a user's voice command on highlighted text.");
        sys.AppendLine("Apply the user's spoken instruction strictly to <SELECTED_TEXT> and output ONLY the replacement text.");
        sys.AppendLine("Do NOT wrap in quotes, markdown fences, or explanations.");
        if (s.SwissOrthographySs)
            sys.AppendLine("- For German output, always use Swiss 'ss' instead of 'ß'.");
        if (s.Dictionary.Count > 0)
            sys.AppendLine("- Exact custom dictionary spelling: " + string.Join(", ", s.Dictionary.Take(120)));

        string userMsg = $"<SELECTED_TEXT>\n{selectedText}\n</SELECTED_TEXT>\n\n<VOICE_INSTRUCTION>\n{spokenInstruction}\n</VOICE_INSTRUCTION>";
        var (ok, outText, badge, err) = await RunFastTextLlmAsync(sys.ToString(), userMsg, geminiKey, groqKey, s.Provider, ct).ConfigureAwait(false);
        if (!ok) return (false, "", badge, err);
        return (true, CleanWrapperTags(outText, selectedText), badge, null);
    }

    private async Task<(bool Ok, string Text, string Badge, string? Error)> RunFastTextLlmAsync(
        string systemPrompt, string userPrompt, string geminiKey, string groqKey, string providerPref, CancellationToken ct)
    {
        string pref = (providerPref ?? "Auto").ToLowerInvariant();
        string? lastErr = null;

        if ((pref is "auto" or "gemini") && !string.IsNullOrWhiteSpace(geminiKey))
        {
            try
            {
                var payload = new
                {
                    system_instruction = new { parts = new[] { new { text = systemPrompt } } },
                    contents = new[] { new { role = "user", parts = new[] { new { text = userPrompt } } } },
                    generationConfig = new { temperature = 0.15, maxOutputTokens = 2048 }
                };
                using var req = new HttpRequestMessage(
                    HttpMethod.Post,
                    "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent")
                {
                    Content = new StringContent(JsonSerializer.Serialize(payload), Encoding.UTF8, "application/json")
                };
                req.Headers.Add("x-goog-api-key", geminiKey.Trim());
                using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
                string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
                if (resp.IsSuccessStatusCode)
                {
                    using var doc = JsonDocument.Parse(body);
                    string text = doc.RootElement
                        .GetProperty("candidates")[0]
                        .GetProperty("content")
                        .GetProperty("parts")[0]
                        .GetProperty("text")
                        .GetString() ?? "";
                    if (!string.IsNullOrWhiteSpace(text)) return (true, text.Trim(), "Gemini Flash", null);
                }
                else lastErr = $"Gemini Flash HTTP {(int)resp.StatusCode}";
            }
            catch (Exception ex) { lastErr = ex.Message; }
            if (pref == "gemini") return (false, "", "Gemini Flash", lastErr);
        }

        if (!string.IsNullOrWhiteSpace(groqKey))
        {
            try
            {
                var payload = new
                {
                    model = "llama-3.3-70b-versatile",
                    temperature = 0.15,
                    max_tokens = 2048,
                    messages = new object[]
                    {
                        new { role = "system", content = systemPrompt },
                        new { role = "user", content = userPrompt }
                    }
                };
                using var req = new HttpRequestMessage(HttpMethod.Post, "https://api.groq.com/openai/v1/chat/completions")
                {
                    Content = new StringContent(JsonSerializer.Serialize(payload), Encoding.UTF8, "application/json")
                };
                req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", groqKey.Trim());
                using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
                string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
                if (resp.IsSuccessStatusCode)
                {
                    using var doc = JsonDocument.Parse(body);
                    string text = doc.RootElement.GetProperty("choices")[0].GetProperty("message").GetProperty("content").GetString() ?? "";
                    if (!string.IsNullOrWhiteSpace(text)) return (true, text.Trim(), "Groq Llama 70B", null);
                }
                else lastErr = $"Groq LLM HTTP {(int)resp.StatusCode}";
            }
            catch (Exception ex) { lastErr = ex.Message; }
        }

        return (false, "", "", lastErr ?? "No LLM available");
    }

    private static string[] BuildVocabularyArray(FlowSettings s)
    {
        var list = new List<string>(s.Dictionary);
        foreach (var c in s.Corrections)
        {
            if (!string.IsNullOrWhiteSpace(c.Right)) list.Add(c.Right.Trim());
        }
        return list
            .Select(x => x.Trim())
            .Where(x => x.Length > 0 && x.Length <= 80)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Take(1000)
            .ToArray();
    }

    private static string? TryMatchSnippet(string spoken, List<FlowSnippet> snippets)
    {
        if (snippets.Count == 0 || string.IsNullOrWhiteSpace(spoken)) return null;
        string normSpoken = NormalizeTrigger(spoken);
        foreach (var sn in snippets)
        {
            if (string.IsNullOrWhiteSpace(sn.Trigger) || string.IsNullOrWhiteSpace(sn.Expansion)) continue;
            if (normSpoken.Equals(NormalizeTrigger(sn.Trigger), StringComparison.OrdinalIgnoreCase))
                return sn.Expansion;
        }
        return null;
    }

    private static string NormalizeTrigger(string s) =>
        Regex.Replace(s.Trim().ToLowerInvariant(), @"[\p{P}\s]+", " ").Trim();

    private static string ApplyPostRules(string text, FlowSettings s)
    {
        if (string.IsNullOrWhiteSpace(text)) return "";
        string res = text.Trim();

        // Apply user's explicit Wrong -> Right dictionary corrections (case-insensitive whole-phrase)
        foreach (var rule in s.Corrections)
        {
            if (string.IsNullOrWhiteSpace(rule.Wrong) || string.IsNullOrWhiteSpace(rule.Right)) continue;
            try
            {
                string pat = $@"\b{Regex.Escape(rule.Wrong.Trim())}\b";
                res = Regex.Replace(res, pat, rule.Right.Trim(), RegexOptions.IgnoreCase);
            }
            catch { }
        }

        // Voice paragraph / newline commands work across ALL engines!
        res = Regex.Replace(res, @"\s*(neuer absatz|new paragraph)\s*", "\n\n", RegexOptions.IgnoreCase);
        res = Regex.Replace(res, @"\s*(neue zeile|new line)\s*", "\n", RegexOptions.IgnoreCase);

        if (s.SwissOrthographySs)
        {
            res = res.Replace("ß", "ss").Replace("ẞ", "SS");
        }

        return res.Trim();
    }

    private static string CleanWrapperTags(string output, string fallback)
    {
        if (string.IsNullOrWhiteSpace(output)) return fallback;
        string s = output.Trim();
        s = Regex.Replace(s, @"^<(?:DICTATION|SELECTED_TEXT|RESULT)>\s*|\s*</(?:DICTATION|SELECTED_TEXT|RESULT)>$", "", RegexOptions.IgnoreCase).Trim();
        if (s.StartsWith("```") && s.EndsWith("```"))
        {
            int nl = s.IndexOf('\n');
            if (nl > 0 && s.Length > nl + 4) s = s[(nl + 1)..^3].Trim();
        }
        return s;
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
                    {
                        if (item.TryGetProperty("text", out var t) && t.ValueKind == JsonValueKind.String)
                            sb.Append(t.GetString());
                    }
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
        {
            if (lower.Contains(h)) return true;
        }
        return false;
    }

    private static (string GeminiKey, string GroqKey) LoadApiKeys(FlowSettings s)
    {
        string gemini = Environment.GetEnvironmentVariable("GEMINI_API_KEY") ?? "";
        string groq = !string.IsNullOrWhiteSpace(s.GroqApiKey) ? s.GroqApiKey.Trim() : (Environment.GetEnvironmentVariable("GROQ_API_KEY") ?? "");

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

    private void CaptureForegroundTarget()
    {
        _targetHwnd = NativeMethods.GetForegroundWindow();
        _targetProcess = "";
        _targetTitle = "";
        _targetAppName = "Desktop";
        _targetStyleCategory = "general";
        if (_targetHwnd == IntPtr.Zero) return;

        NativeMethods.GetWindowThreadProcessId(_targetHwnd, out uint pid);
        if (pid != 0)
        {
            try
            {
                using var p = Process.GetProcessById((int)pid);
                _targetProcess = (p.ProcessName ?? "").ToLowerInvariant();
            }
            catch { }
        }

        int len = GetWindowTextLength(_targetHwnd);
        if (len > 0)
        {
            var sb = new StringBuilder(len + 1);
            GetWindowText(_targetHwnd, sb, sb.Capacity);
            _targetTitle = sb.ToString();
        }

        _targetAppName = _targetProcess switch
        {
            "chrome" => "Chrome",
            "msedge" => "Edge",
            "brave" => "Brave",
            "firefox" => "Firefox",
            "code" => "VS Code",
            "antigravity" => "Antigravity",
            "cursor" => "Cursor",
            "whatsapp" => "WhatsApp",
            "discord" => "Discord",
            "slack" => "Slack",
            "teams" => "Teams",
            "onenote" => "OneNote",
            "winword" => "Word",
            "excel" => "Excel",
            "outlook" => "Outlook",
            "notion" => "Notion",
            "obsidian" => "Obsidian",
            "notepad" => "Notepad",
            "windowsterminal" => "Terminal",
            _ => string.IsNullOrWhiteSpace(_targetProcess) ? "App" : _targetProcess
        };

        string tl = _targetTitle.ToLowerInvariant();
        if (_targetProcess is "code" or "antigravity" or "cursor" or "windowsterminal" or "pwsh" or "powershell" or "devenv")
            _targetStyleCategory = "coding";
        else if (_targetProcess is "whatsapp" or "discord" or "telegram" or "slack" or "teams" ||
                 tl.Contains("whatsapp") || tl.Contains("discord") || tl.Contains("instagram"))
            _targetStyleCategory = "chat";
        else if (_targetProcess is "winword" or "onenote" or "outlook" or "notion" or "obsidian" ||
                 tl.Contains("gmail") || tl.Contains("docs") || tl.Contains("mail"))
            _targetStyleCategory = "document";
    }

    /// <summary>
    /// Safely probes whether text is highlighted in the active window using a sentinel clipboard check,
    /// ALWAYS restoring the user's previous clipboard text afterward.
    /// </summary>
    private static string? TryCaptureSelectedTextFromTarget(IntPtr targetHwnd)
    {
        string? prevText = null;
        bool hadPrev = false;
        string sentinel = $"__OPAL_SEL_{Guid.NewGuid():N}__";

        try
        {
            Application.Current?.Dispatcher.Invoke(() =>
            {
                if (Clipboard.ContainsText())
                {
                    prevText = Clipboard.GetText();
                    hadPrev = true;
                }
                Clipboard.SetDataObject(sentinel, copy: true);
            });

            if (NativeMethods.GetForegroundWindow() != targetHwnd)
            {
                SetForegroundWindow(targetHwnd);
                Thread.Sleep(20);
            }

            SendCtrlKey(VK_C);
            Thread.Sleep(75);

            string? copied = null;
            Application.Current?.Dispatcher.Invoke(() =>
            {
                if (Clipboard.ContainsText()) copied = Clipboard.GetText();
                if (hadPrev && prevText is not null) Clipboard.SetDataObject(prevText, copy: true);
                else Clipboard.Clear();
            });

            if (string.IsNullOrWhiteSpace(copied) || copied == sentinel) return null;
            return copied.Length > 8000 ? copied[..8000] : copied;
        }
        catch
        {
            try
            {
                if (hadPrev && prevText is not null)
                    Application.Current?.Dispatcher.Invoke(() => Clipboard.SetDataObject(prevText, copy: true));
            }
            catch { }
            return null;
        }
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
            SendCtrlKey(VK_V);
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
        else
        {
            SendUnicodeText(text);
        }
    }

    private static void SendCtrlKey(ushort vk)
    {
        var down = new[] { MakeKey(VK_CONTROL, false), MakeKey(vk, false) };
        SendInput((uint)down.Length, down, Marshal.SizeOf<INPUT>());
        Thread.Sleep(16);
        var up = new[] { MakeKey(vk, true), MakeKey(VK_CONTROL, true) };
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

    private static byte[] ApplyWhisperBoost(byte[] pcm, float gain)
    {
        var boosted = new byte[pcm.Length];
        for (int i = 0; i + 1 < pcm.Length; i += 2)
        {
            float s = BitConverter.ToInt16(pcm, i) / 32768f;
            float y = MathF.Tanh(s * gain);
            short outSample = (short)Math.Clamp((int)MathF.Round(y * 32767f), -32768, 32767);
            boosted[i] = (byte)(outSample & 0xFF);
            boosted[i + 1] = (byte)((outSample >> 8) & 0xFF);
        }
        return boosted;
    }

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
            float sens = _settings.WhisperQuietBoost ? 19.0f : 11.5f;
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
                bars[b] = Math.Clamp((float)Math.Pow(Math.Min(1f, rms * sens), 0.62) * BellWeights[b], 0f, 1f);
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

    private static int ResolveMicId(int requestedId)
    {
        int count = waveInGetNumDevs();
        if (requestedId >= 0 && requestedId < count) return requestedId;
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
            {
                for (int i = 0; i < _headerPins.Length; i++)
                {
                    if (_headerPins[i].IsAllocated)
                    {
                        try { waveInUnprepareHeader(handle, _headerPins[i].AddrOfPinnedObject(), (uint)Marshal.SizeOf<WAVEHDR>()); } catch { }
                        _headerPins[i].Free();
                    }
                }
            }
            if (_bufferPins is not null)
            {
                for (int i = 0; i < _bufferPins.Length; i++)
                {
                    if (_bufferPins[i].IsAllocated) _bufferPins[i].Free();
                }
            }
            try { waveInClose(handle); } catch { }
        }
        _headerPins = null;
        _bufferPins = null;
        _headers = null;
        _buffers = null;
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
                {
                    Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Ctrl+Shift+D · Speak into any Windows app", snap.LastTranscript, snap.EngineBadge));
                }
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

    [StructLayout(LayoutKind.Sequential)] private struct WAVEFORMATEX { public ushort wFormatTag; public short nChannels; public int nSamplesPerSec; public int nAvgBytesPerSec; public short nBlockAlign; public short wBitsPerSample; public short cbSize; }
    [StructLayout(LayoutKind.Sequential)] private struct WAVEHDR { public IntPtr lpData; public uint dwBufferLength; public uint dwBytesRecorded; public IntPtr dwUser; public uint dwFlags; public uint dwLoops; public IntPtr lpNext; public IntPtr reserved; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct WAVEINCAPS { public ushort wMid; public ushort wPid; public uint vDriverVersion; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string szPname; public uint dwFormats; public ushort wChannels; public ushort wReserved1; }
    [StructLayout(LayoutKind.Sequential)] private struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Explicit)] private struct INPUTUNION { [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public MOUSEINPUT mi; }
    [StructLayout(LayoutKind.Sequential)] private struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] private struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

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
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextLength(IntPtr hWnd);
}
