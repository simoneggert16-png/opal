using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Media.Imaging;
using Application = System.Windows.Application;
using Clipboard = System.Windows.Clipboard;
using DataFormats = System.Windows.DataFormats;
using DataObject = System.Windows.DataObject;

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
/// - WinMM CALLBACK_EVENT + AutoResetEvent + dedicated capture pump thread (zero callback deadlock, zero clipped endings)
/// - Custom Dictionary (Wörterbibliothek) + exact Wrong-&gt;Right auto-corrections
/// - Voice Snippets (short spoken triggers -&gt; full reusable text blocks)
/// - Opt-in Speech Text Editing (skipping terminal SIGINT hazards &amp; preserving all clipboard formats)
/// - Smart AI Cleanup vs. exact Verbatim mode, App-Aware Tone, Swiss-German -&gt; High German,
///   Swiss 'ss', Auto-Translate to English, Whisper quiet-voice boost, and Local History log.
/// - Primary: Gemini Transcribe 1 + Gemini Flash, Optional: Groq Cloud, or 100% Offline Local Whisper (faster-whisper).
/// </summary>
public sealed class FlowDictationService : IDisposable
{
    private const int SampleRate = 16000;
    private const short BitsPerSample = 16;
    private const short Channels = 1;
    private const int BufferMs = 40;
    private const int BufferCount = 6;
    private const int MaxPcmBytes = SampleRate * 2 * 600; // 10 minutes (~19.2 MB)
    private const int CALLBACK_EVENT = 0x00050000;
    private const uint WHDR_DONE = 0x00000001;
    private const uint INPUT_KEYBOARD = 1;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const uint KEYEVENTF_UNICODE = 0x0004;
    private const ushort VK_RETURN = 0x0D;
    private const ushort VK_SHIFT = 0x10;
    private const ushort VK_CONTROL = 0x11;
    private const ushort VK_MENU = 0x12;
    private const ushort VK_LWIN = 0x5B;
    private const ushort VK_RWIN = 0x5C;
    private const ushort VK_LSHIFT = 0xA0;
    private const ushort VK_RSHIFT = 0xA1;
    private const ushort VK_LMENU = 0xA4;
    private const ushort VK_RMENU = 0xA5;
    private const ushort VK_C = 0x43;
    private const ushort VK_V = 0x56;
    private const int JobObjectExtendedLimitInformation = 9;
    private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;

    private static readonly IntPtr DeskDiveMarker = new(0x4444_5645);
    private static readonly float[] BellWeights = { 0.45f, 0.72f, 0.94f, 1.00f, 0.94f, 0.72f, 0.45f };

    private static readonly HashSet<string> AllowedWhisperModels = new(StringComparer.OrdinalIgnoreCase)
    {
        "tiny", "base", "small", "medium", "large-v3", "large-v3-turbo"
    };

    private static readonly HashSet<string> ExactHallucinations = new(StringComparer.OrdinalIgnoreCase)
    {
        "untertitel der amara.org-community",
        "untertitel der amara.org",
        "untertitel von",
        "vielen dank fürs zuschauen",
        "danke fürs zuschauen",
        "thank you for watching",
        "thanks for watching",
        "subtitles by",
        "subtitles by the amara.org community",
        "amara.org"
    };

    private static readonly object PythonCacheLock = new();
    private static string? _cachedPythonExe;

    private readonly object _lifecycleLock = new();
    private readonly object _streamLock = new();
    private readonly object _stderrLock = new();
    private readonly SemaphoreSlim _localWorkerLock = new(1, 1);
    private readonly CancellationTokenSource _disposeCts = new();
    private readonly HttpClient _http;
    private readonly float[] _liveBars = new float[7];
    private readonly Queue<string> _workerStderrLines = new(40);

    private FlowSettings _settings = FlowSettings.Load();
    private volatile string _flowHotkeyLabel = LoadInitialFlowHotkeyLabel();
    private Process? _localWorker;
    private IntPtr _localWorkerJob = IntPtr.Zero;
    private string _localWorkerModel = "";
    private string _lastWorkerStartupError = "";
    private long _localReqSeq;

    // WinMM CALLBACK_EVENT state (protected by _lifecycleLock for setup/teardown, _streamLock for PCM)
    private IntPtr _hWaveIn = IntPtr.Zero;
    private AutoResetEvent? _waveEvent;
    private Thread? _captureThread;
    private volatile bool _pumpStopRequested;
    private volatile bool _pumpResetDone;
    private volatile bool _pumpAcceptData;
    private WAVEHDR[]? _headers;
    private GCHandle[]? _headerPins;
    private bool[]? _headerPrepared;
    private byte[][]? _buffers;
    private GCHandle[]? _bufferPins;
    private MemoryStream? _pcmStream;

    private volatile bool _isRecording;
    private volatile bool _isProcessing;
    private long _sessionId;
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
    private CancellationTokenSource? _clipRestoreCts;
    private ClipboardSnapshot? _pendingRestoreSnapshot;
    private string? _lastPastedText;
    private Task? _selectionProbeTask;
    private int _disposed;

    private FlowSnapshot _snapshot;

    public event Action<FlowSnapshot>? StateChanged;
    public event Action? HistoryUpdated;

    public FlowSnapshot Snapshot => _snapshot;
    public FlowSettings Settings => _settings;
    public bool IsActive => _isRecording || _isProcessing;
    public bool IsRecording => _isRecording;

    private static string TempWavDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "Opal",
        "tmp");

    private static string LoadInitialFlowHotkeyLabel()
    {
        try
        {
            string hk = OpalInputBindings.Load().ToggleFlowHotkey;
            return string.IsNullOrWhiteSpace(hk) ? "Ctrl+Shift+D" : hk.Trim();
        }
        catch
        {
            return "Ctrl+Shift+D";
        }
    }

    public void SetHotkeyLabel(string? hotkeyLabel)
    {
        string next = string.IsNullOrWhiteSpace(hotkeyLabel) ? "Ctrl+Shift+D" : hotkeyLabel.Trim();
        _flowHotkeyLabel = next;
        if (!_isRecording && !_isProcessing && _snapshot.Phase == FlowPhase.Idle)
        {
            Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", $"{next} · Speak into any Windows app", _snapshot.LastTranscript, _snapshot.EngineBadge));
        }
    }

    private string ReadyDetailText() => $"{_flowHotkeyLabel} · Speak into any Windows app";

    public FlowDictationService()
    {
        _snapshot = new(FlowPhase.Idle, "Flow ready", ReadyDetailText(), "", "");

        var handler = new SocketsHttpHandler
        {
            PooledConnectionLifetime = TimeSpan.FromMinutes(10),
            PooledConnectionIdleTimeout = TimeSpan.FromMinutes(5),
            EnableMultipleHttp2Connections = true
        };
        _http = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(22) };

        _ = Task.Run(PurgeStaleTempWavs);

        if (string.Equals(_settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase))
        {
            _ = Task.Run(() => PrewarmLocalWorkerAsync(_disposeCts.Token));
        }
        else
        {
            _ = Task.Run(async () =>
            {
                try
                {
                    using var req = new HttpRequestMessage(HttpMethod.Head, "https://generativelanguage.googleapis.com/");
                    await _http.SendAsync(req, _disposeCts.Token).ConfigureAwait(false);
                }
                catch { }
            });
        }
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
        if (string.Equals(_settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase) && Volatile.Read(ref _disposed) == 0)
            _ = Task.Run(() => PrewarmLocalWorkerAsync(_disposeCts.Token));
    }

    public void UpdateSettings(Action<FlowSettings> mutate)
    {
        mutate(_settings);
        _settings.Save();
        if (string.Equals(_settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase) && Volatile.Read(ref _disposed) == 0)
            _ = Task.Run(() => PrewarmLocalWorkerAsync(_disposeCts.Token));
    }

    public void SetVoiceEditEnabled(bool enabled)
    {
        _settings.VoiceEditEnabled = enabled;
        try { _settings.Save(); } catch { }
    }

    public static List<FlowMicDevice> GetInputDevices()
    {
        var list = new List<FlowMicDevice> { new(-1, "Auto (Windows Default Microphone)") };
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
        FillLiveBars(copy);
        return copy;
    }

    public void FillLiveBars(float[] dest)
    {
        if (dest is null || dest.Length == 0) return;
        int len = Math.Min(dest.Length, _liveBars.Length);
        lock (_streamLock) { Array.Copy(_liveBars, dest, len); }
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
        if (Environment.TickCount64 - Volatile.Read(ref _recordStartTick) >= 320) _ = StopAndProcessAsync();
    }

    public void Cancel()
    {
        CancelAndDisposeCts(ref _activeCts);
        lock (_lifecycleLock)
        {
            Interlocked.Increment(ref _sessionId);
            if (_isRecording || _hWaveIn != IntPtr.Zero)
            {
                _isRecording = false;
                CloseWaveDeviceUnlocked(collectFinalPartial: false);
                lock (_streamLock)
                {
                    _pcmStream?.Dispose();
                    _pcmStream = null;
                    Array.Clear(_liveBars, 0, _liveBars.Length);
                }
            }
            _isProcessing = false;
            _capturedSelection = null;
            _activeSessionIsEdit = false;
        }
        Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Dictation cancelled", "", ""));
    }

    public bool StartRecording()
    {
        if (Volatile.Read(ref _disposed) != 0) return false;
        CancelAndDisposeCts(ref _toastClearCts);

        FlowSettings settings = _settings;
        long sessionId;
        IntPtr targetHwnd;
        string targetProc;
        string targetAppName;

        lock (_lifecycleLock)
        {
            if (_isRecording || _isProcessing || Volatile.Read(ref _disposed) != 0) return false;

            CaptureForegroundTarget();
            targetHwnd = _targetHwnd;
            targetProc = _targetProcess;
            targetAppName = _targetAppName;
            _capturedSelection = null;
            _activeSessionIsEdit = false;

            lock (_streamLock)
            {
                _pcmStream?.Dispose();
                _pcmStream = new MemoryStream(SampleRate * 2 * 30);
                _maxPeak = 0f;
                Array.Clear(_liveBars, 0, _liveBars.Length);
            }

            // Start WinMM waveIn recording BEFORE any slow selection/disk probes so speech onset is never clipped!
            if (!OpenAndStartWaveDeviceUnlocked(settings, out string errTitle, out string errDetail))
            {
                PublishTransient(new FlowSnapshot(FlowPhase.Error, errTitle, errDetail, "", ""), 2400);
                return false;
            }

            sessionId = Interlocked.Increment(ref _sessionId);
            _isRecording = true;
            Volatile.Write(ref _recordStartTick, Environment.TickCount64);
        }

        // Opt-in Speech Text Editing: probe selected text AFTER audio capture has already started,
        // and NEVER send Ctrl+C into terminal apps (prevents killing running commands with SIGINT!).
        // Never block the WPF Dispatcher UI thread with Thread.Sleep/SendInput — run asynchronously
        // with sessionId cancellation guards before Ctrl+C.
        Publish(new FlowSnapshot(
            FlowPhase.Listening,
            $"Flow · {targetAppName}",
            $"Speak now — press {_flowHotkeyLabel} or release to paste",
            "",
            "",
            IsEditMode: false));

        if (settings.VoiceEditEnabled && targetHwnd != IntPtr.Zero && !IsTerminalProcess(targetProc))
        {
            bool isStillActive() => _isRecording && Volatile.Read(ref _sessionId) == sessionId;
            if (Application.Current?.Dispatcher.CheckAccess() == true)
            {
                var probeTask = Task.Run(() =>
                {
                    if (!isStillActive()) return;
                    string? sel = TryCaptureSelectedTextFromTarget(targetHwnd, isStillActive);
                    if (!string.IsNullOrWhiteSpace(sel) && isStillActive())
                    {
                        lock (_lifecycleLock)
                        {
                            if (_isRecording && Volatile.Read(ref _sessionId) == sessionId)
                            {
                                _capturedSelection = sel;
                                _activeSessionIsEdit = true;
                            }
                        }
                        if (isStillActive())
                        {
                            Publish(new FlowSnapshot(
                                FlowPhase.EditingListening,
                                $"Flow Edit · {targetAppName}",
                                $"Speak how to rewrite {sel.Length} selected chars (Esc to cancel)",
                                "",
                                "",
                                IsEditMode: true));
                        }
                    }
                });
                lock (_lifecycleLock) { _selectionProbeTask = probeTask; }
            }
            else
            {
                string? sel = TryCaptureSelectedTextFromTarget(targetHwnd, isStillActive);
                if (!string.IsNullOrWhiteSpace(sel) && isStillActive())
                {
                    lock (_lifecycleLock)
                    {
                        if (_isRecording && Volatile.Read(ref _sessionId) == sessionId)
                        {
                            _capturedSelection = sel;
                            _activeSessionIsEdit = true;
                        }
                    }
                    Publish(new FlowSnapshot(
                        FlowPhase.EditingListening,
                        $"Flow Edit · {targetAppName}",
                        $"Speak how to rewrite {sel.Length} selected chars (Esc to cancel)",
                        "",
                        "",
                        IsEditMode: true));
                }
            }
        }

        return Volatile.Read(ref _sessionId) == sessionId && _isRecording;
    }

    private bool OpenAndStartWaveDeviceUnlocked(FlowSettings settings, out string errTitle, out string errDetail)
    {
        errTitle = "No microphone";
        errDetail = "Check Windows audio input";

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

        var waveEvent = new AutoResetEvent(false);
        IntPtr eventHandle = waveEvent.SafeWaitHandle.DangerousGetHandle();
        int micId = ResolveMicId(settings.MicDeviceId, settings.MicDeviceName);

        int res = waveInOpen(out IntPtr hWaveIn, micId, ref fmt, eventHandle, IntPtr.Zero, CALLBACK_EVENT);
        if (res != 0 && micId != -1)
            res = waveInOpen(out hWaveIn, -1, ref fmt, eventHandle, IntPtr.Zero, CALLBACK_EVENT);

        if (res != 0 || hWaveIn == IntPtr.Zero)
        {
            waveEvent.Dispose();
            return false;
        }

        _hWaveIn = hWaveIn;
        _waveEvent = waveEvent;

        int bufBytes = (SampleRate * blockAlign * BufferMs) / 1000;
        uint hdrSize = (uint)Marshal.SizeOf<WAVEHDR>();
        _headers = new WAVEHDR[BufferCount];
        _headerPins = new GCHandle[BufferCount];
        _headerPrepared = new bool[BufferCount];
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

            int prepRes = waveInPrepareHeader(_hWaveIn, _headerPins[i].AddrOfPinnedObject(), hdrSize);
            if (prepRes != 0)
            {
                CloseWaveDeviceUnlocked(collectFinalPartial: false);
                errTitle = "Mic setup failed";
                errDetail = $"waveInPrepareHeader failed (code {prepRes})";
                return false;
            }
            _headerPrepared[i] = true;

            int addRes = waveInAddBuffer(_hWaveIn, _headerPins[i].AddrOfPinnedObject(), hdrSize);
            if (addRes != 0)
            {
                CloseWaveDeviceUnlocked(collectFinalPartial: false);
                errTitle = "Mic setup failed";
                errDetail = $"waveInAddBuffer failed (code {addRes})";
                return false;
            }
        }

        _pumpStopRequested = false;
        _pumpResetDone = false;
        _pumpAcceptData = true;

        IntPtr capturedHandle = _hWaveIn;
        var capturedEvent = _waveEvent;
        var capturedHeaderPins = _headerPins;
        var capturedBuffers = _buffers;
        bool quietBoost = settings.WhisperQuietBoost;

        _captureThread = new Thread(() => RunCapturePump(capturedHandle, capturedEvent, capturedHeaderPins, capturedBuffers, quietBoost))
        {
            Name = "OpalFlowAudioPump",
            IsBackground = true,
            Priority = ThreadPriority.AboveNormal
        };
        _captureThread.Start();

        int startRes = waveInStart(_hWaveIn);
        if (startRes != 0)
        {
            CloseWaveDeviceUnlocked(collectFinalPartial: false);
            errTitle = "Mic busy";
            errDetail = $"Could not start recording (code {startRes})";
            return false;
        }

        return true;
    }

    private void RunCapturePump(
        IntPtr hWaveIn,
        AutoResetEvent waveEvent,
        GCHandle[] headerPins,
        byte[][] buffers,
        bool quietBoost)
    {
        uint hdrSize = (uint)Marshal.SizeOf<WAVEHDR>();
        var drained = new bool[headerPins.Length];
        var bars = new float[7];
        float sens = quietBoost ? 19.0f : 11.5f;

        while (true)
        {
            bool resetDoneSnapshot = _pumpResetDone;
            if (!resetDoneSnapshot)
            {
                try { waveEvent.WaitOne(40); } catch { break; }
            }

            bool stopping = _pumpStopRequested;
            for (int i = 0; i < headerPins.Length; i++)
            {
                if (drained[i] || !headerPins[i].IsAllocated) continue;
                IntPtr hdrPtr = headerPins[i].AddrOfPinnedObject();
                var hdr = Marshal.PtrToStructure<WAVEHDR>(hdrPtr);
                if ((hdr.dwFlags & WHDR_DONE) == 0) continue;

                int recorded = (int)hdr.dwBytesRecorded;
                if (recorded > 0 && _pumpAcceptData && i < buffers.Length)
                {
                    ProcessAudioBuffer(buffers[i], Math.Min(recorded, buffers[i].Length), sens, bars);
                }

                if (!stopping && !_pumpStopRequested && _isRecording)
                {
                    int addRes = waveInAddBuffer(hWaveIn, hdrPtr, hdrSize);
                    if (addRes != 0)
                    {
                        drained[i] = true;
                    }
                }
                else
                {
                    drained[i] = true;
                }
            }

            if (resetDoneSnapshot)
                break;
        }
    }

    private void ProcessAudioBuffer(byte[] buf, int recorded, float sens, float[] bars)
    {
        float localPeak = 0f;
        int totalSamples = recorded / 2;
        if (totalSamples <= 0) return;

        int perBar = Math.Max(1, totalSamples / 7);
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
            if (_pcmStream is not null)
            {
                long remaining = MaxPcmBytes - _pcmStream.Length;
                if (remaining > 0)
                {
                    int toWrite = (int)Math.Min(recorded, remaining);
                    _pcmStream.Write(buf, 0, toWrite);
                }
                if (localPeak > _maxPeak) _maxPeak = localPeak;
                Array.Copy(bars, _liveBars, 7);
            }
        }
    }

    public async Task StopAndProcessAsync()
    {
        byte[] wavBytes;
        double durationSec;
        float peak;
        long sessionId;
        bool isEdit;
        string? selectedText;
        IntPtr targetHwnd;
        string targetAppName;
        string targetStyleCategory;
        FlowSettings settings;
        CancellationToken ct;

        lock (_lifecycleLock)
        {
            if (!_isRecording) return;

            sessionId = Volatile.Read(ref _sessionId);
            // Atomically transition Recording -> Processing under lock (eliminates double-tap race)
            _isRecording = false;
            _isProcessing = true;

            // If a selection probe is finishing on a background thread, wait briefly before snapshotting edit state.
            Task? probe = _selectionProbeTask;
            _selectionProbeTask = null;
            if (probe is not null && !probe.IsCompleted && Application.Current?.Dispatcher.CheckAccess() != true)
            {
                try { probe.Wait(220); } catch { }
            }

            isEdit = _activeSessionIsEdit;
            selectedText = _capturedSelection;
            targetHwnd = _targetHwnd;
            targetAppName = _targetAppName;
            targetStyleCategory = _targetStyleCategory;
            settings = _settings;

            // Drain final partial buffer on stop+reset BEFORE Join() so the user's last word is never clipped
            CloseWaveDeviceUnlocked(collectFinalPartial: true);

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
            if (durationSec < 0.22 || peak < 0.003f)
            {
                _isProcessing = false;
                _capturedSelection = null;
                _activeSessionIsEdit = false;

                if (durationSec >= 0.5 && peak < 0.003f)
                {
                    PublishTransient(new FlowSnapshot(FlowPhase.Error, "No mic audio", "Check microphone level or input device", "", ""), 2400);
                }
                else
                {
                    Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", ReadyDetailText(), "", ""));
                }
                return;
            }

            if (settings.WhisperQuietBoost && pcm.Length > 0)
            {
                pcm = ApplyWhisperBoost(pcm, gain: 2.5f);
                peak = Math.Min(1.0f, peak * 2.5f);
            }
            wavBytes = BuildWav(pcm);

            CancelAndDisposeCts(ref _activeCts);
            _activeCts = CancellationTokenSource.CreateLinkedTokenSource(_disposeCts.Token);
            bool isLocalWhisper = string.Equals(settings.Provider, "LocalWhisper", StringComparison.OrdinalIgnoreCase);
            _activeCts.CancelAfter(isLocalWhisper ? TimeSpan.FromSeconds(120) : TimeSpan.FromSeconds(22));
            ct = _activeCts.Token;
        }

        Publish(new FlowSnapshot(
            FlowPhase.Processing,
            isEdit ? "Flow Edit · Rewriting…" : "Flow · Polishing…",
            isEdit ? $"Applying spoken edit to selection in {targetAppName}" : $"Transcribing {durationSec:0.0}s for {targetAppName}",
            "",
            "",
            IsEditMode: isEdit));

        try
        {
            var (geminiKey, groqKey) = LoadApiKeys(settings);

            // 1. Transcribe spoken audio first (respecting Custom Dictionary + Verbatim + Local Whisper offline option!)
            var (ok, spokenText, badge, err) = await TranscribeAudioAsync(wavBytes, settings, geminiKey, groqKey, ct).ConfigureAwait(false);
            if (sessionId != Volatile.Read(ref _sessionId)) return;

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
                if (sessionId != Volatile.Read(ref _sessionId)) return;

                if (!editOk || string.IsNullOrWhiteSpace(editedText))
                {
                    PublishTransient(new FlowSnapshot(FlowPhase.Error, "Edit error", editErr ?? "Could not rewrite selection", "", ""), 3000);
                    return;
                }
                finalText = ApplyPostRules(editedText, settings, isEdit: true);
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
                        var llmOut = await PolishDictationAsync(spokenText, settings, targetAppName, targetStyleCategory, geminiKey, groqKey, ct).ConfigureAwait(false);
                        if (sessionId != Volatile.Read(ref _sessionId)) return;
                        if (!string.IsNullOrWhiteSpace(llmOut)) polished = llmOut;
                    }
                    finalText = ApplyPostRules(polished, settings, isEdit: false);
                    modeLabel = "Dictate";
                }
            }

            if (sessionId != Volatile.Read(ref _sessionId)) return;
            PasteTextIntoTarget(finalText, targetHwnd, settings.PreserveClipboard);

            // Log to local Flow history (100% local JSON, zero telemetry)
            int words = finalText.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Length;
            FlowSettings.AppendHistory(new FlowHistoryItem
            {
                Timestamp = DateTime.Now,
                App = targetAppName,
                Mode = modeLabel,
                Instruction = instructionLog,
                Text = finalText,
                Engine = badge,
                Words = words
            });
            HistoryUpdated?.Invoke();

            string preview = finalText.Length > 48 ? finalText[..48].TrimEnd() + "…" : finalText;
            string verb = modeLabel == "Edit" ? "Rewritten" : (modeLabel == "Snippet" ? "Snippet" : "Pasted");
            PublishTransient(new FlowSnapshot(FlowPhase.Pasted, $"{verb} · {targetAppName}", preview, finalText, badge, isEdit), 2100);
        }
        catch (OperationCanceledException)
        {
            if (sessionId == Volatile.Read(ref _sessionId))
                Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", "Cancelled", "", ""));
        }
        catch (Exception ex)
        {
            if (sessionId == Volatile.Read(ref _sessionId))
                PublishTransient(new FlowSnapshot(FlowPhase.Error, "Flow error", ex.Message, "", ""), 2800);
        }
        finally
        {
            lock (_lifecycleLock)
            {
                if (sessionId == Volatile.Read(ref _sessionId))
                {
                    _isProcessing = false;
                    _capturedSelection = null;
                    _activeSessionIsEdit = false;
                }
            }
        }
    }

    private static bool IsEffectiveSmartCleanup(FlowSettings s) =>
        s.SmartCleanup && !string.Equals(s.ToneMode, "Verbatim", StringComparison.OrdinalIgnoreCase);

    private static bool NeedsLlmPostPass(FlowSettings s, string sttBadge)
    {
        if (s.TranslateToEnglish) return true;
        if (!IsEffectiveSmartCleanup(s)) return false;
        if (sttBadge.StartsWith("Local Whisper", StringComparison.OrdinalIgnoreCase))
            return false; // Keep Local Whisper 100% offline & $0 unless user explicitly turns on TranslateToEnglish
        if (!string.Equals(s.ToneMode, "Auto", StringComparison.OrdinalIgnoreCase))
            return true;
        // Groq Whisper is raw STT -> always run Llama cleanup when SmartCleanup is on
        if (sttBadge.Contains("Groq", StringComparison.OrdinalIgnoreCase)) return true;
        return s.SwissGermanToHighGerman;
    }

    private async Task<(bool Ok, string Text, string Badge, string? Error)> TranscribeAudioAsync(
        byte[] wavBytes, FlowSettings s, string geminiKey, string groqKey, CancellationToken ct)
    {
        string pref = (s.Provider ?? "Auto").ToLowerInvariant();
        string[] vocab = BuildVocabularyArray(s);
        bool effectiveSmart = IsEffectiveSmartCleanup(s);
        string? lastErr = null;

        if (pref == "localwhisper")
        {
            var loc = await TryLocalFasterWhisperAsync(wavBytes, s, vocab, effectiveSmart, ct).ConfigureAwait(false);
            if (loc.Ok) return (true, loc.Text, $"Local Whisper ({SanitizeWhisperModel(s.LocalWhisperModel)})", null);
            return (false, "", "", loc.Error);
        }

        if ((pref is "auto" or "gemini") && !string.IsNullOrWhiteSpace(geminiKey))
        {
            var r = await TryGeminiTranscribe1Async(wavBytes, geminiKey, vocab, effectiveSmart, ct).ConfigureAwait(false);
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
            var loc = await TryLocalFasterWhisperAsync(wavBytes, s, vocab, effectiveSmart, ct).ConfigureAwait(false);
            if (loc.Ok) return (true, loc.Text, $"Local Whisper ({SanitizeWhisperModel(s.LocalWhisperModel)})", null);
            lastErr ??= loc.Error;
        }

        return (false, "", "", lastErr ?? "Add Gemini/Groq key in Flow Studio or install faster-whisper");
    }

    private static string SanitizeWhisperModel(string? model)
    {
        string m = (model ?? "small").Trim().ToLowerInvariant();
        return AllowedWhisperModels.Contains(m) ? m : "small";
    }

    private async Task PrewarmLocalWorkerAsync(CancellationToken ct)
    {
        if (ct.IsCancellationRequested || Volatile.Read(ref _disposed) != 0) return;
        bool acquired = false;
        try
        {
            await _localWorkerLock.WaitAsync(ct).ConfigureAwait(false);
            acquired = true;
            await EnsureLocalWorkerStartedAsync(_settings.LocalWhisperModel, ct).ConfigureAwait(false);
        }
        catch { }
        finally
        {
            if (acquired)
            {
                try { _localWorkerLock.Release(); } catch (ObjectDisposedException) { }
            }
        }
    }

    private async Task<(bool Ok, string Text, string? Error)> TryLocalFasterWhisperAsync(
        byte[] wavBytes, FlowSettings s, string[] vocab, bool effectiveSmart, CancellationToken ct)
    {
        await _localWorkerLock.WaitAsync(ct).ConfigureAwait(false);
        string? tempWav = null;
        try
        {
            if (!await EnsureLocalWorkerStartedAsync(s.LocalWhisperModel, ct).ConfigureAwait(false))
            {
                string detail = string.IsNullOrWhiteSpace(_lastWorkerStartupError)
                    ? "Install faster-whisper (`pip install faster-whisper`) for offline mode"
                    : _lastWorkerStartupError;
                return (false, "", detail);
            }

            if (!OpalSecurity.HardenUserDirectory(TempWavDir))
                Directory.CreateDirectory(TempWavDir);

            tempWav = Path.Combine(TempWavDir, $"opalflow_{Guid.NewGuid():N}.wav");
            await File.WriteAllBytesAsync(tempWav, wavBytes, ct).ConfigureAwait(false);
            OpalSecurity.HardenUserFile(tempWav);

            long reqId = Interlocked.Increment(ref _localReqSeq);
            string? langParam = NormalizeWhisperLanguage(s.Language);
            var reqJson = JsonSerializer.Serialize(new
            {
                id = reqId,
                wav_path = tempWav,
                vocab = string.Join(", ", vocab.Take(80)),
                language = langParam
            });

            await _localWorker!.StandardInput.WriteLineAsync(reqJson).ConfigureAwait(false);
            await _localWorker.StandardInput.FlushAsync(ct).ConfigureAwait(false);

            string? line = await _localWorker.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (string.IsNullOrWhiteSpace(line))
            {
                StopLocalWorker(waitForExitMs: 300);
                string stderr = GetRecentWorkerStderr();
                return (false, "", string.IsNullOrWhiteSpace(stderr) ? "Local Whisper worker returned no response" : $"Local Whisper: {stderr}");
            }

            using var doc = JsonDocument.Parse(line);
            var root = doc.RootElement;
            if (!root.TryGetProperty("id", out var idProp) || idProp.ValueKind != JsonValueKind.Number || !idProp.TryGetInt64(out long respId) || respId != reqId)
            {
                StopLocalWorker(waitForExitMs: 300);
                return (false, "", "Local Whisper response ID mismatch (worker restarted)");
            }

            if (root.TryGetProperty("error", out var errProp) && errProp.ValueKind == JsonValueKind.String)
                return (false, "", errProp.GetString() ?? "Local Whisper error");

            string raw = root.TryGetProperty("text", out var tProp) && tProp.ValueKind == JsonValueKind.String
                ? (tProp.GetString() ?? "").Trim()
                : "";
            if (IsEmptyOrHallucination(raw)) return (true, "", null);
            string cleaned = effectiveSmart ? ApplyLocalSmartCleanup(raw) : raw;
            return (true, cleaned, null);
        }
        catch (OperationCanceledException)
        {
            StopLocalWorker(waitForExitMs: 300);
            throw;
        }
        catch (Exception ex)
        {
            StopLocalWorker(waitForExitMs: 300);
            return (false, "", $"Local Whisper: {ex.Message}");
        }
        finally
        {
            if (tempWav is not null)
            {
                try { if (File.Exists(tempWav)) File.Delete(tempWav); } catch { }
            }
            try { _localWorkerLock.Release(); } catch (ObjectDisposedException) { }
        }
    }

    private static string? NormalizeWhisperLanguage(string? language)
    {
        if (string.IsNullOrWhiteSpace(language)) return null;
        string l = language.Trim();
        if (l.Equals("Auto", StringComparison.OrdinalIgnoreCase)) return null;
        if (l.Equals("de-CH", StringComparison.OrdinalIgnoreCase)) return "de";
        if (l is "de" or "en" or "fr" or "it") return l;
        return null;
    }

    private async Task<bool> EnsureLocalWorkerStartedAsync(string modelSize, CancellationToken ct)
    {
        string rawModel = (modelSize ?? "small").Trim().ToLowerInvariant();
        if (!AllowedWhisperModels.Contains(rawModel))
        {
            _lastWorkerStartupError = $"Invalid Whisper model '{modelSize}'";
            return false;
        }

        if (_localWorker is not null && !_localWorker.HasExited &&
            string.Equals(_localWorkerModel, rawModel, StringComparison.OrdinalIgnoreCase))
            return true;

        StopLocalWorker();
        _lastWorkerStartupError = "";
        ClearWorkerStderr();

        string? scriptPath = FindLocalWorkerScript();
        if (scriptPath is null)
        {
            _lastWorkerStartupError = "Local Whisper worker script (local_stt_worker.py) not found";
            return false;
        }

        string? pythonExe = ResolvePythonExe();
        if (pythonExe is null)
        {
            _lastWorkerStartupError = "Python 3 not found — install Python 3 & faster-whisper for offline mode";
            return false;
        }

        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = pythonExe,
                UseShellExecute = false,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true,
                StandardInputEncoding = new UTF8Encoding(false),
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            psi.Environment["PYTHONUTF8"] = "1";
            psi.Environment["PYTHONIOENCODING"] = "utf-8";
            psi.ArgumentList.Add(scriptPath);
            psi.ArgumentList.Add("--model");
            psi.ArgumentList.Add(rawModel);

            var proc = Process.Start(psi);
            if (proc is null || proc.HasExited)
            {
                _lastWorkerStartupError = "Failed to launch Python local Whisper worker";
                proc?.Dispose();
                return false;
            }

            _localWorker = proc;
            AttachProcessToKillOnCloseJob(proc);

            // Continuously drain stderr into a bounded ring buffer (prevents 4 KB pipe deadlock!)
            proc.ErrorDataReceived += (_, e) =>
            {
                if (e.Data is null) return;
                lock (_stderrLock)
                {
                    if (_workerStderrLines.Count >= 40) _workerStderrLines.Dequeue();
                    _workerStderrLines.Enqueue(e.Data);
                }
            };
            proc.BeginErrorReadLine();

            string? readyLine = await proc.StandardOutput.ReadLineAsync(ct).ConfigureAwait(false);
            if (string.IsNullOrWhiteSpace(readyLine))
            {
                string stderr = GetRecentWorkerStderr();
                _lastWorkerStartupError = string.IsNullOrWhiteSpace(stderr)
                    ? "Local Whisper worker exited before ready"
                    : stderr;
                StopLocalWorker();
                return false;
            }

            using var doc = JsonDocument.Parse(readyLine);
            var root = doc.RootElement;
            if (root.TryGetProperty("status", out var st) && st.ValueKind == JsonValueKind.String && st.GetString() == "ready")
            {
                _localWorkerModel = rawModel;
                return true;
            }

            if (root.TryGetProperty("error", out var errEl) && errEl.ValueKind == JsonValueKind.String)
                _lastWorkerStartupError = errEl.GetString() ?? "Local Whisper failed to load";
            else
                _lastWorkerStartupError = GetRecentWorkerStderr();

            StopLocalWorker();
            return false;
        }
        catch (Exception ex)
        {
            string stderr = GetRecentWorkerStderr();
            _lastWorkerStartupError = string.IsNullOrWhiteSpace(stderr) ? ex.Message : $"{ex.Message} ({stderr})";
            StopLocalWorker();
            return false;
        }
    }

    private void AttachProcessToKillOnCloseJob(Process proc)
    {
        try
        {
            if (_localWorkerJob == IntPtr.Zero)
            {
                IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
                if (job != IntPtr.Zero)
                {
                    var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    if (SetInformationJobObject(job, JobObjectExtendedLimitInformation, ref info, (uint)Marshal.SizeOf<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()))
                        _localWorkerJob = job;
                    else
                        CloseHandle(job);
                }
            }
            if (_localWorkerJob != IntPtr.Zero)
                AssignProcessToJobObject(_localWorkerJob, proc.Handle);
        }
        catch { }
    }

    private void ClearWorkerStderr()
    {
        lock (_stderrLock) { _workerStderrLines.Clear(); }
    }

    private string GetRecentWorkerStderr()
    {
        lock (_stderrLock)
        {
            if (_workerStderrLines.Count == 0) return string.Empty;
            string joined = string.Join(" | ", _workerStderrLines.TakeLast(3)).Trim();
            return joined.Length > 240 ? joined[..240] + "…" : joined;
        }
    }

    private void StopLocalWorker(int waitForExitMs = 0)
    {
        var proc = _localWorker;
        _localWorker = null;
        _localWorkerModel = "";
        if (proc is null) return;
        try
        {
            if (!proc.HasExited)
            {
                proc.Kill(entireProcessTree: true);
                if (waitForExitMs > 0)
                    proc.WaitForExit(waitForExitMs);
            }
        }
        catch { }
        finally
        {
            try { proc.Dispose(); } catch { }
        }
    }

    private static void PurgeStaleTempWavs()
    {
        try
        {
            if (!Directory.Exists(TempWavDir)) return;
            foreach (string file in Directory.EnumerateFiles(TempWavDir, "opalflow_*.wav"))
            {
                try { File.Delete(file); } catch { }
            }
        }
        catch { }
    }

    private static string? FindLocalWorkerScript()
    {
        string baseDir = AppContext.BaseDirectory;
        var candidates = new List<string>
        {
            Path.Combine(baseDir, "local_stt_worker.py"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Opal", "local_stt_worker.py")
        };

        // Check relative parent directories for dev builds (no hardcoded user/scratch paths)
        DirectoryInfo? dir = new DirectoryInfo(baseDir);
        for (int depth = 0; depth < 5 && dir is not null; depth++, dir = dir.Parent)
        {
            candidates.Add(Path.Combine(dir.FullName, "local_stt_worker.py"));
            candidates.Add(Path.Combine(dir.FullName, "opal-hud", "local_stt_worker.py"));
        }

        return candidates.FirstOrDefault(File.Exists);
    }

    private static bool IsValidPythonExe(string? path)
    {
        if (string.IsNullOrWhiteSpace(path)) return false;
        if (path.Contains(@"\Microsoft\WindowsApps\", StringComparison.OrdinalIgnoreCase)) return false;
        try
        {
            var fi = new FileInfo(path);
            return fi.Exists && fi.Length > 0;
        }
        catch
        {
            return false;
        }
    }

    private static string? ResolvePythonExe()
    {
        lock (PythonCacheLock)
        {
            if (_cachedPythonExe is not null && IsValidPythonExe(_cachedPythonExe))
                return _cachedPythonExe;

            string? found = FindPythonExeUncached();
            _cachedPythonExe = found;
            return found;
        }
    }

    private static string? FindPythonExeUncached()
    {
        string? opalPy = Environment.GetEnvironmentVariable("OPAL_PYTHON");
        if (IsValidPythonExe(opalPy)) return opalPy;

        string? venv = Environment.GetEnvironmentVariable("VIRTUAL_ENV");
        if (!string.IsNullOrWhiteSpace(venv))
        {
            string venvPy = Path.Combine(venv, "Scripts", "python.exe");
            if (IsValidPythonExe(venvPy)) return venvPy;
        }

        string? pathEnv = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrWhiteSpace(pathEnv))
        {
            foreach (string rawDir in pathEnv.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                string dir = rawDir.Trim().Trim('"');
                if (string.IsNullOrWhiteSpace(dir)) continue;
                string py = Path.Combine(dir, "python.exe");
                if (IsValidPythonExe(py)) return py;
                string py3 = Path.Combine(dir, "python3.exe");
                if (IsValidPythonExe(py3)) return py3;
            }
        }

        string[] roots =
        {
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Python"),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86)
        };
        foreach (string root in roots)
        {
            if (string.IsNullOrWhiteSpace(root) || !Directory.Exists(root)) continue;
            try
            {
                foreach (string pyDir in Directory.EnumerateDirectories(root, "Python3*").OrderByDescending(x => x, StringComparer.OrdinalIgnoreCase))
                {
                    string py = Path.Combine(pyDir, "python.exe");
                    if (IsValidPythonExe(py)) return py;
                }
            }
            catch { }
        }

        return null;
    }

    private static string ApplyLocalSmartCleanup(string raw)
    {
        // Note: intentionally exclude bare German preposition "um" (keep "uhm" and "umm+")!
        string s = Regex.Replace(raw, @"\b(ähm|äh|ühm|hm|uhm|umm+|uh+)\b[,\s]*", "", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"\s*\b(?:neuer absatz|new paragraph)\b\s*", "\n\n", RegexOptions.IgnoreCase);
        s = Regex.Replace(s, @"\s*\b(?:neue zeile|new line)\b\s*", "\n", RegexOptions.IgnoreCase);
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
            string? normLang = NormalizeWhisperLanguage(lang);
            if (normLang is not null)
            {
                form.Add(new StringContent(normLang), "language");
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
            string raw = doc.RootElement.TryGetProperty("text", out var tp) && tp.ValueKind == JsonValueKind.String
                ? (tp.GetString() ?? "").Trim()
                : "";
            if (IsEmptyOrHallucination(raw)) return (true, "", null);
            return (true, raw, null);
        }
        catch (Exception ex)
        {
            return (false, "", ex.Message);
        }
    }

    private async Task<string?> PolishDictationAsync(
        string rawText, FlowSettings s, string targetAppName, string targetStyleCategory,
        string geminiKey, string groqKey, CancellationToken ct)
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

        string tone = s.ToneMode == "Auto" ? targetStyleCategory : s.ToneMode.ToLowerInvariant();
        if (tone == "casual" || tone == "chat")
            sys.AppendLine($"- Target app: {targetAppName} (casual, concise messaging style).");
        else if (tone == "professional" || tone == "document")
            sys.AppendLine($"- Target app: {targetAppName} (clean, professional, well-structured style).");
        else if (tone == "coding")
            sys.AppendLine($"- Target app: {targetAppName} (preserve code identifiers, flags, camelCase, and file paths verbatim).");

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
                    string text = ExtractGeminiGenerateContentText(body);
                    if (!string.IsNullOrWhiteSpace(text)) return (true, text, "Gemini Flash", null);
                }
                else lastErr = $"Gemini Flash HTTP {(int)resp.StatusCode}";
            }
            catch (Exception ex) { lastErr = ex.Message; }
            if (pref == "gemini") return (false, "", "Gemini Flash", lastErr);
        }

        // Strict provider gating: NEVER leak to Groq when Provider == "LocalWhisper" or "Gemini"
        if ((pref is "auto" or "groq") && !string.IsNullOrWhiteSpace(groqKey))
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
                    string text = ExtractGroqChatText(body);
                    if (!string.IsNullOrWhiteSpace(text)) return (true, text, "Groq Llama 70B", null);
                }
                else lastErr = $"Groq LLM HTTP {(int)resp.StatusCode}";
            }
            catch (Exception ex) { lastErr = ex.Message; }
        }

        return (false, "", "", lastErr ?? (pref == "localwhisper" ? "Offline Local Whisper mode has no cloud LLM" : "No LLM available"));
    }

    private static string ExtractGeminiGenerateContentText(string body)
    {
        using var doc = JsonDocument.Parse(body);
        if (!doc.RootElement.TryGetProperty("candidates", out var cands) || cands.ValueKind != JsonValueKind.Array || cands.GetArrayLength() == 0)
            return "";
        var first = cands[0];
        if (!first.TryGetProperty("content", out var content) || content.ValueKind != JsonValueKind.Object)
            return "";
        if (!content.TryGetProperty("parts", out var parts) || parts.ValueKind != JsonValueKind.Array)
            return "";

        var sb = new StringBuilder();
        foreach (var part in parts.EnumerateArray())
        {
            if (part.ValueKind != JsonValueKind.Object) continue;
            if (part.TryGetProperty("thought", out var th) && th.ValueKind == JsonValueKind.True)
                continue;
            if (part.TryGetProperty("text", out var txt) && txt.ValueKind == JsonValueKind.String)
                sb.Append(txt.GetString());
        }
        return sb.ToString().Trim();
    }

    private static string ExtractGroqChatText(string body)
    {
        using var doc = JsonDocument.Parse(body);
        if (!doc.RootElement.TryGetProperty("choices", out var choices) || choices.ValueKind != JsonValueKind.Array || choices.GetArrayLength() == 0)
            return "";
        var first = choices[0];
        if (!first.TryGetProperty("message", out var msg) || msg.ValueKind != JsonValueKind.Object)
            return "";
        if (!msg.TryGetProperty("content", out var content) || content.ValueKind != JsonValueKind.String)
            return "";
        return (content.GetString() ?? "").Trim();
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

    private static string ApplyPostRules(string text, FlowSettings s, bool isEdit = false)
    {
        if (string.IsNullOrWhiteSpace(text)) return "";
        string res = text.Trim();

        // Apply user's explicit Wrong -> Right dictionary corrections using (?<!\w)/(?!\w) for symbols (C++, C#, .NET)
        // and MatchEvaluator to eliminate $1/$$/$& regex replacement injection!
        foreach (var rule in s.Corrections)
        {
            if (string.IsNullOrWhiteSpace(rule.Wrong) || string.IsNullOrWhiteSpace(rule.Right)) continue;
            try
            {
                string wrong = rule.Wrong.Trim();
                string right = rule.Right.Trim();
                string startAnchor = (char.IsLetterOrDigit(wrong[0]) || wrong[0] == '_') ? @"\b" : @"(?<!\w)";
                string endAnchor = (char.IsLetterOrDigit(wrong[^1]) || wrong[^1] == '_') ? @"\b" : @"(?!\w)";
                string pat = startAnchor + Regex.Escape(wrong) + endAnchor;
                res = Regex.Replace(res, pat, _ => right, RegexOptions.IgnoreCase);
            }
            catch { }
        }

        // Voice paragraph / newline commands (word-bound, skipped during Voice Edit so rewritten prose stays intact)
        if (!isEdit)
        {
            res = Regex.Replace(res, @"\s*\b(?:neuer absatz|new paragraph)\b\s*", "\n\n", RegexOptions.IgnoreCase);
            res = Regex.Replace(res, @"\s*\b(?:neue zeile|new line)\b\s*", "\n", RegexOptions.IgnoreCase);
        }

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
                if (!step.TryGetProperty("type", out var st) || st.ValueKind != JsonValueKind.String || st.GetString() != "model_output") continue;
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
        string stripped = text.Trim().Trim('.', '!', '?', ',', ' ', '"', '\'', '…', '«', '»').ToLowerInvariant();
        if (stripped.Length <= 1) return true;
        if (ExactHallucinations.Contains(stripped)) return true;
        if (stripped.Length <= 60 &&
            (stripped.StartsWith("untertitel von ", StringComparison.Ordinal) ||
             stripped.StartsWith("subtitles by ", StringComparison.Ordinal)))
            return true;
        return false;
    }

    private static (string GeminiKey, string GroqKey) LoadApiKeys(FlowSettings s)
    {
        string gemini = OpalSecurity.UnprotectSecret(Environment.GetEnvironmentVariable("GEMINI_API_KEY"));
        string groq = !string.IsNullOrWhiteSpace(s.GroqApiKey)
            ? OpalSecurity.UnprotectSecret(s.GroqApiKey)
            : OpalSecurity.UnprotectSecret(Environment.GetEnvironmentVariable("GROQ_API_KEY"));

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
                    string v = OpalSecurity.UnprotectSecret(line[(eq + 1)..].Trim().Trim('"').Trim('\''));
                    if (k.Equals("GEMINI_API_KEY", StringComparison.OrdinalIgnoreCase) && string.IsNullOrWhiteSpace(gemini)) gemini = v;
                    if (k.Equals("GROQ_API_KEY", StringComparison.OrdinalIgnoreCase) && string.IsNullOrWhiteSpace(groq)) groq = v;
                }
            }
        }
        catch { }

        return (gemini, groq);
    }

    private static bool IsTerminalProcess(string processName) =>
        processName is "windowsterminal" or "wt" or "cmd" or "conhost" or "pwsh" or "powershell"
            or "mintty" or "alacritty" or "wezterm-gui" or "kitty";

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

    private sealed class ClipboardSnapshot
    {
        public string? UnicodeText;
        public string? Text;
        public string? Html;
        public string? Rtf;
        public string[]? FileDrop;
        public BitmapSource? Bitmap;
        public byte[]? DibBytes;
        public bool HadAnyData;
        public bool HadNonTextData;

        public bool CanRestore =>
            UnicodeText is not null || Text is not null || Html is not null || Rtf is not null
            || FileDrop is not null || Bitmap is not null || DibBytes is not null;
    }

    private static bool TryOnClipboard(Action action)
    {
        for (int attempt = 0; attempt < 6; attempt++)
        {
            try
            {
                action();
                return true;
            }
            catch (COMException) when (attempt < 5)
            {
                Thread.Sleep(15);
            }
            catch (ExternalException) when (attempt < 5)
            {
                Thread.Sleep(15);
            }
            catch
            {
                return false;
            }
        }
        return false;
    }

    private static ClipboardSnapshot CaptureClipboardOnSta()
    {
        var snap = new ClipboardSnapshot();
        TryOnClipboard(() =>
        {
            var data = Clipboard.GetDataObject();
            if (data is null) return;
            var formats = data.GetFormats(autoConvert: false);
            snap.HadAnyData = formats is not null && formats.Length > 0;

            if (data.GetDataPresent(DataFormats.UnicodeText, false))
                snap.UnicodeText = data.GetData(DataFormats.UnicodeText, false) as string;
            if (data.GetDataPresent(DataFormats.Text, false))
                snap.Text = data.GetData(DataFormats.Text, false) as string;
            if (data.GetDataPresent(DataFormats.Html, false))
            {
                snap.Html = data.GetData(DataFormats.Html, false) as string;
                snap.HadNonTextData = true;
            }
            if (data.GetDataPresent(DataFormats.Rtf, false))
            {
                snap.Rtf = data.GetData(DataFormats.Rtf, false) as string;
                snap.HadNonTextData = true;
            }
            if (data.GetDataPresent(DataFormats.FileDrop, false))
            {
                snap.FileDrop = data.GetData(DataFormats.FileDrop, false) as string[];
                snap.HadNonTextData = true;
            }
            if (data.GetDataPresent(DataFormats.Bitmap, false))
            {
                if (data.GetData(DataFormats.Bitmap, false) is BitmapSource bs)
                {
                    snap.Bitmap = bs.IsFrozen ? bs : (BitmapSource)bs.GetAsFrozen();
                    snap.HadNonTextData = true;
                }
            }
            if (data.GetDataPresent(DataFormats.Dib, false))
            {
                if (data.GetData(DataFormats.Dib, false) is MemoryStream dibMs)
                {
                    snap.DibBytes = dibMs.ToArray();
                    snap.HadNonTextData = true;
                }
            }
            if (snap.HadAnyData && snap.UnicodeText is null && snap.Text is null)
                snap.HadNonTextData = true;
        });
        return snap;
    }

    private static bool SetPrivateClipboardTextOnSta(string text)
    {
        return TryOnClipboard(() =>
        {
            var dataObj = new DataObject();
            dataObj.SetData(DataFormats.UnicodeText, text);
            dataObj.SetData(DataFormats.Text, text);
            // Suppress Windows 11 Win+V Clipboard History & cloud sync pollution (DWORD 0)
            dataObj.SetData("CanIncludeInClipboardHistory", new MemoryStream(BitConverter.GetBytes(0)));
            dataObj.SetData("ExcludeClipboardContentFromMonitorProcessing", new MemoryStream(BitConverter.GetBytes(0)));
            Clipboard.SetDataObject(dataObj, copy: true);
        });
    }

    private static void RestoreClipboardOnSta(ClipboardSnapshot snap, string? expectedCurrentText = null)
    {
        TryOnClipboard(() =>
        {
            if (expectedCurrentText is not null)
            {
                if (!Clipboard.ContainsText() || !string.Equals(Clipboard.GetText(), expectedCurrentText, StringComparison.Ordinal))
                    return; // User or target app replaced clipboard — do not clobber it
            }

            if (snap.CanRestore)
            {
                var restoreObj = new DataObject();
                if (snap.UnicodeText is not null) restoreObj.SetData(DataFormats.UnicodeText, snap.UnicodeText);
                if (snap.Text is not null) restoreObj.SetData(DataFormats.Text, snap.Text);
                if (snap.Html is not null) restoreObj.SetData(DataFormats.Html, snap.Html);
                if (snap.Rtf is not null) restoreObj.SetData(DataFormats.Rtf, snap.Rtf);
                if (snap.FileDrop is not null) restoreObj.SetData(DataFormats.FileDrop, snap.FileDrop);
                if (snap.Bitmap is not null) restoreObj.SetData(DataFormats.Bitmap, snap.Bitmap);
                if (snap.DibBytes is not null) restoreObj.SetData(DataFormats.Dib, new MemoryStream(snap.DibBytes));
                restoreObj.SetData("CanIncludeInClipboardHistory", new MemoryStream(BitConverter.GetBytes(0)));
                restoreObj.SetData("ExcludeClipboardContentFromMonitorProcessing", new MemoryStream(BitConverter.GetBytes(0)));
                Clipboard.SetDataObject(restoreObj, copy: true);
            }
            else if (!snap.HadAnyData && !snap.HadNonTextData)
            {
                Clipboard.Clear();
            }
        });
    }

    /// <summary>
    /// Safely probes whether text is highlighted in the active window using a sentinel clipboard check,
    /// preserving ALL clipboard formats (HTML, RTF, FileDrop, Bitmap/DIB, text) and avoiding Win+V pollution.
    /// Checks <paramref name="isStillActive"/> before injecting Ctrl+C so cancelled sessions never copy unexpectedly.
    /// </summary>
    private static string? TryCaptureSelectedTextFromTarget(IntPtr targetHwnd, Func<bool> isStillActive)
    {
        if (!isStillActive()) return null;

        ClipboardSnapshot? backup = null;
        string sentinel = $"__OPAL_SEL_{Guid.NewGuid():N}__";

        try
        {
            var app = Application.Current;
            if (app is null) return null;

            bool sentinelOk = false;
            app.Dispatcher.Invoke(() =>
            {
                if (!isStillActive()) return;
                backup = CaptureClipboardOnSta();
                // Do not destroy uncapturable custom/non-text clipboard payloads during a speculative edit probe
                if (backup.HadAnyData && !backup.CanRestore)
                {
                    sentinelOk = false;
                    return;
                }
                sentinelOk = SetPrivateClipboardTextOnSta(sentinel);
            });
            if (!sentinelOk || !isStillActive())
            {
                if (backup is not null)
                    app.Dispatcher.Invoke(() => RestoreClipboardOnSta(backup));
                return null;
            }

            if (NativeMethods.GetForegroundWindow() != targetHwnd)
            {
                SetForegroundWindow(targetHwnd);
                Thread.Sleep(20);
            }

            if (!isStillActive())
            {
                if (backup is not null)
                    app.Dispatcher.Invoke(() => RestoreClipboardOnSta(backup));
                return null;
            }

            SendCtrlKey(VK_C);
            Thread.Sleep(75);

            string? copied = null;
            app.Dispatcher.Invoke(() =>
            {
                TryOnClipboard(() =>
                {
                    if (Clipboard.ContainsText()) copied = Clipboard.GetText();
                });
                if (backup is not null)
                    RestoreClipboardOnSta(backup);
            });

            if (!isStillActive() || string.IsNullOrWhiteSpace(copied) || copied == sentinel) return null;
            return copied.Length > 8000 ? copied[..8000] : copied;
        }
        catch
        {
            try
            {
                if (backup is not null)
                    Application.Current?.Dispatcher.Invoke(() => RestoreClipboardOnSta(backup));
            }
            catch { }
            return null;
        }
    }

    private void PasteTextIntoTarget(string text, IntPtr targetHwnd, bool preserveClipboard)
    {
        if (string.IsNullOrEmpty(text)) return;

        CancelAndDisposeCts(ref _clipRestoreCts);

        if (targetHwnd != IntPtr.Zero && NativeMethods.GetForegroundWindow() != targetHwnd)
        {
            SetForegroundWindow(targetHwnd);
            Thread.Sleep(35);
        }

        ClipboardSnapshot? backup = null;
        bool clipOk = false;

        try
        {
            Application.Current?.Dispatcher.Invoke(() =>
            {
                if (preserveClipboard)
                {
                    // On back-to-back dictations within the restore window, avoid backing up our own
                    // previously pasted dictation text as the user's "original clipboard".
                    string? prevPasted = _lastPastedText;
                    ClipboardSnapshot? pendingSnap = _pendingRestoreSnapshot;
                    bool clipMatchesPrevPaste = false;
                    if (pendingSnap is not null && prevPasted is not null)
                    {
                        TryOnClipboard(() =>
                        {
                            clipMatchesPrevPaste = Clipboard.ContainsText()
                                && string.Equals(Clipboard.GetText(), prevPasted, StringComparison.Ordinal);
                        });
                    }
                    backup = clipMatchesPrevPaste ? pendingSnap : CaptureClipboardOnSta();
                }
                clipOk = SetPrivateClipboardTextOnSta(text);
                if (clipOk)
                {
                    _lastPastedText = text;
                    _pendingRestoreSnapshot = preserveClipboard ? backup : null;
                }
            });
        }
        catch
        {
            clipOk = false;
        }

        if (clipOk)
        {
            Thread.Sleep(25);
            SendCtrlKey(VK_V);
            if (preserveClipboard && backup is not null && backup.CanRestore)
            {
                var saved = backup;
                var restoreCts = CancellationTokenSource.CreateLinkedTokenSource(_disposeCts.Token);
                _clipRestoreCts = restoreCts;
                var token = restoreCts.Token;

                _ = Task.Run(async () =>
                {
                    try
                    {
                        // Give Electron/Office apps 750ms to finish reading the clipboard before restoring.
                        await Task.Delay(750, token).ConfigureAwait(false);
                        if (token.IsCancellationRequested) return;
                        Application.Current?.Dispatcher.Invoke(() =>
                        {
                            RestoreClipboardOnSta(saved, expectedCurrentText: text);
                            if (ReferenceEquals(_pendingRestoreSnapshot, saved))
                            {
                                _pendingRestoreSnapshot = null;
                                _lastPastedText = null;
                            }
                        });
                    }
                    catch { }
                }, token);
            }
        }
        else
        {
            SendUnicodeText(text);
        }
    }

    private static void SendCtrlKey(ushort vk)
    {
        // Release any physically held Shift/Alt/Win modifiers so Ctrl+Shift+D never turns Ctrl+C into Ctrl+Shift+C (DevTools)!
        var preRelease = new List<INPUT>(8);
        ushort[] modsToRelease = { VK_LSHIFT, VK_RSHIFT, VK_SHIFT, VK_LMENU, VK_RMENU, VK_MENU, VK_LWIN, VK_RWIN };
        foreach (ushort mod in modsToRelease)
        {
            if ((GetAsyncKeyState(mod) & 0x8000) != 0)
                preRelease.Add(MakeKey(mod, keyUp: true));
        }
        if (preRelease.Count > 0)
        {
            SendInput((uint)preRelease.Count, preRelease.ToArray(), Marshal.SizeOf<INPUT>());
            Thread.Sleep(8);
        }

        var down = new[] { MakeKey(VK_CONTROL, false), MakeKey(vk, false) };
        SendInput((uint)down.Length, down, Marshal.SizeOf<INPUT>());
        Thread.Sleep(16);
        var up = new[] { MakeKey(vk, true), MakeKey(VK_CONTROL, true) };
        SendInput((uint)up.Length, up, Marshal.SizeOf<INPUT>());
    }

    private static bool SendUnicodeText(string text)
    {
        if (string.IsNullOrEmpty(text)) return true;
        const int MaxCharsPerChunk = 256;
        int cbInput = Marshal.SizeOf<INPUT>();
        int idx = 0;

        while (idx < text.Length)
        {
            int count = Math.Min(MaxCharsPerChunk, text.Length - idx);
            // Avoid splitting a UTF-16 surrogate pair across chunk boundaries.
            if (idx + count < text.Length && char.IsHighSurrogate(text[idx + count - 1]))
                count = Math.Max(1, count - 1);

            var inputs = new List<INPUT>(count * 2);
            for (int i = idx; i < idx + count; i++)
            {
                char ch = text[i];
                if (ch == '\r')
                {
                    if (i + 1 < text.Length && text[i + 1] == '\n') i++;
                    inputs.Add(MakeKey(VK_RETURN, false));
                    inputs.Add(MakeKey(VK_RETURN, true));
                    continue;
                }
                if (ch == '\n')
                {
                    inputs.Add(MakeKey(VK_RETURN, false));
                    inputs.Add(MakeKey(VK_RETURN, true));
                    continue;
                }
                inputs.Add(new INPUT
                {
                    type = INPUT_KEYBOARD,
                    u = new INPUTUNION { ki = new KEYBDINPUT { wScan = ch, dwFlags = KEYEVENTF_UNICODE, dwExtraInfo = DeskDiveMarker } }
                });
                inputs.Add(new INPUT
                {
                    type = INPUT_KEYBOARD,
                    u = new INPUTUNION { ki = new KEYBDINPUT { wScan = ch, dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, dwExtraInfo = DeskDiveMarker } }
                });
            }

            if (inputs.Count > 0)
            {
                uint sent = SendInput((uint)inputs.Count, inputs.ToArray(), cbInput);
                if (sent != (uint)inputs.Count)
                    return false;
            }
            idx += count;
        }
        return true;
    }

    private static INPUT MakeKey(ushort vk, bool keyUp) => new()
    {
        type = INPUT_KEYBOARD,
        u = new INPUTUNION
        {
            ki = new KEYBDINPUT
            {
                wVk = vk,
                dwFlags = keyUp ? KEYEVENTF_KEYUP : 0,
                dwExtraInfo = DeskDiveMarker
            }
        }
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

    private static int ResolveMicId(int requestedId, string? requestedName)
    {
        int count = waveInGetNumDevs();
        // Auto mode (-1 with no explicit name): ALWAYS use WinMM WAVE_MAPPER (-1) so Windows default communication/recording device is respected!
        if (requestedId == -1 && string.IsNullOrWhiteSpace(requestedName))
            return -1;

        // Match by persisted device name first so selection survives USB device index shifts
        if (!string.IsNullOrWhiteSpace(requestedName))
        {
            string wanted = requestedName.Trim();
            for (int i = 0; i < count; i++)
            {
                var caps = new WAVEINCAPS();
                if (waveInGetDevCaps((IntPtr)i, ref caps, (uint)Marshal.SizeOf<WAVEINCAPS>()) == 0)
                {
                    if (string.Equals(caps.szPname?.Trim(), wanted, StringComparison.OrdinalIgnoreCase))
                        return i;
                }
            }
        }

        if (requestedId >= 0 && requestedId < count) return requestedId;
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

    private void CloseWaveDeviceUnlocked(bool collectFinalPartial)
    {
        IntPtr handle = _hWaveIn;
        _hWaveIn = IntPtr.Zero;

        _pumpAcceptData = collectFinalPartial;
        _pumpStopRequested = true;

        var headerPins = _headerPins;
        var headerPrepared = _headerPrepared;
        var bufferPins = _bufferPins;
        var ev = _waveEvent;
        _headerPins = null;
        _headerPrepared = null;
        _bufferPins = null;
        _headers = null;
        _buffers = null;
        _waveEvent = null;

        uint hdrSize = (uint)Marshal.SizeOf<WAVEHDR>();
        bool[] canFree = new bool[headerPins?.Length ?? 0];
        int closeRes = 0;

        try
        {
            if (handle != IntPtr.Zero)
            {
                // waveInStop returns the current partial buffer with WHDR_DONE; waveInReset marks all remaining queued buffers done
                _ = waveInStop(handle);
                _ = waveInReset(handle);
            }

            _pumpResetDone = true;
            try { ev?.Set(); } catch { }

            var pump = _captureThread;
            _captureThread = null;
            if (pump is not null && pump != Thread.CurrentThread)
            {
                try { pump.Join(1500); } catch { }
            }

            if (handle != IntPtr.Zero && headerPins is not null)
            {
                for (int i = 0; i < headerPins.Length; i++)
                {
                    if (!headerPins[i].IsAllocated) continue;
                    bool wasPrepared = headerPrepared is not null && i < headerPrepared.Length && headerPrepared[i];
                    if (!wasPrepared)
                    {
                        canFree[i] = true;
                        continue;
                    }

                    int unprepRes = waveInUnprepareHeader(handle, headerPins[i].AddrOfPinnedObject(), hdrSize);
                    if (unprepRes != 0)
                    {
                        _ = waveInReset(handle);
                        unprepRes = waveInUnprepareHeader(handle, headerPins[i].AddrOfPinnedObject(), hdrSize);
                    }
                    canFree[i] = (unprepRes == 0);
                }
            }
            else
            {
                for (int i = 0; i < canFree.Length; i++) canFree[i] = true;
            }

            if (handle != IntPtr.Zero)
            {
                closeRes = waveInClose(handle);
                for (int attempt = 0; closeRes != 0 && attempt < 3; attempt++)
                {
                    _ = waveInReset(handle);
                    if (headerPins is not null)
                    {
                        for (int i = 0; i < headerPins.Length; i++)
                        {
                            if (headerPins[i].IsAllocated && !canFree[i])
                                canFree[i] = waveInUnprepareHeader(handle, headerPins[i].AddrOfPinnedObject(), hdrSize) == 0;
                        }
                    }
                    Thread.Sleep(15);
                    closeRes = waveInClose(handle);
                }
            }
        }
        finally
        {
            if (headerPins is not null)
            {
                for (int i = 0; i < headerPins.Length; i++)
                {
                    if (headerPins[i].IsAllocated && (canFree[i] || closeRes == 0))
                        try { headerPins[i].Free(); } catch { }
                }
            }
            if (bufferPins is not null)
            {
                for (int i = 0; i < bufferPins.Length; i++)
                {
                    if (bufferPins[i].IsAllocated && (i >= canFree.Length || canFree[i] || closeRes == 0))
                        try { bufferPins[i].Free(); } catch { }
                }
            }
            if (ev is not null)
            {
                try { ev.Dispose(); } catch { }
            }
        }
    }

    private static void CancelAndDisposeCts(ref CancellationTokenSource? field)
    {
        var old = Interlocked.Exchange(ref field, null);
        if (old is null) return;
        try { old.Cancel(); } catch { }
        try { old.Dispose(); } catch { }
    }

    private void Publish(FlowSnapshot snap)
    {
        _snapshot = snap;
        StateChanged?.Invoke(snap);
    }

    private void PublishTransient(FlowSnapshot snap, int clearAfterMs)
    {
        Publish(snap);
        CancelAndDisposeCts(ref _toastClearCts);
        if (Volatile.Read(ref _disposed) != 0) return;

        var cts = CancellationTokenSource.CreateLinkedTokenSource(_disposeCts.Token);
        _toastClearCts = cts;
        var token = cts.Token;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(clearAfterMs, token).ConfigureAwait(false);
                if (!token.IsCancellationRequested && !_isRecording && !_isProcessing)
                {
                    Publish(new FlowSnapshot(FlowPhase.Idle, "Flow ready", ReadyDetailText(), snap.LastTranscript, snap.EngineBadge));
                }
            }
            catch (OperationCanceledException) { }
        }, token);
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;

        try { _disposeCts.Cancel(); } catch { }
        Cancel();
        CancelAndDisposeCts(ref _activeCts);
        CancelAndDisposeCts(ref _toastClearCts);
        CancelAndDisposeCts(ref _clipRestoreCts);

        bool locked = false;
        try
        {
            locked = _localWorkerLock.Wait(500);
            StopLocalWorker(waitForExitMs: 300);
        }
        catch { }
        finally
        {
            if (locked)
            {
                try { _localWorkerLock.Release(); } catch { }
                try { _localWorkerLock.Dispose(); } catch { }
            }
        }

        if (_localWorkerJob != IntPtr.Zero)
        {
            try { CloseHandle(_localWorkerJob); } catch { }
            _localWorkerJob = IntPtr.Zero;
        }

        PurgeStaleTempWavs();
        try { _disposeCts.Dispose(); } catch { }
        try { _http.Dispose(); } catch { }
    }

    [StructLayout(LayoutKind.Sequential)] private struct WAVEFORMATEX { public ushort wFormatTag; public short nChannels; public int nSamplesPerSec; public int nAvgBytesPerSec; public short nBlockAlign; public short wBitsPerSample; public short cbSize; }
    [StructLayout(LayoutKind.Sequential)] private struct WAVEHDR { public IntPtr lpData; public uint dwBufferLength; public uint dwBytesRecorded; public IntPtr dwUser; public uint dwFlags; public uint dwLoops; public IntPtr lpNext; public IntPtr reserved; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct WAVEINCAPS { public ushort wMid; public ushort wPid; public uint vDriverVersion; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string szPname; public uint dwFormats; public ushort wChannels; public ushort wReserved1; }
    [StructLayout(LayoutKind.Sequential)] private struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Explicit)] private struct INPUTUNION { [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public MOUSEINPUT mi; }
    [StructLayout(LayoutKind.Sequential)] private struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] private struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("winmm.dll")] private static extern int waveInGetNumDevs();
    [DllImport("winmm.dll", CharSet = CharSet.Unicode)] private static extern int waveInGetDevCaps(IntPtr uDeviceID, ref WAVEINCAPS pwic, uint cbwic);
    [DllImport("winmm.dll")] private static extern int waveInOpen(out IntPtr phwi, int uDeviceID, ref WAVEFORMATEX pwfx, IntPtr dwCallback, IntPtr dwInstance, int fdwOpen);
    [DllImport("winmm.dll")] private static extern int waveInPrepareHeader(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInUnprepareHeader(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInAddBuffer(IntPtr hwi, IntPtr pwh, uint cbwh);
    [DllImport("winmm.dll")] private static extern int waveInStart(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInStop(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInReset(IntPtr hwi);
    [DllImport("winmm.dll")] private static extern int waveInClose(IntPtr hwi);
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int vKey);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextLength(IntPtr hWnd);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr CreateJobObjectW(IntPtr lpJobAttributes, string? lpName);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetInformationJobObject(IntPtr hJob, int infoType, ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION lpJobObjectInfo, uint cbJobObjectInfoLength);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CloseHandle(IntPtr hObject);
}
