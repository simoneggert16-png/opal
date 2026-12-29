using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Threading.Channels;

namespace Opal.Services;

public enum VoicePhase { Stopped, Starting, Listening, Executing, Agent, Speaking, Error }

public sealed record VoiceSnapshot(
    bool IsRunning,
    VoicePhase Phase,
    string StatusText,
    string DetailText,
    string LastReplyText);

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
/// Runs with DESKDIVE_NO_OVERLAY=1, serialized per-process Channel stdin writes, byte-accurate
/// session.jsonl tailing with FileSystemWatcher low-latency wake, and safe non-tree-killing teardown.
/// </summary>
public sealed class OpalBridge : IDisposable
{
    private static readonly string CameraFrameSentinel = "\0__CAMERA_FRAME__";

    private sealed class ProcessSession
    {
        public readonly Process Process;
        private readonly Channel<string> _stdinChannel;
        private readonly CancellationTokenSource _writerCts = new();
        private readonly Task _writerTask;
        private string? _pendingCameraFrame;
        private int _closed;

        public bool PendingLiveReapply;

        public ProcessSession(Process process, bool pendingLiveReapply)
        {
            Process = process;
            PendingLiveReapply = pendingLiveReapply;
            _stdinChannel = Channel.CreateBounded<string>(new BoundedChannelOptions(64)
            {
                SingleReader = true,
                SingleWriter = false,
                FullMode = BoundedChannelFullMode.DropOldest
            });
            _writerTask = Task.Run(DrainStdinAsync);
        }

        public bool EnqueueLine(string line) =>
            Volatile.Read(ref _closed) == 0 && _stdinChannel.Writer.TryWrite(line);

        public void EnqueueCameraFrame(string base64Jpeg)
        {
            if (Volatile.Read(ref _closed) != 0) return;
            string frameLine = $"/camera-frame {base64Jpeg}";
            // Latest-frame-wins 1-slot coalescing: drops older frames without ever evicting control commands.
            string? prev = Interlocked.Exchange(ref _pendingCameraFrame, frameLine);
            if (prev is null)
                _stdinChannel.Writer.TryWrite(CameraFrameSentinel);
        }

        private async Task DrainStdinAsync()
        {
            var ct = _writerCts.Token;
            try
            {
                await foreach (string item in _stdinChannel.Reader.ReadAllAsync(ct).ConfigureAwait(false))
                {
                    if (SafeHasExited(Process)) break;
                    string? toWrite = ReferenceEquals(item, CameraFrameSentinel)
                        ? Interlocked.Exchange(ref _pendingCameraFrame, null)
                        : item;
                    if (string.IsNullOrEmpty(toWrite)) continue;
                    await Process.StandardInput.WriteLineAsync(toWrite.AsMemory(), ct).ConfigureAwait(false);
                    await Process.StandardInput.FlushAsync(ct).ConfigureAwait(false);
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
                    _stdinChannel.Writer.TryWrite("quit");
                    _stdinChannel.Writer.TryComplete();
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
                    _stdinChannel.Writer.TryComplete();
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

    private ProcessSession? _session;
    private FileSystemWatcher? _logWatcher;
    private int _watcherWakeQueued;
    private int _disposed;

    private long _logOffset;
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

    public bool IsLiveScreenEnabled { get { lock (_gate) { return _liveScreenEnabled; } } }
    public bool IsLiveCameraEnabled { get { lock (_gate) { return _liveCameraEnabled; } } }
    public bool IsMuted { get { lock (_gate) { return _isMuted; } } }
    public event Action<OpalCursorActionEvent>? CursorActionReceived;
    public event Action<OpalHighlightEvent>? ScreenHighlightReceived;
    public event Action? ScreenHighlightCleared;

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
    {
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        _exePath = ResolveExePath();
        _configPath = Path.Combine(home, ".config", "deskdive", "config.toml");
        _sessionLogPath = Path.Combine(home, ".config", "deskdive", "logs", "session.jsonl");
        EnsureLogWatcher();
    }

    private void EnsureLogWatcher()
    {
        if (_logWatcher is not null || Volatile.Read(ref _disposed) != 0) return;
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
            FileSystemEventHandler onChange = (_, _) => ScheduleFastLogPoll();
            watcher.Changed += onChange;
            watcher.Created += onChange;
            watcher.Renamed += (_, _) => ScheduleFastLogPoll();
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
        lock (_gate)
        {
            if (_session is not null && !SafeHasExited(_session.Process)
                && (_phase == VoicePhase.Speaking || _phase == VoicePhase.Agent || _phase == VoicePhase.Executing))
            {
                target = _session;
                _phase = VoicePhase.Listening;
                _statusText = _isMuted ? "Interrupted · Mic muted" : "Interrupted · Listening";
                _detailText = _isMuted ? "Mic muted" : "Keep talking";
            }
        }
        if (target is not null)
        {
            target.EnqueueLine("/interrupt");
            return;
        }
        Toggle();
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
            }
            catch
            {
                _logOffset = 0;
            }

            _phase = VoicePhase.Starting;
            _statusText = "Connecting";
            _detailText = "Starting Gemini 4 Live";
            _lastReplyText = string.Empty;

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
                proc.OutputDataReceived += (_, e) => HandleConsoleLine(proc, e.Data, isStderr: false);
                proc.ErrorDataReceived += (_, e) => HandleConsoleLine(proc, e.Data, isStderr: true);
                proc.Start();
                proc.BeginOutputReadLine();
                proc.BeginErrorReadLine();

                bool hasPendingToggles = _liveScreenEnabled || _liveCameraEnabled || _isMuted;
                var session = new ProcessSession(proc, hasPendingToggles);
                _session = session;

                proc.Exited += (_, _) =>
                {
                    ProcessSession? toDispose = null;
                    lock (_gate)
                    {
                        if (_session == session)
                        {
                            toDispose = _session;
                            _session = null;
                            _liveScreenEnabled = false;
                            _liveCameraEnabled = false;
                            _isMuted = false;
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
                // always re-reads current flags under _gate so user toggles off are never reverted!
                if (hasPendingToggles)
                {
                    _ = Task.Run(async () =>
                    {
                        try
                        {
                            await Task.Delay(1200).ConfigureAwait(false);
                            lock (_gate)
                            {
                                if (_session == session && session.PendingLiveReapply)
                                    ApplyPendingLiveTogglesLocked(session);
                            }
                        }
                        catch { }
                    });
                }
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
        lock (_gate)
        {
            if (_session is null || SafeHasExited(_session.Process)) { freshStart = true; Start(); }
            target = _session;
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
                            if (_session == capturedSession && !SafeHasExited(capturedSession.Process))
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
            sessionToKill = _session;
            _session = null;
            _liveScreenEnabled = false;
            _liveCameraEnabled = false;
            _isMuted = false;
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
            bool running = _session is not null && !SafeHasExited(_session.Process);
            if (!running)
            {
                var deadSession = _session;
                _session = null;
                if (deadSession is not null)
                {
                    _liveScreenEnabled = false;
                    _liveCameraEnabled = false;
                    _isMuted = false;
                    _ = Task.Run(deadSession.Shutdown);
                }
                if (_phase != VoicePhase.Error) _phase = VoicePhase.Stopped;
                return new VoiceSnapshot(false, _phase, _statusText, _detailText, _lastReplyText);
            }

            PollSessionLogLocked(ref pendingNotifications);

            if (_phase == VoicePhase.Speaking)
            {
                DateTime now = DateTime.UtcNow;
                bool expectedDone = _speakExpectedEndUtc != DateTime.MinValue && now >= _speakExpectedEndUtc;
                bool fallbackExpired = _speakExpectedEndUtc == DateTime.MinValue && (now - _lastSpeakUtc) > TimeSpan.FromSeconds(15);
                if (expectedDone || fallbackExpired)
                {
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _phase = VoicePhase.Listening;
                    _statusText = _isMuted ? "Mic muted" : "Listening";
                    _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                }
            }
            snapshot = new VoiceSnapshot(true, _phase, _statusText, _detailText, _lastReplyText);
        }

        DispatchNotificationsFifo(pendingNotifications);
        return snapshot;
    }

    private static bool SafeHasExited(Process p) { try { return p.HasExited; } catch { return true; } }

    private void HandleConsoleLine(Process owner, string? line, bool isStderr)
    {
        if (string.IsNullOrWhiteSpace(line)) return;
        lock (_gate)
        {
            if (_session?.Process != owner) return;
            string trimmed = line.Trim();

            // Only parse fatal error indicators from stderr — never from Gemini's spoken stdout replies!
            if (isStderr &&
                (trimmed.Contains("Missing environment variable", StringComparison.OrdinalIgnoreCase) ||
                 trimmed.Contains("Error:", StringComparison.OrdinalIgnoreCase)))
            {
                _phase = VoicePhase.Error;
                _statusText = "API key error";
                _detailText = Truncate(trimmed, 46);
            }
            else if (string.Equals(trimmed, "Listening", StringComparison.OrdinalIgnoreCase) ||
                     string.Equals(trimmed, "Running", StringComparison.OrdinalIgnoreCase))
            {
                if (_phase == VoicePhase.Starting)
                {
                    _phase = VoicePhase.Listening;
                    _statusText = _isMuted ? "Mic muted" : "Listening";
                    _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                }
            }
            else if (trimmed.StartsWith("[Antigravity", StringComparison.OrdinalIgnoreCase))
            {
                _phase = VoicePhase.Agent;
                _statusText = Truncate(trimmed, 34);
                _detailText = "Obsidian Vault / Web (Headless)";
            }
            else if (trimmed.StartsWith("[Skydive]", StringComparison.OrdinalIgnoreCase))
            {
                _phase = VoicePhase.Executing;
                _statusText = Truncate(trimmed["[Skydive]".Length..].Trim(), 34);
                _detailText = "Controlling desktop";
            }
        }
    }

    private void PollSessionLogLocked(ref List<Action>? pendingNotifications)
    {
        try
        {
            // Open FileStream directly (do NOT trust FileInfo.Length beforehand due to NTFS metadata caching).
            using var fs = new FileStream(_sessionLogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            long len = fs.Length;
            if (len < _logOffset) _logOffset = 0;
            if (len == _logOffset) return;

            int toRead = (int)Math.Min(len - _logOffset, 2 * 1024 * 1024);
            byte[] buf = new byte[toRead];
            fs.Seek(_logOffset, SeekOrigin.Begin);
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
            if (lastLf < 0) return;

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

                    switch (ev)
                    {
                        case "gemini_live_ready":
                            if (_session is not null && _session.PendingLiveReapply)
                                ApplyPendingLiveTogglesLocked(_session);
                            _phase = VoicePhase.Listening;
                            _statusText = _isMuted ? "Mic muted" : "Listening";
                            _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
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
                        case "gemini_live_speech_start":
                            _speakExpectedEndUtc = DateTime.MinValue;
                            _phase = VoicePhase.Listening; _statusText = "Listening"; _detailText = "Hearing you";
                            break;
                        case "gemini_live_user_heard":
                            string heard = GetStr(payload, "text");
                            if (!string.IsNullOrWhiteSpace(heard)) { _phase = VoicePhase.Listening; _statusText = Truncate(heard.Trim(), 32); _detailText = "Understood · Gemini 4 Live"; }
                            break;
                        case "web_search_start":
                            string q = GetStr(payload, "query");
                            _phase = VoicePhase.Agent;
                            _statusText = string.IsNullOrWhiteSpace(q) ? "Searching web" : Truncate(q, 32);
                            _detailText = "Live Google Search · ~1s";
                            break;
                        case "web_search_complete":
                            string webReply = GetStr(payload, "reply");
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow;
                            _statusText = "Speaking"; _detailText = "Web Search → Gemini 4 Live";
                            if (!string.IsNullOrWhiteSpace(webReply)) _lastReplyText = webReply;
                            break;
                        case "gemini_live_busy_voice_barge_in":
                        case "agent_bridge_voice_barge_in":
                        case "skydive_voice_barge_in":
                            _phase = VoicePhase.Listening; _statusText = "Listening"; _detailText = "Switched to your question";
                            break;
                        case "agent_bridge_start":
                        case "antigravity_bridge_start":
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
                        case "agent_bridge_complete":
                        case "antigravity_bridge_complete":
                            string doneAgent = GetStr(payload, "agent_label");
                            if (string.IsNullOrWhiteSpace(doneAgent)) doneAgent = _activeAgentLabel;
                            string reply = GetStr(payload, "reply");
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow;
                            _statusText = "Speaking"; _detailText = $"{doneAgent} → Gemini 4 Live";
                            if (!string.IsNullOrWhiteSpace(reply)) _lastReplyText = reply;
                            break;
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
                        case "skydive_quick_action_complete":
                        case "skydive_instant_action":
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow;
                            _statusText = "Done";
                            _detailText = "Instant · Gemini 4 Live";
                            QueueCursorAction(ref pendingNotifications, "idle", null, null, "");
                            break;
                        case "skydive_task_start":
                            string goal = GetStr(payload, "goal");
                            _phase = VoicePhase.Executing;
                            _statusText = string.IsNullOrWhiteSpace(goal) ? "Working on it" : Truncate(goal, 32);
                            _detailText = "DeskDive Rust Control";
                            QueueCursorAction(ref pendingNotifications, "active", null, null, "Working");
                            break;
                        case "skydive_fast_launch":
                            string target = GetStr(payload, "target");
                            _phase = VoicePhase.Executing; _statusText = $"Opening {Truncate(target, 24)}"; _detailText = "Fast-Launch < 15 ms";
                            QueueCursorAction(ref pendingNotifications, "active", null, null, "Opening");
                            break;
                        case "skydive_task_complete":
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow; _statusText = "Done"; _detailText = "Gemini 4 Live · replying";
                            QueueCursorAction(ref pendingNotifications, "idle", null, null, "");
                            break;
                        case "gemini_live_barge_in":
                            _phase = VoicePhase.Listening; _statusText = "Interrupted · Listening"; _detailText = "Barge-in";
                            break;
                        case "gemini_live_stayed_silent":
                            _phase = VoicePhase.Listening; _statusText = "Ignoring room talk"; _detailText = "Ambient Shield active";
                            break;
                        case "gemini_live_speaking":
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow; _speakExpectedEndUtc = DateTime.MinValue; _statusText = "Speaking"; _detailText = "Side button to interrupt";
                            break;
                        case "gemini_live_generation_complete":
                            string genSpoken = GetStr(payload, "spoken_reply");
                            if (!string.IsNullOrWhiteSpace(genSpoken)) _lastReplyText = genSpoken.Trim();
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
                        case "manual_speech_interrupt":
                            _speakExpectedEndUtc = DateTime.MinValue;
                            _phase = VoicePhase.Listening;
                            _statusText = _isMuted ? "Interrupted · Mic muted" : "Interrupted · Listening";
                            _detailText = "Gemini 4 Live · ready";
                            break;
                        case "gemini_live_turn_complete":
                            _speakExpectedEndUtc = DateTime.MinValue;
                            string spoken = GetStr(payload, "spoken_reply");
                            if (!string.IsNullOrWhiteSpace(spoken)) _lastReplyText = spoken.Trim();
                            _phase = VoicePhase.Listening;
                            _statusText = _isMuted ? "Mic muted" : "Listening";
                            _detailText = _isMuted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
                            break;
                        case "gemini_live_resumption_reset":
                            _phase = VoicePhase.Starting; _statusText = "Reconnecting"; _detailText = "Session-Reset";
                            break;
                        case "takeover_cancel_to_listening":
                            _phase = VoicePhase.Listening; _statusText = "Stopped · Listening"; _detailText = "You took over";
                            break;
                        case "brain_error":
                        case "skydive_task_error":
                            string errMsg = GetStr(payload, "error");
                            _phase = VoicePhase.Error; _statusText = "Connection error";
                            _detailText = string.IsNullOrWhiteSpace(errMsg) ? "Reconnecting" : Truncate(errMsg, 44);
                            break;
                    }
                }
                catch { }
            }
        }
        catch { }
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
