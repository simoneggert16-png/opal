using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading.Channels;

namespace Opal.Services;

public enum VoicePhase { Stopped, Starting, Listening, Executing, Agent, Speaking, Paused, Confirming, Error }

public sealed record VoiceSnapshot(
    bool IsRunning,
    VoicePhase Phase,
    string StatusText,
    string DetailText,
    string LastReplyText,
    bool IsPaused = false,
    ulong? PendingReviewId = null,
    string PendingReviewSummary = "",
    DateTime? PendingReviewDeadlineUtc = null,
    int? LastToolLatencyMs = null,
    string LastToolName = "",
    string EscalatedModel = "",
    bool KeepMouseFree = false,
    bool SilentReplies = false,
    bool AutoEscalateHardTasks = true);

public sealed record OpalCursorActionEvent(
    string Kind,
    int? PixelX,
    int? PixelY,
    string Label,
    DateTime UtcTime);

public sealed record OpalHighlightEvent(
    int PixelX,
    int PixelY,
    int Width,
    int Height,
    string Label,
    int DurationMs,
    DateTime UtcTime);

/// <summary>
/// Connects Opal's Liquid Glass HUD to the native Rust DeskDive engine (created by @lymvista).
/// Runs with DESKDIVE_NO_OVERLAY=1, priority unbounded control queue ahead of coalesced camera frames,
/// monotonic session-epoch guards, byte-accurate JSONL tailing with >2 MB line skip and rotation recovery,
/// 10-second confirmation + pause + latency telemetry, and safe non-tree-killing teardown.
/// </summary>
public sealed class OpalBridge : IDisposable
{
    private static readonly Regex AuthErrorRegex = new(
        @"(Missing environment variable|\b401\b|\b403\b|API_KEY_INVALID|invalid api key)",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private static readonly Regex SpokenAbortOrDenyRegex = new(
        @"^\s*[\p{P}\s]*(nein|stopp|halt|abbruch|abbrechen|nicht|no|stop|cancel|abort|don't|dont|wait|non|arr[êe]te[r]?|annule[r]?)(?=$|[\s\p{P}])",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private const int MaxJsonlChunkBytes = 2 * 1024 * 1024;
    private const int SkipDiscardBufferBytes = 64 * 1024;

    private sealed class ProcessSession
    {
        public readonly Process Process;
        public readonly long Epoch;
        private readonly Channel<string> _controlChannel;
        private readonly Channel<bool> _wakeSignal;
        private readonly CancellationTokenSource _writerCts = new();
        private readonly Task _writerTask;
        private string? _pendingCameraFrame;
        private int _closed;

        public bool PendingLiveReapply;

        public ProcessSession(Process process, long epoch, bool pendingLiveReapply)
        {
            Process = process;
            Epoch = epoch;
            PendingLiveReapply = pendingLiveReapply;
            // Control commands (/mute, /interrupt, /confirm, /deny, /mouse-free, /silent, /auto-escalate, quit)
            // live in a dedicated unbounded channel drained strictly ahead of coalesced camera frames.
            _controlChannel = Channel.CreateUnbounded<string>(new UnboundedChannelOptions
            {
                SingleReader = true,
                SingleWriter = false
            });
            _wakeSignal = Channel.CreateBounded<bool>(new BoundedChannelOptions(1)
            {
                SingleReader = true,
                SingleWriter = false,
                FullMode = BoundedChannelFullMode.DropWrite
            });
            _writerTask = Task.Run(DrainStdinAsync);
        }

        public bool EnqueueLine(string line)
        {
            if (Volatile.Read(ref _closed) != 0) return false;
            bool ok = _controlChannel.Writer.TryWrite(line);
            if (ok) _wakeSignal.Writer.TryWrite(true);
            return ok;
        }

        public void EnqueueCameraFrame(string base64Jpeg)
        {
            if (Volatile.Read(ref _closed) != 0) return;
            string frameLine = $"/camera-frame {base64Jpeg}";
            // Latest-frame-wins 1-slot coalescing: never drops control commands.
            Interlocked.Exchange(ref _pendingCameraFrame, frameLine);
            _wakeSignal.Writer.TryWrite(true);
        }

        private async Task DrainStdinAsync()
        {
            var ct = _writerCts.Token;
            try
            {
                while (await _wakeSignal.Reader.WaitToReadAsync(ct).ConfigureAwait(false))
                {
                    while (_wakeSignal.Reader.TryRead(out _)) { }

                    while (true)
                    {
                        if (SafeHasExited(Process)) return;

                        // Drain EVERY pending control command before emitting a camera frame.
                        while (_controlChannel.Reader.TryRead(out string? ctrl))
                        {
                            if (SafeHasExited(Process)) return;
                            if (string.IsNullOrEmpty(ctrl)) continue;
                            await Process.StandardInput.WriteLineAsync(ctrl.AsMemory(), ct).ConfigureAwait(false);
                            await Process.StandardInput.FlushAsync(ct).ConfigureAwait(false);
                        }

                        string? frame = Interlocked.Exchange(ref _pendingCameraFrame, null);
                        if (frame is null) break;
                        if (SafeHasExited(Process)) return;
                        await Process.StandardInput.WriteLineAsync(frame.AsMemory(), ct).ConfigureAwait(false);
                        await Process.StandardInput.FlushAsync(ct).ConfigureAwait(false);
                    }
                }
            }
            catch { }
        }

        public void Shutdown()
        {
            if (Interlocked.Exchange(ref _closed, 1) != 0) return;
            try
            {
                if (!SafeHasExited(Process))
                {
                    _controlChannel.Writer.TryWrite("quit");
                    _wakeSignal.Writer.TryWrite(true);
                    _controlChannel.Writer.TryComplete();
                    _wakeSignal.Writer.TryComplete();
                    try { _writerTask.Wait(150); } catch { }
                    try { _writerCts.Cancel(); } catch { }
                    try { Process.StandardInput.Close(); } catch { }
                    if (!Process.WaitForExit(400) && !SafeHasExited(Process))
                    {
                        Process.Kill(entireProcessTree: false);
                        try { Process.WaitForExit(200); } catch { }
                    }
                }
                else
                {
                    _controlChannel.Writer.TryComplete();
                    _wakeSignal.Writer.TryComplete();
                    try { _writerCts.Cancel(); } catch { }
                }
            }
            catch { }
            finally
            {
                try { _writerCts.Dispose(); } catch { }
                try { Process.Dispose(); } catch { }
            }
        }
    }

    private string _exePath;
    private readonly string _configPath;
    private readonly string _sessionLogPath;
    private readonly object _gate = new();
    private readonly object _notifyGate = new();
    private readonly Dictionary<string, long> _activeToolStarts = new(StringComparer.OrdinalIgnoreCase);

    private ProcessSession? _session;
    private long _sessionEpoch;
    private long _resumptionSeq;
    private FileSystemWatcher? _logWatcher;
    private long _lastWatcherAttemptTick;
    private int _watcherWakeQueued;
    private int _disposed;

    private long _logOffset;
    private bool _skippingOversizedLine;
    private bool _logResetPending;
    private DateTime _lastLogCreationUtc = DateTime.MinValue;

    private VoicePhase _phase = VoicePhase.Stopped;
    private string _statusText = "Opal ready";
    private string _detailText = "Gemini 4 Live · DeskDive Core (@lymvista)";
    private string _lastReplyText = string.Empty;
    private string _activeAgentLabel = "Agent";
    private DateTime _lastSpeakUtc = DateTime.MinValue;
    private DateTime _speakExpectedEndUtc = DateTime.MinValue;

    private bool _liveScreenEnabled;
    private bool _liveCameraEnabled;
    private bool _isMuted;
    private bool _isPaused;
    private ulong? _pendingReviewId;
    private string _pendingReviewSummary = string.Empty;
    private DateTime? _pendingReviewDeadlineUtc;
    private int? _lastToolLatencyMs;
    private string _lastToolName = string.Empty;
    private string _escalatedModel = string.Empty;

    private bool _keepMouseFree;
    private bool _silentReplies;
    private bool _autoEscalateHardTasks = true;

    internal TimeSpan ResumptionWatchdogTimeout { get; set; } = TimeSpan.FromSeconds(15);

    public bool IsLiveScreenEnabled { get { lock (_gate) { return _liveScreenEnabled; } } }
    public bool IsLiveCameraEnabled { get { lock (_gate) { return _liveCameraEnabled; } } }
    public bool IsMuted { get { lock (_gate) { return _isMuted; } } }
    public bool IsPaused { get { lock (_gate) { return _isPaused; } } }
    public bool KeepMouseFree { get { lock (_gate) { return _keepMouseFree; } } }
    public bool SilentReplies { get { lock (_gate) { return _silentReplies; } } }
    public bool AutoEscalateHardTasks { get { lock (_gate) { return _autoEscalateHardTasks; } } }

    public event Action<OpalCursorActionEvent>? CursorActionReceived;
    public event Action<OpalHighlightEvent>? ScreenHighlightReceived;
    public event Action? ScreenHighlightCleared;
    public event Action? BringConfirmationForwardRequested;

    public static bool IsSpokenAbortOrDeny(string? transcript)
    {
        if (string.IsNullOrWhiteSpace(transcript)) return false;
        string normalized = transcript.Replace('\u2019', '\'').Replace('\u2018', '\'');
        return SpokenAbortOrDenyRegex.IsMatch(normalized);
    }

    private void ClearTurnReplyLocked()
    {
        _lastReplyText = string.Empty;
        _speakExpectedEndUtc = DateTime.MinValue;
    }

    private void ClearPendingReviewLocked()
    {
        _pendingReviewId = null;
        _pendingReviewSummary = string.Empty;
        _pendingReviewDeadlineUtc = null;
    }

    private void ResetSessionRuntimeStateLocked(bool clearLatency)
    {
        ClearTurnReplyLocked();
        ClearPendingReviewLocked();
        _activeAgentLabel = "Agent";
        _isPaused = false;
        _escalatedModel = string.Empty;
        _activeToolStarts.Clear();
        _resumptionSeq++;
        if (clearLatency)
        {
            _lastToolLatencyMs = null;
            _lastToolName = string.Empty;
        }
    }

    private VoiceSnapshot BuildSnapshotLocked(bool running) => new(
        running,
        _phase,
        _statusText,
        _detailText,
        _lastReplyText,
        IsPaused: _isPaused,
        PendingReviewId: _pendingReviewId,
        PendingReviewSummary: _pendingReviewSummary,
        PendingReviewDeadlineUtc: _pendingReviewDeadlineUtc,
        LastToolLatencyMs: _lastToolLatencyMs,
        LastToolName: _lastToolName,
        EscalatedModel: _escalatedModel,
        KeepMouseFree: _keepMouseFree,
        SilentReplies: _silentReplies,
        AutoEscalateHardTasks: _autoEscalateHardTasks);

    private void QueueCursorAction(ref List<Action>? queue, string kind, int? px, int? py, string label)
    {
        var handler = CursorActionReceived;
        if (handler is null) return;
        var ev = new OpalCursorActionEvent(kind, px, py, label, DateTime.UtcNow);
        (queue ??= new List<Action>(4)).Add(() => handler(ev));
    }

    private void QueueScreenHighlight(ref List<Action>? queue, int px, int py, int w, int h, string label, int durationMs)
    {
        var handler = ScreenHighlightReceived;
        if (handler is null) return;
        var ev = new OpalHighlightEvent(px, py, w, h, label, durationMs, DateTime.UtcNow);
        (queue ??= new List<Action>(4)).Add(() => handler(ev));
    }

    private void QueueScreenHighlightCleared(ref List<Action>? queue)
    {
        var handler = ScreenHighlightCleared;
        if (handler is null) return;
        (queue ??= new List<Action>(4)).Add(() => handler());
    }

    private void DispatchNotificationsFifo(List<Action>? queue)
    {
        if (queue is null || queue.Count == 0) return;
        lock (_notifyGate)
        {
            foreach (var action in queue)
            {
                try { action(); } catch { }
            }
        }
    }

    private static int? GetInt(JsonElement obj, string prop) =>
        obj.ValueKind == JsonValueKind.Object
        && obj.TryGetProperty(prop, out var el)
        && el.ValueKind == JsonValueKind.Number
        && el.TryGetInt32(out int v)
            ? v : null;

    private static ulong? GetUInt64(JsonElement obj, string prop)
    {
        if (obj.ValueKind != JsonValueKind.Object || !obj.TryGetProperty(prop, out var el))
            return null;
        if (el.ValueKind == JsonValueKind.Number && el.TryGetUInt64(out ulong v))
            return v;
        if (el.ValueKind == JsonValueKind.String && ulong.TryParse(el.GetString(), out ulong parsed))
            return parsed;
        return null;
    }

    private static int? ParseLatencyMs(JsonElement payload, bool includeDurationMs = true)
    {
        if (payload.ValueKind != JsonValueKind.Object) return null;

        if (TryReadNonNegMs(payload, "latency_ms", out int lat))
            return lat;
        if (includeDurationMs && TryReadNonNegMs(payload, "duration_ms", out int dur))
            return dur;
        return null;
    }

    private static bool TryReadNonNegMs(JsonElement payload, string prop, out int valueMs)
    {
        valueMs = 0;
        if (!payload.TryGetProperty(prop, out var el) || el.ValueKind != JsonValueKind.Number)
            return false;
        if (el.TryGetDouble(out double d) && double.IsFinite(d) && d >= 0 && d <= 3_600_000)
        {
            valueMs = (int)Math.Round(d);
            return true;
        }
        return false;
    }

    private void RecordToolStartLocked(string key)
    {
        if (string.IsNullOrWhiteSpace(key)) return;
        _activeToolStarts[key] = Stopwatch.GetTimestamp();
    }

    private void RecordToolLatencyLocked(string key, string displayName, JsonElement payload, bool includeDurationMs = true)
    {
        int? explicitMs = ParseLatencyMs(payload, includeDurationMs);
        int? elapsedMs = null;
        if (_activeToolStarts.Remove(key, out long startTs))
        {
            double ms = (Stopwatch.GetTimestamp() - startTs) * 1000.0 / Stopwatch.Frequency;
            if (ms >= 0 && ms <= 3_600_000)
                elapsedMs = (int)Math.Round(ms);
        }

        int? finalMs = explicitMs ?? elapsedMs;
        if (finalMs.HasValue)
        {
            _lastToolLatencyMs = finalMs.Value;
            _lastToolName = string.IsNullOrWhiteSpace(displayName) ? key : displayName;
        }
    }

    private static string ResolveExePath()
    {
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string localEngine = Path.Combine(localAppData, "DeskDive", "bin", "deskdive.exe");
        string bundledEngine = Path.Combine(AppContext.BaseDirectory, "deskdive.exe");
        return File.Exists(bundledEngine)
            ? bundledEngine
            : (File.Exists(localEngine) ? localEngine : bundledEngine);
    }

    public OpalBridge()
        : this(sessionLogPath: null, configPath: null, behaviorSettings: null, startWatcher: true)
    {
    }

    internal OpalBridge(
        string? sessionLogPath,
        string? configPath = null,
        OpalBehaviorSettings? behaviorSettings = null,
        bool startWatcher = true)
    {
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        _exePath = ResolveExePath();
        _configPath = configPath ?? Path.Combine(home, ".config", "deskdive", "config.toml");
        _sessionLogPath = sessionLogPath ?? Path.Combine(home, ".config", "deskdive", "logs", "session.jsonl");

        var prefs = behaviorSettings ?? OpalBehaviorSettings.Load();
        _keepMouseFree = prefs.KeepMouseFree;
        _silentReplies = prefs.SilentReplies;
        _autoEscalateHardTasks = prefs.AutoEscalateHardTasks;

        if (startWatcher) EnsureLogWatcher();
    }

    private void EnsureLogWatcher()
    {
        if (_logWatcher is not null || Volatile.Read(ref _disposed) != 0) return;
        long nowTick = Environment.TickCount64;
        long lastAttempt = Volatile.Read(ref _lastWatcherAttemptTick);
        if (lastAttempt != 0 && nowTick - lastAttempt < 2000) return;
        Volatile.Write(ref _lastWatcherAttemptTick, nowTick);

        try
        {
            string? dir = Path.GetDirectoryName(_sessionLogPath);
            string file = Path.GetFileName(_sessionLogPath);
            if (string.IsNullOrEmpty(dir) || string.IsNullOrEmpty(file) || !Directory.Exists(dir)) return;

            var watcher = new FileSystemWatcher(dir, file)
            {
                NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.Size | NotifyFilters.FileName | NotifyFilters.CreationTime,
                IncludeSubdirectories = false,
                EnableRaisingEvents = true
            };
            watcher.Changed += (_, _) => ScheduleFastLogPoll();
            watcher.Created += (_, _) =>
            {
                lock (_gate) { _logResetPending = true; }
                ScheduleFastLogPoll();
            };
            watcher.Renamed += (_, _) =>
            {
                lock (_gate) { _logResetPending = true; }
                ScheduleFastLogPoll();
            };
            _logWatcher = watcher;
        }
        catch { }
    }

    private void ScheduleFastLogPoll()
    {
        if (Volatile.Read(ref _disposed) != 0) return;
        if (Interlocked.Exchange(ref _watcherWakeQueued, 1) != 0) return;
        ThreadPool.UnsafeQueueUserWorkItem(_ =>
        {
            Interlocked.Exchange(ref _watcherWakeQueued, 0);
            if (Volatile.Read(ref _disposed) == 0 && IsRunning)
            {
                try { _ = Poll(); } catch { }
            }
        }, null);
    }

    public bool IsRunning
    {
        get { lock (_gate) { return _session is not null && !SafeHasExited(_session.Process); } }
    }

    public void Toggle() { if (IsRunning) Stop(); else Start(); }

    public void InterruptOrToggle()
    {
        ProcessSession? target = null;
        bool bringForward = false;
        lock (_gate)
        {
            if (_pendingReviewId.HasValue
                && (!_pendingReviewDeadlineUtc.HasValue || DateTime.UtcNow < _pendingReviewDeadlineUtc.Value))
            {
                bringForward = true;
            }
            else if (_session is not null && !SafeHasExited(_session.Process)
                && (_phase == VoicePhase.Speaking || _phase == VoicePhase.Agent || _phase == VoicePhase.Executing))
            {
                target = _session;
                ClearTurnReplyLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isMuted ? "Interrupted · Mic muted" : "Interrupted · Listening";
                _detailText = _isMuted ? "Mic muted" : "Keep talking";
            }
        }
        if (bringForward)
        {
            BringConfirmationForwardRequested?.Invoke();
            return;
        }
        if (target is not null)
        {
            target.EnqueueLine("/interrupt");
            return;
        }
        Toggle();
    }

    public void ConfirmPendingReview(ulong id)
    {
        ProcessSession? target = null;
        lock (_gate)
        {
            if (_pendingReviewId == id)
            {
                ClearPendingReviewLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Executing;
                _statusText = "Confirmed · Running";
                _detailText = "Proceeding with approved action";
            }
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
        }
        target?.EnqueueLine($"/confirm {id}");
    }

    public void DenyPendingReview(ulong id)
    {
        ProcessSession? target = null;
        lock (_gate)
        {
            if (_pendingReviewId == id)
            {
                ClearPendingReviewLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isMuted ? "Denied · Mic muted" : "Denied · Listening";
                _detailText = "Action cancelled";
            }
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
        }
        target?.EnqueueLine($"/deny {id}");
    }

    public void SetKeepMouseFree(bool enabled)
    {
        ProcessSession? target;
        lock (_gate)
        {
            _keepMouseFree = enabled;
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
        }
        target?.EnqueueLine(enabled ? "/mouse-free on" : "/mouse-free off");
    }

    public void SetSilentReplies(bool enabled)
    {
        ProcessSession? target;
        lock (_gate)
        {
            _silentReplies = enabled;
            if (enabled && _phase == VoicePhase.Speaking)
            {
                _speakExpectedEndUtc = DateTime.MinValue;
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isMuted ? "Mic muted" : "Listening";
                _detailText = _isMuted ? "Silent replies active · mic muted" : "Silent replies active";
            }
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
        }
        target?.EnqueueLine(enabled ? "/silent on" : "/silent off");
    }

    public void SetAutoEscalate(bool enabled)
    {
        ProcessSession? target;
        lock (_gate)
        {
            _autoEscalateHardTasks = enabled;
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
        }
        target?.EnqueueLine(enabled ? "/auto-escalate on" : "/auto-escalate off");
    }

    public void Start()
    {
        lock (_gate)
        {
            if (Volatile.Read(ref _disposed) != 0) return;
            if (_session is not null && !SafeHasExited(_session.Process)) return;

            if (!File.Exists(_exePath))
                _exePath = ResolveExePath();

            if (!File.Exists(_exePath))
            {
                _phase = VoicePhase.Error;
                _statusText = "DeskDive engine missing";
                _detailText = _exePath;
                return;
            }

            EnsureLogWatcher();

            try
            {
                using var initFs = new FileStream(_sessionLogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                _logOffset = initFs.Length;
                _lastLogCreationUtc = File.GetCreationTimeUtc(_sessionLogPath);
            }
            catch
            {
                _logOffset = 0;
                _lastLogCreationUtc = DateTime.MinValue;
            }
            _skippingOversizedLine = false;
            _logResetPending = false;

            long epoch = ++_sessionEpoch;
            ResetSessionRuntimeStateLocked(clearLatency: true);
            _phase = VoicePhase.Starting;
            _statusText = "Connecting";
            _detailText = "Starting Gemini 4 Live";

            var psi = new ProcessStartInfo
            {
                FileName = _exePath,
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardInputEncoding = new UTF8Encoding(false),
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            psi.ArgumentList.Add("run");
            psi.ArgumentList.Add("--voice");
            if (File.Exists(_configPath))
            {
                psi.ArgumentList.Add("--config");
                psi.ArgumentList.Add(_configPath);
            }
            psi.Environment["DESKDIVE_NO_OVERLAY"] = "1";

            try
            {
                var proc = new Process { StartInfo = psi, EnableRaisingEvents = true };
                proc.OutputDataReceived += (_, e) => HandleConsoleLine(proc, epoch, e.Data, isStderr: false);
                proc.ErrorDataReceived += (_, e) => HandleConsoleLine(proc, epoch, e.Data, isStderr: true);
                proc.Start();
                proc.BeginOutputReadLine();
                proc.BeginErrorReadLine();

                var session = new ProcessSession(proc, epoch, pendingLiveReapply: true);
                _session = session;

                proc.Exited += (_, _) =>
                {
                    ProcessSession? toDispose = null;
                    lock (_gate)
                    {
                        if (_sessionEpoch == epoch && _session == session)
                        {
                            _sessionEpoch++;
                            toDispose = _session;
                            _session = null;
                            _liveScreenEnabled = false;
                            _liveCameraEnabled = false;
                            _isMuted = false;
                            ResetSessionRuntimeStateLocked(clearLatency: false);
                            if (_phase != VoicePhase.Error)
                            {
                                _phase = VoicePhase.Stopped;
                                _statusText = "Opal ready";
                                _detailText = "Gemini 4 Live · DeskDive Core (@lymvista)";
                            }
                        }
                    }
                    if (toDispose is not null)
                        _ = Task.Run(toDispose.Shutdown);
                };

                // Fallback re-apply timer if gemini_live_ready isn't observed within 1200ms;
                // always re-reads current flags under _gate and checks _sessionEpoch so stale sessions never interfere.
                _ = Task.Run(async () =>
                {
                    try
                    {
                        await Task.Delay(1200).ConfigureAwait(false);
                        lock (_gate)
                        {
                            if (_sessionEpoch == epoch && _session == session && session.PendingLiveReapply)
                                ApplyPendingLiveTogglesLocked(session);
                        }
                    }
                    catch { }
                });
            }
            catch (Exception ex)
            {
                _phase = VoicePhase.Error;
                _statusText = "Start failed";
                _detailText = Truncate(ex.Message, 44);
            }
        }
    }

    private void ApplyPendingLiveTogglesLocked(ProcessSession session)
    {
        session.PendingLiveReapply = false;
        if (SafeHasExited(session.Process)) return;
        if (_liveScreenEnabled) session.EnqueueLine("/live-screen on");
        if (_liveCameraEnabled) session.EnqueueLine("/live-camera on");
        if (_isMuted) session.EnqueueLine("/mute on");
        session.EnqueueLine(_keepMouseFree ? "/mouse-free on" : "/mouse-free off");
        session.EnqueueLine(_silentReplies ? "/silent on" : "/silent off");
        session.EnqueueLine(_autoEscalateHardTasks ? "/auto-escalate on" : "/auto-escalate off");
    }

    public void SendTextCommand(string command)
    {
        if (string.IsNullOrWhiteSpace(command)) return;

        // Sanitize: flatten newlines, strip leading '/' so external text cannot invoke internal slash commands,
        // and block bare "quit".
        string flat = command.Replace('\r', ' ').Replace('\n', ' ').Trim().TrimStart('/').Trim();
        if (string.IsNullOrEmpty(flat) || string.Equals(flat, "quit", StringComparison.OrdinalIgnoreCase))
            return;

        bool freshStart = false;
        ProcessSession? target;
        long targetEpoch;
        lock (_gate)
        {
            ClearTurnReplyLocked();
            if (_session is null || SafeHasExited(_session.Process)) { freshStart = true; Start(); }
            target = _session;
            targetEpoch = _sessionEpoch;
            if (target is not null)
            {
                _phase = VoicePhase.Executing;
                _statusText = Truncate(flat, 32);
                _detailText = freshStart ? "Starting Opal" : "Sent to Gemini 4 Live";
            }
        }
        if (target is not null)
        {
            if (freshStart)
            {
                var capturedSession = target;
                _ = Task.Run(async () =>
                {
                    try
                    {
                        await Task.Delay(900).ConfigureAwait(false);
                        lock (_gate)
                        {
                            if (_sessionEpoch == targetEpoch && _session == capturedSession && !SafeHasExited(capturedSession.Process))
                                capturedSession.EnqueueLine(flat);
                        }
                    }
                    catch { }
                });
            }
            else
            {
                target.EnqueueLine(flat);
            }
        }
    }

    public void SetLiveScreen(bool enabled)
    {
        ProcessSession? target;
        bool freshStart = false;
        lock (_gate)
        {
            _liveScreenEnabled = enabled;
            if (enabled && (_session is null || SafeHasExited(_session.Process)))
            {
                freshStart = true;
                Start();
            }
            target = _session;
        }
        if (target is not null && !freshStart)
        {
            target.EnqueueLine(enabled ? "/live-screen on" : "/live-screen off");
        }
    }

    public void SetLiveCamera(bool enabled)
    {
        ProcessSession? target;
        bool freshStart = false;
        lock (_gate)
        {
            _liveCameraEnabled = enabled;
            if (enabled && (_session is null || SafeHasExited(_session.Process)))
            {
                freshStart = true;
                Start();
            }
            target = _session;
        }
        if (target is not null && !freshStart)
        {
            target.EnqueueLine(enabled ? "/live-camera on" : "/live-camera off");
        }
    }

    public void SendCameraFrame(string base64Jpeg)
    {
        if (string.IsNullOrWhiteSpace(base64Jpeg)) return;
        ProcessSession? target;
        lock (_gate)
        {
            if (!_liveCameraEnabled || _session is null || SafeHasExited(_session.Process)) return;
            target = _session;
        }
        target.EnqueueCameraFrame(base64Jpeg);
    }

    public void SetMuted(bool muted)
    {
        ProcessSession? target;
        lock (_gate)
        {
            _isMuted = muted;
            target = _session is not null && !SafeHasExited(_session.Process) ? _session : null;
            if (target is not null && _phase == VoicePhase.Listening)
            {
                _statusText = muted ? "Mic muted" : "Listening";
                _detailText = muted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
            }
        }
        if (target is not null)
        {
            target.EnqueueLine(muted ? "/mute on" : "/mute off");
        }
    }

    public bool ToggleMute()
    {
        bool next;
        lock (_gate) { next = !_isMuted; }
        SetMuted(next);
        return next;
    }

    public void Stop(bool synchronous = false)
    {
        ProcessSession? sessionToKill;
        lock (_gate)
        {
            _sessionEpoch++;
            sessionToKill = _session;
            _session = null;
            _liveScreenEnabled = false;
            _liveCameraEnabled = false;
            _isMuted = false;
            ResetSessionRuntimeStateLocked(clearLatency: true);
            _phase = VoicePhase.Stopped;
            _statusText = "Opal ready";
            _detailText = "Gemini 4 Live · DeskDive Core (@lymvista)";
        }
        if (sessionToKill is not null)
        {
            if (synchronous)
                sessionToKill.Shutdown();
            else
                _ = Task.Run(sessionToKill.Shutdown);
        }
    }

    public VoiceSnapshot Poll()
    {
        List<Action>? pendingNotifications = null;
        VoiceSnapshot snapshot;
        lock (_gate)
        {
            if (_logWatcher is null) EnsureLogWatcher();

            bool running = _session is not null && !SafeHasExited(_session.Process);
            if (!running)
            {
                var deadSession = _session;
                _session = null;
                if (deadSession is not null)
                {
                    _sessionEpoch++;
                    _liveScreenEnabled = false;
                    _liveCameraEnabled = false;
                    _isMuted = false;
                    ResetSessionRuntimeStateLocked(clearLatency: false);
                    _ = Task.Run(deadSession.Shutdown);
                }
                if (_phase != VoicePhase.Error) _phase = VoicePhase.Stopped;
                return BuildSnapshotLocked(running: false);
            }

            PollSessionLogLocked(ref pendingNotifications);
            TickTransientStatesLocked();
            snapshot = BuildSnapshotLocked(running: true);
        }

        DispatchNotificationsFifo(pendingNotifications);
        return snapshot;
    }

    private void TickTransientStatesLocked()
    {
        DateTime now = DateTime.UtcNow;
        if (_pendingReviewId.HasValue && _pendingReviewDeadlineUtc.HasValue && now >= _pendingReviewDeadlineUtc.Value)
        {
            ClearPendingReviewLocked();
            if (_phase == VoicePhase.Confirming)
            {
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = "Confirmation expired";
                _detailText = "Action not executed";
            }
        }

        if (_phase == VoicePhase.Speaking)
        {
            bool expectedDone = _speakExpectedEndUtc != DateTime.MinValue && now >= _speakExpectedEndUtc;
            bool fallbackExpired = _speakExpectedEndUtc == DateTime.MinValue && (now - _lastSpeakUtc) > TimeSpan.FromSeconds(15);
            if (expectedDone || fallbackExpired || _silentReplies)
            {
                _speakExpectedEndUtc = DateTime.MinValue;
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                _detailText = _isPaused ? "Waiting for you" : (_isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live");
            }
        }
    }

    private static bool SafeHasExited(Process p) { try { return p.HasExited; } catch { return true; } }

    internal void HandleConsoleLine(Process? owner, long epoch, string? line, bool isStderr)
    {
        if (string.IsNullOrWhiteSpace(line)) return;
        lock (_gate)
        {
            if (_sessionEpoch != epoch || (owner is not null && _session?.Process != owner)) return;
            string trimmed = line.Trim();

            // Only flag actual auth / API-key errors on stderr — never generic lines containing "Error:".
            if (isStderr && AuthErrorRegex.IsMatch(trimmed))
            {
                _resumptionSeq++;
                _phase = VoicePhase.Error;
                _statusText = "API key error";
                _detailText = Truncate(trimmed, 46);
            }
            else if (string.Equals(trimmed, "Listening", StringComparison.OrdinalIgnoreCase) ||
                     string.Equals(trimmed, "Running", StringComparison.OrdinalIgnoreCase))
            {
                if (_phase == VoicePhase.Starting)
                {
                    _resumptionSeq++;
                    _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                    _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                    _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                }
            }
            else if (trimmed.StartsWith("[Antigravity", StringComparison.OrdinalIgnoreCase))
            {
                _resumptionSeq++;
                _phase = VoicePhase.Agent;
                _statusText = Truncate(trimmed, 34);
                _detailText = "Obsidian Vault / Web (Headless)";
            }
            else if (trimmed.StartsWith("[Skydive]", StringComparison.OrdinalIgnoreCase))
            {
                _resumptionSeq++;
                _phase = VoicePhase.Executing;
                _statusText = Truncate(trimmed["[Skydive]".Length..].Trim(), 34);
                _detailText = "Controlling desktop";
            }
        }
    }

    internal void PollSessionLogForTesting()
    {
        List<Action>? pending = null;
        lock (_gate)
        {
            PollSessionLogLocked(ref pending);
            TickTransientStatesLocked();
        }
        DispatchNotificationsFifo(pending);
    }

    internal VoiceSnapshot GetSnapshotForTesting()
    {
        lock (_gate)
        {
            bool running = _session is not null && !SafeHasExited(_session.Process);
            return BuildSnapshotLocked(running);
        }
    }

    internal long SessionEpochForTesting
    {
        get { lock (_gate) { return _sessionEpoch; } }
    }

    internal string ActiveAgentLabelForTesting
    {
        get { lock (_gate) { return _activeAgentLabel; } }
    }

    internal long LogOffsetForTesting
    {
        get { lock (_gate) { return _logOffset; } }
    }

    private void PollSessionLogLocked(ref List<Action>? pendingNotifications)
    {
        try
        {
            DateTime creationUtc = DateTime.MinValue;
            try { creationUtc = File.GetCreationTimeUtc(_sessionLogPath); } catch { }

            if (_logResetPending || (_lastLogCreationUtc != DateTime.MinValue && creationUtc != DateTime.MinValue && creationUtc != _lastLogCreationUtc))
            {
                _logOffset = 0;
                _skippingOversizedLine = false;
                _logResetPending = false;
            }
            if (creationUtc != DateTime.MinValue)
                _lastLogCreationUtc = creationUtc;

            // Open FileStream directly (do NOT trust FileInfo.Length beforehand due to NTFS metadata caching).
            using var fs = new FileStream(_sessionLogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            long len = fs.Length;
            if (len < _logOffset)
            {
                _logOffset = 0;
                _skippingOversizedLine = false;
            }
            if (len == _logOffset) return;

            fs.Seek(_logOffset, SeekOrigin.Begin);

            // If a prior read hit an oversized (>2 MB) line without a trailing '\n', discard bytes until '\n'.
            if (_skippingOversizedLine)
            {
                if (!SkipToNextNewlineLocked(fs)) return;
            }

            if (fs.Position >= len) return;

            int toRead = (int)Math.Min(len - fs.Position, MaxJsonlChunkBytes);
            byte[] buf = new byte[toRead];
            int bytesRead = 0;
            while (bytesRead < toRead)
            {
                int n = fs.Read(buf, bytesRead, toRead - bytesRead);
                if (n <= 0) break;
                bytesRead += n;
            }
            if (bytesRead <= 0) return;

            // Advance strictly up to the last complete '\n' so partial JSON lines are never dropped or corrupted.
            int lastLf = Array.LastIndexOf(buf, (byte)'\n', bytesRead - 1);
            if (lastLf < 0)
            {
                if (bytesRead >= MaxJsonlChunkBytes)
                {
                    // Single JSONL line exceeds 2 MB: skip forward to the next '\n' instead of stalling forever!
                    _logOffset += bytesRead;
                    _skippingOversizedLine = true;
                    if (SkipToNextNewlineLocked(fs))
                    {
                        // Recursively consume the remaining valid lines right after the skipped oversized line.
                        PollSessionLogLocked(ref pendingNotifications);
                    }
                }
                return;
            }

            string chunk = Encoding.UTF8.GetString(buf, 0, lastLf);
            _logOffset += lastLf + 1;

            foreach (var raw in chunk.Split('\n', StringSplitOptions.RemoveEmptyEntries))
            {
                string line = raw.Trim();
                if (line.Length < 2 || line[0] != '{') continue;
                try
                {
                    using var doc = JsonDocument.Parse(line);
                    var root = doc.RootElement;
                    string ev = root.TryGetProperty("event", out var eEl) && eEl.ValueKind == JsonValueKind.String
                        ? eEl.GetString() ?? string.Empty : string.Empty;
                    JsonElement payload = default;
                    if (!root.TryGetProperty("details", out payload)) root.TryGetProperty("data", out payload);
                    ProcessSessionEventLocked(ev, payload, ref pendingNotifications);
                }
                catch { }
            }
        }
        catch { }
    }

    private bool SkipToNextNewlineLocked(FileStream fs)
    {
        byte[] discard = new byte[SkipDiscardBufferBytes];
        while (true)
        {
            int n = fs.Read(discard, 0, discard.Length);
            if (n <= 0)
            {
                _logOffset = fs.Position;
                return false;
            }
            int lf = Array.IndexOf(discard, (byte)'\n', 0, n);
            if (lf >= 0)
            {
                long nextPos = fs.Position - n + lf + 1;
                fs.Seek(nextPos, SeekOrigin.Begin);
                _logOffset = nextPos;
                _skippingOversizedLine = false;
                return true;
            }
            _logOffset = fs.Position;
        }
    }

    private void ScheduleResumptionWatchdog(long epoch, long seq)
    {
        TimeSpan timeout = ResumptionWatchdogTimeout;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(timeout).ConfigureAwait(false);
                lock (_gate)
                {
                    if (_sessionEpoch == epoch
                        && _resumptionSeq == seq
                        && _session is not null
                        && !SafeHasExited(_session.Process)
                        && _phase == VoicePhase.Starting)
                    {
                        _phase = VoicePhase.Error;
                        _statusText = "Reconnect timed out";
                        _detailText = "Press Stop and retry";
                    }
                }
            }
            catch { }
        });
    }

    private void TransitionToReplyLocked(string reply, string detail)
    {
        if (!string.IsNullOrWhiteSpace(reply))
            _lastReplyText = reply.Trim();

        if (_silentReplies)
        {
            _speakExpectedEndUtc = DateTime.MinValue;
            _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
            _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
            _detailText = detail;
            return;
        }

        _phase = VoicePhase.Speaking;
        _lastSpeakUtc = DateTime.UtcNow;
        _statusText = "Speaking";
        _detailText = detail;
    }

    internal void ProcessSessionEventLocked(string ev, JsonElement payload, ref List<Action>? pendingNotifications)
    {
        switch (ev)
        {
            case "gemini_live_ready":
                _resumptionSeq++;
                if (_session is not null)
                    ApplyPendingLiveTogglesLocked(_session);
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                _detailText = _isPaused ? "Waiting for you" : (_isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live");
                break;
            case "mic_mute_changed":
                if (payload.ValueKind == JsonValueKind.Object
                    && payload.TryGetProperty("muted", out var mEl)
                    && mEl.ValueKind is JsonValueKind.True or JsonValueKind.False)
                {
                    _isMuted = mEl.GetBoolean();
                    if (_phase == VoicePhase.Listening)
                    {
                        _statusText = _isMuted ? "Mic muted" : "Listening";
                        _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                    }
                }
                break;
            case "live_media_standby":
                _liveScreenEnabled = false;
                break;
            case "live_media_mode":
                if (payload.ValueKind == JsonValueKind.Object)
                {
                    if (payload.TryGetProperty("live_screen", out var ls) && ls.ValueKind is JsonValueKind.True or JsonValueKind.False)
                        _liveScreenEnabled = ls.GetBoolean();
                    if (payload.TryGetProperty("live_camera", out var lc) && lc.ValueKind is JsonValueKind.True or JsonValueKind.False)
                        _liveCameraEnabled = lc.GetBoolean();
                }
                break;
            case "review_requested":
                {
                    ulong reviewId = GetUInt64(payload, "review_id") ?? 0;
                    string summary = GetStr(payload, "summary");
                    if (string.IsNullOrWhiteSpace(summary)) summary = "Confirm desktop action";
                    int timeoutMs = Math.Clamp(GetInt(payload, "timeout_ms") ?? 10000, 1000, 120000);
                    _pendingReviewId = reviewId;
                    _pendingReviewSummary = summary;
                    _pendingReviewDeadlineUtc = DateTime.UtcNow.AddMilliseconds(timeoutMs);
                    _phase = VoicePhase.Confirming;
                    _statusText = "Confirm action";
                    _detailText = Truncate(summary, 48);
                    break;
                }
            case "review_resolved":
                {
                    ulong? resolvedId = GetUInt64(payload, "review_id");
                    if (!resolvedId.HasValue || _pendingReviewId == resolvedId)
                        ClearPendingReviewLocked();
                    string decision = GetStr(payload, "decision");
                    bool approved = payload.ValueKind == JsonValueKind.Object
                        && payload.TryGetProperty("approved", out var appEl)
                        && appEl.ValueKind == JsonValueKind.True;
                    if (_phase == VoicePhase.Confirming)
                    {
                        if (approved || string.Equals(decision, "confirm", StringComparison.OrdinalIgnoreCase)
                            || string.Equals(decision, "approved", StringComparison.OrdinalIgnoreCase))
                        {
                            _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Executing;
                            _statusText = "Confirmed · Running";
                            _detailText = "Proceeding with action";
                        }
                        else
                        {
                            _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                            _statusText = _isMuted ? "Denied · Mic muted" : "Denied · Listening";
                            _detailText = "Action cancelled";
                        }
                    }
                    break;
                }
            case "takeover_pause":
                {
                    _isPaused = true;
                    _phase = VoicePhase.Paused;
                    _statusText = "Paused";
                    string reason = GetStr(payload, "reason");
                    _detailText = string.IsNullOrWhiteSpace(reason) ? "Waiting for you" : Truncate(reason, 44);
                    break;
                }
            case "session_state_change":
                {
                    string to = GetStr(payload, "to");
                    if (string.Equals(to, "Paused", StringComparison.OrdinalIgnoreCase))
                    {
                        _isPaused = true;
                        _phase = VoicePhase.Paused;
                        _statusText = "Paused";
                        _detailText = "Waiting for you";
                    }
                    else if (string.Equals(to, "Listening", StringComparison.OrdinalIgnoreCase)
                        || string.Equals(to, "Running", StringComparison.OrdinalIgnoreCase)
                        || string.Equals(to, "Idle", StringComparison.OrdinalIgnoreCase))
                    {
                        _isPaused = false;
                        if (!_pendingReviewId.HasValue)
                        {
                            if (string.Equals(to, "Running", StringComparison.OrdinalIgnoreCase))
                            {
                                _phase = VoicePhase.Executing;
                                _statusText = "Working on it";
                                _detailText = "Resumed";
                            }
                            else
                            {
                                _phase = VoicePhase.Listening;
                                _statusText = _isMuted ? "Mic muted" : "Listening";
                                _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                            }
                        }
                    }
                    break;
                }
            case "escalation_changed":
                {
                    string escModel = GetStr(payload, "model");
                    if (string.IsNullOrWhiteSpace(escModel)) escModel = GetStr(payload, "to_model");
                    if (string.IsNullOrWhiteSpace(escModel)) escModel = GetStr(payload, "escalated_model");
                    bool active = !(payload.ValueKind == JsonValueKind.Object
                        && payload.TryGetProperty("active", out var actEl)
                        && actEl.ValueKind == JsonValueKind.False);
                    _escalatedModel = active ? escModel.Trim() : string.Empty;
                    break;
                }
            case "tool_start":
                {
                    string toolName = GetStr(payload, "tool");
                    if (string.IsNullOrWhiteSpace(toolName)) toolName = GetStr(payload, "name");
                    if (string.IsNullOrWhiteSpace(toolName)) toolName = "tool";
                    RecordToolStartLocked(toolName);
                    break;
                }
            case "tool_result":
                {
                    string toolName = GetStr(payload, "tool");
                    if (string.IsNullOrWhiteSpace(toolName)) toolName = GetStr(payload, "name");
                    if (string.IsNullOrWhiteSpace(toolName)) toolName = "tool";
                    RecordToolLatencyLocked(toolName, toolName, payload, includeDurationMs: true);
                    break;
                }
            case "gemini_live_speech_start":
                ClearTurnReplyLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isPaused ? "Paused" : "Listening";
                _detailText = "Hearing you";
                break;
            case "gemini_live_user_heard":
                {
                    ClearTurnReplyLocked();
                    string heard = GetStr(payload, "text");
                    if (!string.IsNullOrWhiteSpace(heard))
                    {
                        string trimmedHeard = heard.Trim();
                        if (IsSpokenAbortOrDeny(trimmedHeard))
                        {
                            if (_pendingReviewId.HasValue
                                && (!_pendingReviewDeadlineUtc.HasValue || DateTime.UtcNow < _pendingReviewDeadlineUtc.Value))
                            {
                                ulong denyId = _pendingReviewId.Value;
                                ClearPendingReviewLocked();
                                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                                _statusText = "Denied by voice";
                                _detailText = Truncate(trimmedHeard, 36);
                                var sDeny = _session;
                                if (sDeny is not null && !SafeHasExited(sDeny.Process))
                                    sDeny.EnqueueLine($"/deny {denyId}");
                            }
                            else if (_phase is VoicePhase.Executing or VoicePhase.Agent or VoicePhase.Speaking)
                            {
                                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                                _statusText = _isMuted ? "Interrupted · Mic muted" : "Interrupted · Listening";
                                _detailText = "Aborted by voice";
                                var sInt = _session;
                                if (sInt is not null && !SafeHasExited(sInt.Process))
                                    sInt.EnqueueLine("/interrupt");
                            }
                            else
                            {
                                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                                _statusText = Truncate(trimmedHeard, 32);
                                _detailText = "Understood · Gemini 4 Live";
                            }
                        }
                        else
                        {
                            _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                            _statusText = Truncate(trimmedHeard, 32);
                            _detailText = "Understood · Gemini 4 Live";
                        }
                    }
                    break;
                }
            case "web_search_start":
                ClearTurnReplyLocked();
                RecordToolStartLocked("web_search");
                string q = GetStr(payload, "query");
                _phase = VoicePhase.Agent;
                _statusText = string.IsNullOrWhiteSpace(q) ? "Searching web" : Truncate(q, 32);
                _detailText = "Live Google Search · ~1s";
                break;
            case "web_search_complete":
                RecordToolLatencyLocked("web_search", "Web Search", payload, includeDurationMs: true);
                TransitionToReplyLocked(GetStr(payload, "reply"), "Web Search → Gemini 4 Live");
                break;
            case "gemini_live_busy_voice_barge_in":
            case "agent_bridge_voice_barge_in":
            case "skydive_voice_barge_in":
                ClearTurnReplyLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = "Listening";
                _detailText = "Switched to your question";
                break;
            case "agent_bridge_start":
            case "antigravity_bridge_start":
                {
                    ClearTurnReplyLocked();
                    RecordToolStartLocked("agent_bridge");
                    string agentLabel = GetStr(payload, "agent_label");
                    if (string.IsNullOrWhiteSpace(agentLabel)) agentLabel = "Antigravity";
                    string modelLabel = GetStr(payload, "model_label");
                    string prompt = GetStr(payload, "prompt");
                    if (string.IsNullOrWhiteSpace(prompt)) prompt = GetStr(payload, "query");
                    _activeAgentLabel = agentLabel;
                    _phase = VoicePhase.Agent;
                    _statusText = string.IsNullOrWhiteSpace(prompt) ? $"Asking {agentLabel}" : Truncate(prompt, 30);
                    _detailText = string.IsNullOrWhiteSpace(modelLabel) ? $"{agentLabel} (Headless)" : $"{agentLabel} · {modelLabel}";
                    break;
                }
            case "agent_bridge_complete":
            case "antigravity_bridge_complete":
                {
                    string doneAgent = GetStr(payload, "agent_label");
                    if (string.IsNullOrWhiteSpace(doneAgent)) doneAgent = _activeAgentLabel;
                    RecordToolLatencyLocked("agent_bridge", doneAgent, payload, includeDurationMs: true);
                    TransitionToReplyLocked(GetStr(payload, "reply"), $"{doneAgent} → Gemini 4 Live");
                    break;
                }
            case "desktop_click":
                {
                    int? px = GetInt(payload, "pixel_x") ?? GetInt(payload, "x");
                    int? py = GetInt(payload, "pixel_y") ?? GetInt(payload, "y");
                    int cnt = GetInt(payload, "count") ?? 1;
                    string btn = GetStr(payload, "button");
                    string lbl = string.Equals(btn, "Right", StringComparison.OrdinalIgnoreCase)
                        ? "Right Click"
                        : (cnt > 1 ? "Double Click" : "Clicking");
                    QueueCursorAction(ref pendingNotifications, "click", px, py, lbl);
                }
                break;
            case "screen_highlight":
                {
                    int? pxOpt = GetInt(payload, "pixel_x");
                    int? pyOpt = GetInt(payload, "pixel_y");
                    if (!pxOpt.HasValue || !pyOpt.HasValue) break;
                    int px = pxOpt.Value;
                    int py = pyOpt.Value;
                    int w = Math.Max(36, GetInt(payload, "width") ?? 140);
                    int h = Math.Max(28, GetInt(payload, "height") ?? 52);
                    int dur = GetInt(payload, "duration_ms") ?? 6500;
                    string lbl = GetStr(payload, "label");
                    if (string.IsNullOrWhiteSpace(lbl)) lbl = "Here";
                    // Prefer explicit latency_ms; duration_ms on screen_highlight is spotlight display duration.
                    RecordToolLatencyLocked("screen_highlight", "Highlight", payload, includeDurationMs: false);
                    _statusText = $"Showing: {Truncate(lbl, 24)}";
                    _detailText = "Opal Live Spotlight";
                    QueueScreenHighlight(ref pendingNotifications, px, py, w, h, lbl, dur);
                    QueueCursorAction(ref pendingNotifications, "locate", px + w / 2, py + h / 2, lbl);
                }
                break;
            case "screen_highlight_clear":
                QueueScreenHighlightCleared(ref pendingNotifications);
                break;
            case "grounder_locate":
                {
                    if (payload.ValueKind == JsonValueKind.Object
                        && payload.TryGetProperty("found", out var foundEl)
                        && foundEl.ValueKind == JsonValueKind.False)
                        break;

                    int? px = null;
                    int? py = null;
                    if (payload.ValueKind == JsonValueKind.Object
                        && payload.TryGetProperty("final_px", out var fpEl)
                        && fpEl.ValueKind == JsonValueKind.Array
                        && fpEl.GetArrayLength() >= 2
                        && fpEl[0].ValueKind == JsonValueKind.Number && fpEl[0].TryGetInt32(out int fpx)
                        && fpEl[1].ValueKind == JsonValueKind.Number && fpEl[1].TryGetInt32(out int fpy))
                    {
                        px = fpx;
                        py = fpy;
                    }
                    px ??= GetInt(payload, "pixel_x") ?? GetInt(payload, "x");
                    py ??= GetInt(payload, "pixel_y") ?? GetInt(payload, "y");
                    if (px.HasValue && py.HasValue)
                        QueueCursorAction(ref pendingNotifications, "locate", px, py, "Targeting");
                }
                break;
            case "skydive_quick_action_start":
                {
                    ClearTurnReplyLocked();
                    RecordToolStartLocked("quick_action");
                    string qaKind = GetStr(payload, "kind");
                    _phase = VoicePhase.Executing;
                    _statusText = qaKind switch
                    {
                        "screenshot" => "Screenshot → Clipboard",
                        "paste" => "Pasting (Ctrl+V)",
                        "key" => "Shortcut",
                        "click" => "Clicking",
                        "scroll" => "Scrolling",
                        "type" => "Typing",
                        "open_url" or "launch_app" or "focus_window" => "Switching",
                        _ => "Quick Action"
                    };
                    _detailText = "Instant Rust · < 50 ms";
                    QueueCursorAction(ref pendingNotifications, qaKind == "click" ? "click" : "action",
                        GetInt(payload, "pixel_x"), GetInt(payload, "pixel_y"), _statusText);
                    break;
                }
            case "skydive_quick_action_complete":
            case "skydive_instant_action":
                RecordToolLatencyLocked("quick_action", "Quick Action", payload, includeDurationMs: true);
                if (_silentReplies)
                {
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                    _statusText = "Done";
                    _detailText = "Instant · Silent";
                }
                else
                {
                    _phase = VoicePhase.Speaking;
                    _lastSpeakUtc = DateTime.UtcNow;
                    _statusText = "Done";
                    _detailText = "Instant · Gemini 4 Live";
                }
                QueueCursorAction(ref pendingNotifications, "idle", null, null, "");
                break;
            case "skydive_task_start":
                {
                    ClearTurnReplyLocked();
                    _activeAgentLabel = "Agent";
                    RecordToolStartLocked("skydive_task");
                    string goal = GetStr(payload, "goal");
                    _phase = VoicePhase.Executing;
                    _statusText = string.IsNullOrWhiteSpace(goal) ? "Working on it" : Truncate(goal, 32);
                    _detailText = "DeskDive Rust Control";
                    QueueCursorAction(ref pendingNotifications, "active", null, null, "Working");
                    break;
                }
            case "skydive_fast_launch":
                ClearTurnReplyLocked();
                RecordToolStartLocked("fast_launch");
                string target = GetStr(payload, "target");
                _phase = VoicePhase.Executing;
                _statusText = $"Opening {Truncate(target, 24)}";
                _detailText = "Fast-Launch < 15 ms";
                QueueCursorAction(ref pendingNotifications, "active", null, null, "Opening");
                break;
            case "skydive_task_complete":
                RecordToolLatencyLocked("skydive_task", "Desktop Task", payload, includeDurationMs: true);
                if (_silentReplies)
                {
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                    _statusText = "Done";
                    _detailText = "Silent · Listening";
                }
                else
                {
                    _phase = VoicePhase.Speaking;
                    _lastSpeakUtc = DateTime.UtcNow;
                    _statusText = "Done";
                    _detailText = "Gemini 4 Live · replying";
                }
                QueueCursorAction(ref pendingNotifications, "idle", null, null, "");
                break;
            case "gemini_live_barge_in":
                ClearTurnReplyLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = "Interrupted · Listening";
                _detailText = "Barge-in";
                break;
            case "gemini_live_stayed_silent":
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = "Ignoring room talk";
                _detailText = "Ambient Shield active";
                break;
            case "gemini_live_speaking":
                if (_silentReplies)
                {
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                    _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                    _detailText = "Silent replies active";
                }
                else
                {
                    _phase = VoicePhase.Speaking;
                    _lastSpeakUtc = DateTime.UtcNow;
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _statusText = "Speaking";
                    _detailText = "Side button to interrupt";
                }
                break;
            case "gemini_live_generation_complete":
                {
                    string genSpoken = GetStr(payload, "spoken_reply");
                    if (!string.IsNullOrWhiteSpace(genSpoken)) _lastReplyText = genSpoken.Trim();
                    if (_silentReplies)
                    {
                        _speakExpectedEndUtc = DateTime.MinValue;
                        _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                        _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                        _detailText = "Silent replies active";
                        break;
                    }
                    long ms = 1200;
                    if (payload.ValueKind == JsonValueKind.Object
                        && payload.TryGetProperty("audio_out_ms", out var msEl)
                        && msEl.ValueKind == JsonValueKind.Number
                        && msEl.TryGetInt64(out long parsedMs))
                    {
                        ms = Math.Clamp(parsedMs, 300, 60000);
                    }
                    _speakExpectedEndUtc = _lastSpeakUtc == DateTime.MinValue
                        ? DateTime.UtcNow.AddMilliseconds(600)
                        : _lastSpeakUtc.AddMilliseconds(ms + 300);
                    break;
                }
            case "manual_speech_interrupt":
                ClearTurnReplyLocked();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isMuted ? "Interrupted · Mic muted" : "Interrupted · Listening";
                _detailText = "Gemini 4 Live · ready";
                break;
            case "gemini_live_turn_complete":
                _speakExpectedEndUtc = DateTime.MinValue;
                string spoken = GetStr(payload, "spoken_reply");
                if (!string.IsNullOrWhiteSpace(spoken)) _lastReplyText = spoken.Trim();
                _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                _statusText = _isPaused ? "Paused" : (_isMuted ? "Mic muted" : "Listening");
                _detailText = _isPaused ? "Waiting for you" : (_isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live");
                break;
            case "gemini_live_resumption_reset":
                {
                    _phase = VoicePhase.Starting;
                    _statusText = "Reconnecting";
                    _detailText = "Session-Reset";
                    long epoch = _sessionEpoch;
                    long seq = ++_resumptionSeq;
                    (pendingNotifications ??= new List<Action>(2)).Add(() => ScheduleResumptionWatchdog(epoch, seq));
                    break;
                }
            case "takeover_cancel_to_listening":
                _isPaused = false;
                _phase = VoicePhase.Listening;
                _statusText = "Stopped · Listening";
                _detailText = "You took over";
                break;
            case "brain_error":
            case "skydive_task_error":
                _resumptionSeq++;
                string errMsg = GetStr(payload, "error");
                _phase = VoicePhase.Error;
                _statusText = "Connection error";
                _detailText = string.IsNullOrWhiteSpace(errMsg) ? "Reconnecting" : Truncate(errMsg, 44);
                break;
            default:
                if (ev.EndsWith("_voice_barge_in", StringComparison.OrdinalIgnoreCase))
                {
                    ClearTurnReplyLocked();
                    _phase = _isPaused ? VoicePhase.Paused : VoicePhase.Listening;
                    _statusText = "Listening";
                    _detailText = "Switched to your question";
                }
                else if (ev.EndsWith("_complete", StringComparison.OrdinalIgnoreCase))
                {
                    string prefix = ev[..^"_complete".Length];
                    RecordToolLatencyLocked(prefix, prefix, payload, includeDurationMs: true);
                }
                break;
        }
    }

    private static string GetStr(JsonElement obj, string prop) =>
        obj.ValueKind == JsonValueKind.Object && obj.TryGetProperty(prop, out var el) && el.ValueKind == JsonValueKind.String
            ? el.GetString() ?? string.Empty : string.Empty;

    private static string Truncate(string text, int max) =>
        string.IsNullOrEmpty(text) || text.Length <= max ? text : text[..(max - 1)].TrimEnd() + "…";

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        try
        {
            if (_logWatcher is not null)
            {
                _logWatcher.EnableRaisingEvents = false;
                _logWatcher.Dispose();
                _logWatcher = null;
            }
        }
        catch { }
        Stop(synchronous: true);
    }
}
