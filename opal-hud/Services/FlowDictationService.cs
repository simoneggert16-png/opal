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

public sealed record FlowSnapshot(
    FlowPhase Phase,
    string StatusText,
    string DetailText,
    string LastTranscript,
    string EngineBadge);

/// <summary>
/// Built-in Opal Flow Dictation (inspired by Simon's MX Voice Flow):
/// System-wide speech-to-text dictation that types cleanly into ANY Windows app.
/// - Primary engine: Google Gemini Transcribe 1 (smart mode: removes filler words, resolves
///   self-corrections, adds crisp punctuation in one pass using the user's existing GEMINI_API_KEY).
/// - Optional ultra-fast fallback: Groq Cloud (whisper-large-v3-turbo + llama-3.3-70b-versatile).
/// - Captures audio with zero-dependency Win32 winmm.dll and pastes atomically via Ctrl+V while
///   preserving & restoring the user's previous clipboard.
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

    private readonly object _lifecycleLock = new();
    private readonly object _streamLock = new();
    private readonly WaveInProc _callbackDelegate;
    private readonly HttpClient _http;
    private readonly float[] _liveBars = new float[7];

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
    private long _recordStartTick;
    private CancellationTokenSource? _activeCts;
    private CancellationTokenSource? _toastClearCts;

    private FlowSnapshot _snapshot = new(FlowPhase.Idle, "Flow ready", "Hold or tap Ctrl+Shift+D to dictate anywhere", "", "");

    public event Action<FlowSnapshot>? StateChanged;

    public FlowSnapshot Snapshot => _snapshot;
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
        _http = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(18) };

        // Pre-warm TLS/HTTP2 in background so first dictation starts with zero handshake lag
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

    public float[] GetLiveBarsCopy()
    {
        var copy = new float[7];
        lock (_streamLock)
        {
            Array.Copy(_liveBars, copy, 7);
        }
        return copy;
    }

    public void ToggleDictation()
    {
        if (_isRecording)
        {
            _ = StopAndTranscribeAsync();
        }
        else if (!_isProcessing)
        {
            StartRecording();
        }
    }

    /// <summary>
    /// Hybrid hold-or-tap trigger for mouse side button:
    /// Pressing starts immediately; holding &gt; 320 ms stops &amp; pastes on release,
    /// whereas a short tap (&lt;= 320 ms) stays in hands-free mode until the next tap.
    /// </summary>
    public void OnHybridButtonDown()
    {
        if (_isProcessing) return;
        if (_isRecording)
        {
            // Second tap stops hands-free recording
            _ = StopAndTranscribeAsync();
            return;
        }
        StartRecording();
    }

    public void OnHybridButtonUp()
    {
        if (!_isRecording) return;
        long heldMs = Environment.TickCount64 - _recordStartTick;
        if (heldMs >= 320)
        {
            _ = StopAndTranscribeAsync();
        }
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
            {
                res = waveInOpen(out _hWaveIn, -1, ref fmt, _callbackDelegate, IntPtr.Zero, CALLBACK_FUNCTION);
            }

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

        Publish(new FlowSnapshot(FlowPhase.Listening, $"Flow · {_targetAppName}", "Speak now — press Ctrl+Shift+D or release to paste", "", ""));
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
            Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Hold or tap Ctrl+Shift+D to dictate anywhere", "", ""));
            return;
        }

        _isProcessing = true;
        _activeCts?.Cancel();
        _activeCts = new CancellationTokenSource(TimeSpan.FromSeconds(18));
        var ct = _activeCts.Token;

        Publish(new FlowSnapshot(FlowPhase.Processing, "Flow · Polishing…", $"Transcribing {durationSec:0.0}s for {_targetAppName}", "", ""));

        try
        {
            var (geminiKey, groqKey, customVocab, swissSs) = LoadFlowCredentialsAndPrefs();
            string? text = null;
            string badge = "";
            string? error = null;

            if (!string.IsNullOrWhiteSpace(geminiKey))
            {
                var (ok, resText, err) = await TryGeminiTranscribe1Async(wavBytes, geminiKey, customVocab, swissSs, ct).ConfigureAwait(false);
                if (ok) { text = resText; badge = "Gemini Transcribe 1"; }
                else error = err;
            }

            if (text is null && !string.IsNullOrWhiteSpace(groqKey))
            {
                var (ok, resText, err) = await TryGroqWhisperAsync(wavBytes, groqKey, customVocab, swissSs, ct).ConfigureAwait(false);
                if (ok) { text = resText; badge = "Groq Whisper"; }
                else error ??= err;
            }

            if (text is null && string.IsNullOrWhiteSpace(geminiKey) && string.IsNullOrWhiteSpace(groqKey))
            {
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Add Gemini Key", "Open Opal Setup to enable Flow Dictation", "", ""), 3200);
                return;
            }

            if (text is null)
            {
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Flow error", error ?? "Transcription failed", "", ""), 3000);
                return;
            }

            if (string.IsNullOrWhiteSpace(text))
            {
                Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "No speech detected", "", badge));
                return;
            }

            PasteTextIntoTarget(text, _targetHwnd, preserveClipboard: true);
            string preview = text.Length > 48 ? text[..48].TrimEnd() + "…" : text;
            PublishTransient(new FlowSnapshot(FlowPhase.Pasted, $"Pasted · {_targetAppName}", preview, text, badge), 2000);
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

    private async Task<(bool Ok, string Text, string? Error)> TryGeminiTranscribe1Async(
        byte[] wavBytes, string apiKey, string[] vocab, bool swissSs, CancellationToken ct)
    {
        try
        {
            var payload = new
            {
                model = "gemini-transcribe-1",
                store = false,
                input = new object[]
                {
                    new
                    {
                        type = "audio",
                        data = Convert.ToBase64String(wavBytes),
                        mime_type = "audio/wav"
                    }
                },
                generation_config = new
                {
                    transcription_config = new
                    {
                        mode = "smart",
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
            if (!resp.IsSuccessStatusCode)
            {
                return (false, "", $"Gemini HTTP {(int)resp.StatusCode}");
            }

            string raw = ExtractInteractionsText(body);
            if (IsEmptyOrHallucination(raw)) return (true, "", null);
            return (true, FinalizeText(raw, swissSs), null);
        }
        catch (Exception ex)
        {
            return (false, "", ex.Message);
        }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryGroqWhisperAsync(
        byte[] wavBytes, string groqKey, string[] vocab, bool swissSs, CancellationToken ct)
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

            using var req = new HttpRequestMessage(HttpMethod.Post, "https://api.groq.com/openai/v1/audio/transcriptions")
            {
                Content = form
            };
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", groqKey.Trim());

            using var resp = await _http.SendAsync(req, ct).ConfigureAwait(false);
            string body = await resp.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            if (!resp.IsSuccessStatusCode) return (false, "", $"Groq HTTP {(int)resp.StatusCode}");

            using var doc = JsonDocument.Parse(body);
            string raw = doc.RootElement.TryGetProperty("text", out var tp) ? (tp.GetString() ?? "").Trim() : "";
            if (IsEmptyOrHallucination(raw)) return (true, "", null);

            string cleaned = Regex.Replace(raw, @"\b(ähm|äh|ühm|um+|uh+)\b[,\s]*", "", RegexOptions.IgnoreCase).Trim();
            return (true, FinalizeText(cleaned, swissSs), null);
        }
        catch (Exception ex)
        {
            return (false, "", ex.Message);
        }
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

    private static string FinalizeText(string text, bool swissSs)
    {
        string s = Regex.Replace(text.Trim(), @"\s{2,}", " ");
        if (swissSs) s = s.Replace("ß", "ss").Replace("ẞ", "SS");
        return s;
    }

    private static (string GeminiKey, string GroqKey, string[] Vocab, bool SwissSs) LoadFlowCredentialsAndPrefs()
    {
        string gemini = Environment.GetEnvironmentVariable("GEMINI_API_KEY") ?? "";
        string groq = Environment.GetEnvironmentVariable("GROQ_API_KEY") ?? "";
        var vocab = new List<string> { "Opal", "DeskDive", "Antigravity", "Claude Code", "Codex", "Windows 11" };
        bool swissSs = System.Globalization.CultureInfo.CurrentCulture.Name.Equals("de-CH", StringComparison.OrdinalIgnoreCase);

        // 1. Read DeskDive / Opal shared env file (~/.config/deskdive/env)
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

        // 2. Read optional user Flow preferences (%LOCALAPPDATA%\Opal\flow_settings.json)
        try
        {
            string prefs = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "flow_settings.json");
            if (File.Exists(prefs))
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(prefs));
                var r = doc.RootElement;
                if (r.TryGetProperty("groq_api_key", out var gk) && !string.IsNullOrWhiteSpace(gk.GetString())) groq = gk.GetString()!;
                if (r.TryGetProperty("swiss_ss", out var sw) && sw.ValueKind is JsonValueKind.True or JsonValueKind.False) swissSs = sw.GetBoolean();
                if (r.TryGetProperty("custom_vocabulary", out var cv) && cv.ValueKind == JsonValueKind.String)
                {
                    vocab.AddRange(cv.GetString()!.Split(new[] { ',', ';', '\n' }, StringSplitOptions.RemoveEmptyEntries).Select(x => x.Trim()));
                }
            }
        }
        catch { }

        return (gemini, groq, vocab.Distinct(StringComparer.OrdinalIgnoreCase).Take(200).ToArray(), swissSs);
    }

    private void CaptureForegroundTarget()
    {
        _targetHwnd = NativeMethods.GetForegroundWindow();
        _targetAppName = "Desktop";
        if (_targetHwnd == IntPtr.Zero) return;
        NativeMethods.GetWindowThreadProcessId(_targetHwnd, out uint pid);
        if (pid == 0) return;
        try
        {
            using var p = Process.GetProcessById((int)pid);
            string n = (p.ProcessName ?? "").ToLowerInvariant();
            _targetAppName = n switch
            {
                "chrome" => "Chrome",
                "msedge" => "Edge",
                "brave" => "Brave",
                "firefox" => "Firefox",
                "code" => "VS Code",
                "antigravity" => "Antigravity",
                "whatsapp" => "WhatsApp",
                "discord" => "Discord",
                "slack" => "Slack",
                "onenote" => "OneNote",
                "winword" => "Word",
                "excel" => "Excel",
                "outlook" => "Outlook",
                "notion" => "Notion",
                "obsidian" => "Obsidian",
                "notepad" => "Notepad",
                "windowsterminal" => "Terminal",
                _ => string.IsNullOrWhiteSpace(p.ProcessName) ? "App" : p.ProcessName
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
        else
        {
            SendUnicodeText(text);
        }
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
        u = new INPUTUNION
        {
            ki = new KEYBDINPUT { wVk = vk, dwFlags = keyUp ? KEYEVENTF_KEYUP : 0 }
        }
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
                    Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Hold or tap Ctrl+Shift+D to dictate anywhere", snap.LastTranscript, snap.EngineBadge));
                }
            }
            catch (OperationCanceledException) { }
        });
    }

    public void Dispose()
    {
        Cancel();
        _toastClearCts?.Cancel();
        _activeCts?.Dispose();
        _http.Dispose();
    }

    private delegate void WaveInProc(IntPtr hwi, uint uMsg, IntPtr dwInstance, IntPtr dwParam1, IntPtr dwParam2);

    [StructLayout(LayoutKind.Sequential)]
    private struct WAVEFORMATEX
    {
        public ushort wFormatTag;
        public short nChannels;
        public int nSamplesPerSec;
        public int nAvgBytesPerSec;
        public short nBlockAlign;
        public short wBitsPerSample;
        public short cbSize;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WAVEHDR
    {
        public IntPtr lpData;
        public uint dwBufferLength;
        public uint dwBytesRecorded;
        public IntPtr dwUser;
        public uint dwFlags;
        public uint dwLoops;
        public IntPtr lpNext;
        public IntPtr reserved;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct WAVEINCAPS
    {
        public ushort wMid;
        public ushort wPid;
        public uint vDriverVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string szPname;
        public uint dwFormats;
        public ushort wChannels;
        public ushort wReserved1;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT { public uint type; public INPUTUNION u; }

    [StructLayout(LayoutKind.Explicit)]
    private struct INPUTUNION
    {
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public MOUSEINPUT mi;
    }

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
