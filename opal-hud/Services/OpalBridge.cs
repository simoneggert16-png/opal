using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;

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
/// Runs with DESKDIVE_NO_OVERLAY=1 and safe non-tree-killing teardown so user apps never close.
/// </summary>
public sealed class OpalBridge : IDisposable
{
    private readonly string _exePath;
    private readonly string _configPath;
    private readonly string _sessionLogPath;
    private readonly object _gate = new();

    private Process? _process;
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
    private int _cameraFrameBusy;

    public bool IsLiveScreenEnabled { get { lock (_gate) { return _liveScreenEnabled; } } }
    public bool IsLiveCameraEnabled { get { lock (_gate) { return _liveCameraEnabled; } } }
    public bool IsMuted { get { lock (_gate) { return _isMuted; } } }
    public event Action<OpalCursorActionEvent>? CursorActionReceived;
    public event Action<OpalHighlightEvent>? ScreenHighlightReceived;
    public event Action? ScreenHighlightCleared;

    private void RaiseCursorAction(string kind, int? px, int? py, string label)
    {
        var handler = CursorActionReceived;
        if (handler is null) return;
        var ev = new OpalCursorActionEvent(kind, px, py, label, DateTime.UtcNow);
        _ = Task.Run(() => { try { handler(ev); } catch { } });
    }

    private void RaiseScreenHighlight(int px, int py, int w, int h, string label, int durationMs)
    {
        var handler = ScreenHighlightReceived;
        if (handler is null) return;
        var ev = new OpalHighlightEvent(px, py, w, h, label, durationMs, DateTime.UtcNow);
        _ = Task.Run(() => { try { handler(ev); } catch { } });
    }

    private void RaiseScreenHighlightCleared()
    {
        var handler = ScreenHighlightCleared;
        if (handler is null) return;
        _ = Task.Run(() => { try { handler(); } catch { } });
    }

    private static int? GetInt(JsonElement obj, string prop) =>
        obj.ValueKind == JsonValueKind.Object && obj.TryGetProperty(prop, out var el) && el.TryGetInt32(out int v)
            ? v : null;

    public OpalBridge()
    {
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        string localEngine = Path.Combine(localAppData, "DeskDive", "bin", "deskdive.exe");
        string bundledEngine = Path.Combine(AppContext.BaseDirectory, "deskdive.exe");
        _exePath = File.Exists(bundledEngine)
            ? bundledEngine
            : (File.Exists(localEngine) ? localEngine : bundledEngine);
        _configPath = Path.Combine(home, ".config", "deskdive", "config.toml");
        _sessionLogPath = Path.Combine(home, ".config", "deskdive", "logs", "session.jsonl");
    }

    public bool IsRunning
    {
        get { lock (_gate) { return _process is not null && !SafeHasExited(_process); } }
    }

    public void Toggle() { if (IsRunning) Stop(); else Start(); }

    public void InterruptOrToggle()
    {
        Process? targetToInterrupt = null;
        lock (_gate)
        {
            if (_process is not null && !SafeHasExited(_process)
                && (_phase == VoicePhase.Speaking || _phase == VoicePhase.Agent || _phase == VoicePhase.Executing))
            {
                targetToInterrupt = _process;
                _phase = VoicePhase.Listening;
                _statusText = "Interrupted · Listening";
                _detailText = "Keep talking";
            }
        }
        if (targetToInterrupt is not null)
        {
            _ = Task.Run(async () =>
            {
                try
                {
                    if (!SafeHasExited(targetToInterrupt))
                    {
                        await targetToInterrupt.StandardInput.WriteLineAsync("/interrupt").ConfigureAwait(false);
                        await targetToInterrupt.StandardInput.FlushAsync().ConfigureAwait(false);
                    }
                }
                catch { }
            });
            return;
        }
        Toggle();
    }

    public void Start()
    {
        lock (_gate)
        {
            if (_process is not null && !SafeHasExited(_process)) return;
            if (!File.Exists(_exePath))
            {
                _phase = VoicePhase.Error;
                _statusText = "DeskDive engine missing";
                _detailText = _exePath;
                return;
            }

            _logOffset = File.Exists(_sessionLogPath) ? new FileInfo(_sessionLogPath).Length : 0;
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
                proc.OutputDataReceived += (_, e) => HandleConsoleLine(proc, e.Data);
                proc.ErrorDataReceived += (_, e) => HandleConsoleLine(proc, e.Data);
                proc.Exited += (_, _) =>
                {
                    lock (_gate)
                    {
                        if (_process == proc)
                        {
                            _process = null;
                            if (_phase != VoicePhase.Error)
                            {
                                _phase = VoicePhase.Stopped;
                                _statusText = "Opal ready";
                                _detailText = "Gemini 4 Live · DeskDive Core (@lymvista)";
                            }
                        }
                    }
                };
                proc.Start();
                proc.BeginOutputReadLine();
                proc.BeginErrorReadLine();
                _process = proc;

                // Re-apply active live screen/camera/mute toggles after fresh engine start
                bool wantScreen = _liveScreenEnabled;
                bool wantCamera = _liveCameraEnabled;
                bool wantMuted = _isMuted;
                if (wantScreen || wantCamera || wantMuted)
                {
                    _ = Task.Run(async () =>
                    {
                        try
                        {
                            await Task.Delay(750).ConfigureAwait(false);
                            if (!SafeHasExited(proc))
                            {
                                if (wantScreen) await proc.StandardInput.WriteLineAsync("/live-screen on").ConfigureAwait(false);
                                if (wantCamera) await proc.StandardInput.WriteLineAsync("/live-camera on").ConfigureAwait(false);
                                if (wantMuted) await proc.StandardInput.WriteLineAsync("/mute on").ConfigureAwait(false);
                                await proc.StandardInput.FlushAsync().ConfigureAwait(false);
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

    public void SendTextCommand(string command)
    {
        if (string.IsNullOrWhiteSpace(command)) return;
        bool freshStart = false;
        Process? target;
        lock (_gate)
        {
            if (_process is null || SafeHasExited(_process)) { freshStart = true; Start(); }
            target = _process;
            if (target is not null)
            {
                _phase = VoicePhase.Executing;
                _statusText = Truncate(command.Trim(), 32);
                _detailText = freshStart ? "Starting Opal" : "Sent to Gemini 4 Live";
            }
        }
        if (target is not null)
        {
            string trimmed = command.Trim();
            _ = Task.Run(async () =>
            {
                try
                {
                    if (freshStart) await Task.Delay(900).ConfigureAwait(false);
                    if (!SafeHasExited(target))
                    {
                        await target.StandardInput.WriteLineAsync(trimmed).ConfigureAwait(false);
                        await target.StandardInput.FlushAsync().ConfigureAwait(false);
                    }
                }
                catch { }
            });
        }
    }

    public void SetLiveScreen(bool enabled)
    {
        Process? target;
        bool freshStart = false;
        lock (_gate)
        {
            _liveScreenEnabled = enabled;
            if (enabled && (_process is null || SafeHasExited(_process)))
            {
                freshStart = true;
                Start();
            }
            target = _process;
        }
        if (target is not null && !freshStart)
        {
            string line = enabled ? "/live-screen on" : "/live-screen off";
            WriteStdinAsync(target, line);
        }
    }

    public void SetLiveCamera(bool enabled)
    {
        Process? target;
        bool freshStart = false;
        lock (_gate)
        {
            _liveCameraEnabled = enabled;
            if (enabled && (_process is null || SafeHasExited(_process)))
            {
                freshStart = true;
                Start();
            }
            target = _process;
        }
        if (target is not null && !freshStart)
        {
            string line = enabled ? "/live-camera on" : "/live-camera off";
            WriteStdinAsync(target, line);
        }
    }

    public void SendCameraFrame(string base64Jpeg)
    {
        if (string.IsNullOrWhiteSpace(base64Jpeg)) return;
        Process? target;
        lock (_gate)
        {
            if (!_liveCameraEnabled || _process is null || SafeHasExited(_process)) return;
            target = _process;
        }
        if (Interlocked.Exchange(ref _cameraFrameBusy, 1) != 0) return;
        _ = Task.Run(async () =>
        {
            try
            {
                if (!SafeHasExited(target))
                {
                    await target.StandardInput.WriteLineAsync($"/camera-frame {base64Jpeg}").ConfigureAwait(false);
                    await target.StandardInput.FlushAsync().ConfigureAwait(false);
                }
            }
            catch { }
            finally
            {
                Interlocked.Exchange(ref _cameraFrameBusy, 0);
            }
        });
    }

    private static void WriteStdinAsync(Process target, string line)
    {
        _ = Task.Run(async () =>
        {
            try
            {
                if (!SafeHasExited(target))
                {
                    await target.StandardInput.WriteLineAsync(line).ConfigureAwait(false);
                    await target.StandardInput.FlushAsync().ConfigureAwait(false);
                }
            }
            catch { }
        });
    }

    public void SetMuted(bool muted)
    {
        Process? target;
        lock (_gate)
        {
            _isMuted = muted;
            target = _process is not null && !SafeHasExited(_process) ? _process : null;
            if (target is not null && _phase == VoicePhase.Listening)
            {
                _statusText = muted ? "Mic muted" : "Listening";
                _detailText = muted ? "You can talk freely · tasks keep running" : "Gemini 4 Live";
            }
        }
        if (target is not null)
        {
            WriteStdinAsync(target, muted ? "/mute on" : "/mute off");
        }
    }

    public bool ToggleMute()
    {
        bool next;
        lock (_gate) { next = !_isMuted; }
        SetMuted(next);
        return next;
    }

    public void Stop()
    {
        Process? procToKill;
        lock (_gate)
        {
            procToKill = _process;
            _process = null;
            _liveScreenEnabled = false;
            _liveCameraEnabled = false;
            _isMuted = false;
            _phase = VoicePhase.Stopped;
            _statusText = "Opal ready";
            _detailText = "Gemini 4 Live · DeskDive Core (@lymvista)";
        }
        if (procToKill is not null)
        {
            _ = Task.Run(() =>
            {
                try
                {
                    if (!SafeHasExited(procToKill))
                    {
                        try { procToKill.StandardInput.WriteLine("quit"); procToKill.StandardInput.Flush(); } catch { }
                        if (!procToKill.WaitForExit(500) && !SafeHasExited(procToKill))
                            procToKill.Kill(entireProcessTree: false);
                    }
                }
                catch { }
                try { procToKill.Dispose(); } catch { }
            });
        }
    }

    public VoiceSnapshot Poll()
    {
        lock (_gate)
        {
            bool running = _process is not null && !SafeHasExited(_process);
            if (!running)
            {
                _process = null;
                if (_phase != VoicePhase.Error) _phase = VoicePhase.Stopped;
                return new VoiceSnapshot(false, _phase, _statusText, _detailText, _lastReplyText);
            }
            PollSessionLogLocked();
            if (_phase == VoicePhase.Speaking)
            {
                DateTime now = DateTime.UtcNow;
                bool expectedDone = _speakExpectedEndUtc != DateTime.MinValue && now >= _speakExpectedEndUtc;
                bool fallbackExpired = (now - _lastSpeakUtc) > TimeSpan.FromSeconds(10);
                if (expectedDone || fallbackExpired)
                {
                    _speakExpectedEndUtc = DateTime.MinValue;
                    _phase = VoicePhase.Listening;
                    _statusText = "Listening";
                    _detailText = "Gemini 4 Live";
                }
            }
            return new VoiceSnapshot(true, _phase, _statusText, _detailText, _lastReplyText);
        }
    }

    private static bool SafeHasExited(Process p) { try { return p.HasExited; } catch { return true; } }

    private void HandleConsoleLine(Process owner, string? line)
    {
        if (string.IsNullOrWhiteSpace(line)) return;
        lock (_gate)
        {
            if (_process != owner) return;
            string trimmed = line.Trim();
            if (trimmed.Contains("Missing environment variable", StringComparison.OrdinalIgnoreCase) ||
                trimmed.Contains("Error:", StringComparison.OrdinalIgnoreCase))
            {
                _phase = VoicePhase.Error; _statusText = "API key error"; _detailText = Truncate(trimmed, 46);
            }
            else if (string.Equals(trimmed, "Listening", StringComparison.OrdinalIgnoreCase) ||
                     string.Equals(trimmed, "Running", StringComparison.OrdinalIgnoreCase))
            {
                if (_phase == VoicePhase.Starting)
                {
                    _phase = VoicePhase.Listening; _statusText = "Listening"; _detailText = "Gemini 4 Live";
                }
            }
            else if (trimmed.StartsWith("[Antigravity", StringComparison.OrdinalIgnoreCase))
            {
                _phase = VoicePhase.Agent; _statusText = Truncate(trimmed, 34); _detailText = "Obsidian Vault / Web (Headless)";
            }
            else if (trimmed.StartsWith("[Skydive]", StringComparison.OrdinalIgnoreCase))
            {
                _phase = VoicePhase.Executing; _statusText = Truncate(trimmed["[Skydive]".Length..].Trim(), 34); _detailText = "Controlling desktop";
            }
        }
    }

    private void PollSessionLogLocked()
    {
        try
        {
            if (!File.Exists(_sessionLogPath)) return;
            var fi = new FileInfo(_sessionLogPath);
            if (fi.Length < _logOffset) _logOffset = 0;
            if (fi.Length == _logOffset) return;

            using var fs = new FileStream(_sessionLogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            fs.Seek(_logOffset, SeekOrigin.Begin);
            using var sr = new StreamReader(fs, Encoding.UTF8);
            string chunk = sr.ReadToEnd();
            _logOffset = fs.Position;

            foreach (var raw in chunk.Split('\n', StringSplitOptions.RemoveEmptyEntries))
            {
                string line = raw.Trim();
                if (line.Length < 2 || line[0] != '{') continue;
                try
                {
                    using var doc = JsonDocument.Parse(line);
                    var root = doc.RootElement;
                    string ev = root.TryGetProperty("event", out var eEl) ? eEl.GetString() ?? string.Empty : string.Empty;
                    JsonElement payload = default;
                    if (!root.TryGetProperty("details", out payload)) root.TryGetProperty("data", out payload);

                    switch (ev)
                    {
                        case "gemini_live_ready":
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
                                RaiseCursorAction("click", px, py, lbl);
                            }
                            break;
                        case "screen_highlight":
                            {
                                int px = GetInt(payload, "pixel_x") ?? 0;
                                int py = GetInt(payload, "pixel_y") ?? 0;
                                int w = GetInt(payload, "width") ?? 140;
                                int h = GetInt(payload, "height") ?? 52;
                                int dur = GetInt(payload, "duration_ms") ?? 6500;
                                string lbl = GetStr(payload, "label");
                                if (string.IsNullOrWhiteSpace(lbl)) lbl = "Here";
                                _statusText = $"Showing: {Truncate(lbl, 24)}";
                                _detailText = "Opal Live Spotlight";
                                RaiseScreenHighlight(px, py, w, h, lbl, dur);
                                RaiseCursorAction("locate", px + w / 2, py + h / 2, lbl);
                            }
                            break;
                        case "screen_highlight_clear":
                            RaiseScreenHighlightCleared();
                            break;
                        case "grounder_locate":
                            {
                                int? px = GetInt(payload, "pixel_x") ?? GetInt(payload, "x");
                                int? py = GetInt(payload, "pixel_y") ?? GetInt(payload, "y");
                                RaiseCursorAction("locate", px, py, "Targeting");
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
                            RaiseCursorAction(qaKind == "click" ? "click" : "action", GetInt(payload, "pixel_x"), GetInt(payload, "pixel_y"), _statusText);
                            break;
                        case "skydive_quick_action_complete":
                        case "skydive_instant_action":
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow;
                            _statusText = "Done";
                            _detailText = "Instant · Gemini 4 Live";
                            RaiseCursorAction("idle", null, null, "");
                            break;
                        case "skydive_task_start":
                            string goal = GetStr(payload, "goal");
                            _phase = VoicePhase.Executing;
                            _statusText = string.IsNullOrWhiteSpace(goal) ? "Working on it" : Truncate(goal, 32);
                            _detailText = "DeskDive Rust Control";
                            RaiseCursorAction("active", null, null, "Working");
                            break;
                        case "skydive_fast_launch":
                            string target = GetStr(payload, "target");
                            _phase = VoicePhase.Executing; _statusText = $"Opening {Truncate(target, 24)}"; _detailText = "Fast-Launch < 15 ms";
                            RaiseCursorAction("active", null, null, "Opening");
                            break;
                        case "skydive_task_complete":
                            _phase = VoicePhase.Speaking; _lastSpeakUtc = DateTime.UtcNow; _statusText = "Done"; _detailText = "Gemini 4 Live · replying";
                            RaiseCursorAction("idle", null, null, "");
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
                            if (payload.ValueKind == JsonValueKind.Object && payload.TryGetProperty("audio_out_ms", out var msEl) && msEl.TryGetInt64(out long parsedMs))
                                ms = Math.Clamp(parsedMs, 300, 12000);
                            _speakExpectedEndUtc = _lastSpeakUtc == DateTime.MinValue
                                ? DateTime.UtcNow.AddMilliseconds(600)
                                : _lastSpeakUtc.AddMilliseconds(ms + 300);
                            break;
                        case "manual_speech_interrupt":
                            _speakExpectedEndUtc = DateTime.MinValue;
                            _phase = VoicePhase.Listening; _statusText = "Interrupted · Listening"; _detailText = "Gemini 4 Live · ready";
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

    public void Dispose() => Stop();
}
