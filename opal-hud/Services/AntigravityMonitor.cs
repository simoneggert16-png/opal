using System.Collections.Concurrent;
using System.IO;
using System.Text;
using System.Text.Json;

namespace Opal.Services;

public enum AntigravityPhase { Idle, Working, Done }

public sealed record AntigravityStep(string Title, string Status);

public sealed record AntigravitySnapshot(
    AntigravityPhase Phase,
    string FocusText,
    int DoneSteps,
    int TotalSteps,
    IReadOnlyList<AntigravityStep> Steps,
    string ModelLabel,
    DateTime LastActivityUtc)
{
    public double Progress => TotalSteps > 0
        ? Math.Clamp((double)DoneSteps / TotalSteps, 0.0, 1.0)
        : (Phase == AntigravityPhase.Done ? 1.0 : 0.0);
}

public sealed class AntigravityMonitor : IDisposable
{
    private readonly string _brainRoot;
    private readonly ConcurrentDictionary<string, byte> _ignoredConversationIds = new(StringComparer.OrdinalIgnoreCase);
    private readonly ConcurrentDictionary<string, DateTime> _hotConversations = new(StringComparer.OrdinalIgnoreCase);
    private readonly object _pollGate = new();
    private FileSystemWatcher? _watcher;

    private DateTime _lastFullSweepUtc = DateTime.MinValue;
    private string? _cachedKey;
    private AntigravitySnapshot _lastSnapshot = Empty;

    public static AntigravitySnapshot Empty => new(
        AntigravityPhase.Idle, string.Empty, 0, 0, Array.Empty<AntigravityStep>(), string.Empty, DateTime.MinValue);

    public AntigravityMonitor()
    {
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        _brainRoot = Path.Combine(home, ".gemini", "antigravity", "brain");
        TryStartWatcher();
    }

    private void TryStartWatcher()
    {
        try
        {
            if (!Directory.Exists(_brainRoot)) return;
            var w = new FileSystemWatcher(_brainRoot, "transcript.jsonl")
            {
                IncludeSubdirectories = true,
                NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.Size | NotifyFilters.FileName,
                InternalBufferSize = 32 * 1024,
            };
            FileSystemEventHandler onTouch = (_, e) => RecordHotTranscriptPath(e.FullPath);
            w.Changed += onTouch;
            w.Created += onTouch;
            w.Renamed += (_, e) => RecordHotTranscriptPath(e.FullPath);
            w.Error += (_, _) => _lastFullSweepUtc = DateTime.MinValue;
            w.EnableRaisingEvents = true;
            _watcher = w;
        }
        catch { }
    }

    private void RecordHotTranscriptPath(string fullPath)
    {
        try
        {
            if (string.IsNullOrEmpty(fullPath)) return;
            string rel = Path.GetRelativePath(_brainRoot, fullPath);
            int sep = rel.IndexOfAny(new[] { Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar });
            if (sep <= 0) return;
            string convId = rel[..sep];
            if (!_ignoredConversationIds.ContainsKey(convId))
            {
                _hotConversations[convId] = DateTime.UtcNow;
            }
        }
        catch { }
    }

    /// <summary>
    /// Safe to invoke ONLY from a background thread (never WPF UI thread).
    /// Uses O(1) FileSystemWatcher hot-set + rare 60s safety sweep instead of
    /// scanning 1,400+ brain folders every second.
    /// </summary>
    public AntigravitySnapshot Poll()
    {
        lock (_pollGate)
        {
            try
            {
                if (!Directory.Exists(_brainRoot)) return Empty;

                DateTime now = DateTime.UtcNow;
                bool needSweep = _lastFullSweepUtc == DateTime.MinValue
                    || (_watcher is null && (now - _lastFullSweepUtc) > TimeSpan.FromSeconds(10))
                    || (now - _lastFullSweepUtc) > TimeSpan.FromSeconds(60);

                if (needSweep)
                {
                    _lastFullSweepUtc = now;
                    foreach (var dir in Directory.EnumerateDirectories(_brainRoot))
                    {
                        string convId = Path.GetFileName(dir);
                        if (_ignoredConversationIds.ContainsKey(convId)) continue;
                        string transcript = Path.Combine(dir, ".system_generated", "logs", "transcript.jsonl");
                        if (!File.Exists(transcript)) continue;
                        var writeUtc = File.GetLastWriteTimeUtc(transcript);
                        if ((now - writeUtc) <= TimeSpan.FromMinutes(10))
                        {
                            _hotConversations[convId] = writeUtc;
                        }
                    }
                }

                var candidates = new List<(string ConvId, string Path, DateTime WriteUtc, long Length)>(8);
                foreach (var kv in _hotConversations)
                {
                    string convId = kv.Key;
                    if (_ignoredConversationIds.ContainsKey(convId))
                    {
                        _hotConversations.TryRemove(convId, out _);
                        continue;
                    }
                    string transcript = Path.Combine(_brainRoot, convId, ".system_generated", "logs", "transcript.jsonl");
                    if (!File.Exists(transcript))
                    {
                        _hotConversations.TryRemove(convId, out _);
                        continue;
                    }
                    var info = new FileInfo(transcript);
                    if ((now - info.LastWriteTimeUtc) > TimeSpan.FromMinutes(10))
                    {
                        _hotConversations.TryRemove(convId, out _);
                        continue;
                    }
                    candidates.Add((convId, transcript, info.LastWriteTimeUtc, info.Length));
                }

                if (candidates.Count == 0) { _lastSnapshot = Empty; return Empty; }
                candidates.Sort((a, b) => b.WriteUtc.CompareTo(a.WriteUtc));
                int limit = Math.Min(candidates.Count, 8);

                var sbKey = new StringBuilder(256);
                for (int i = 0; i < limit; i++)
                    sbKey.Append(candidates[i].ConvId).Append(':').Append(candidates[i].Length).Append(':').Append(candidates[i].WriteUtc.Ticks).Append('|');

                string key = sbKey.ToString();
                if (key == _cachedKey) return ApplyAging(_lastSnapshot);
                _cachedKey = key;

                AntigravitySnapshot? bestDone = null;
                for (int i = 0; i < limit; i++)
                {
                    var snap = ApplyAging(ParseTail(candidates[i].Path, candidates[i].WriteUtc));
                    if (snap.Phase == AntigravityPhase.Working) { _lastSnapshot = snap; return snap; }
                    if (snap.Phase == AntigravityPhase.Done && bestDone is null) bestDone = snap;
                }
                _lastSnapshot = bestDone ?? Empty;
                return _lastSnapshot;
            }
            catch { return ApplyAging(_lastSnapshot); }
        }
    }

    public void Dispose()
    {
        try
        {
            if (_watcher is not null)
            {
                _watcher.EnableRaisingEvents = false;
                _watcher.Dispose();
                _watcher = null;
            }
        }
        catch { }
    }

    private static AntigravitySnapshot ApplyAging(AntigravitySnapshot snap)
    {
        if (snap.LastActivityUtc == DateTime.MinValue || snap.Phase == AntigravityPhase.Idle) return Empty;
        var age = DateTime.UtcNow - snap.LastActivityUtc;
        if (snap.Phase == AntigravityPhase.Done && age > TimeSpan.FromSeconds(25)) return Empty;
        if (snap.Phase == AntigravityPhase.Working && age > TimeSpan.FromMinutes(3)) return Empty;
        return snap;
    }

    private static AntigravitySnapshot ParseTail(string path, DateTime fileWriteUtc)
    {
        const int tailBytes = 96 * 1024;
        string tailText;
        using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        {
            long start = Math.Max(0, fs.Length - tailBytes);
            fs.Seek(start, SeekOrigin.Begin);
            using var sr = new StreamReader(fs, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
            if (start > 0) sr.ReadLine();
            tailText = sr.ReadToEnd();
        }

        string focus = string.Empty, lastToolHint = string.Empty, lastToolName = string.Empty, modelLabel = string.Empty;
        string lastType = string.Empty, lastStatus = string.Empty, lastGenericContent = string.Empty;
        var steps = new List<AntigravityStep>();
        bool lastPlannerHadTools = false, lastPlannerHasContent = false;
        DateTime lastEventUtc = fileWriteUtc;

        foreach (var raw in tailText.Split('\n', StringSplitOptions.RemoveEmptyEntries))
        {
            string line = raw.Trim();
            if (line.Length < 2 || line[0] != '{') continue;
            try
            {
                using var doc = JsonDocument.Parse(line);
                var root = doc.RootElement;
                string type = root.TryGetProperty("type", out var tEl) ? tEl.GetString() ?? string.Empty : string.Empty;
                string status = root.TryGetProperty("status", out var sEl) ? sEl.GetString() ?? string.Empty : string.Empty;
                if (root.TryGetProperty("created_at", out var cEl) && cEl.ValueKind == JsonValueKind.String &&
                    DateTime.TryParse(cEl.GetString(), null, System.Globalization.DateTimeStyles.RoundtripKind, out var parsedDt))
                {
                    var utc = parsedDt.ToUniversalTime();
                    if (utc > lastEventUtc) lastEventUtc = utc;
                }
                if (root.TryGetProperty("model", out var mEl) && mEl.ValueKind == JsonValueKind.String)
                {
                    string m = mEl.GetString() ?? string.Empty;
                    if (!string.IsNullOrEmpty(m)) modelLabel = FormatModel(m);
                }
                lastType = type; lastStatus = status;

                if (type == "GENERIC")
                {
                    lastGenericContent = root.TryGetProperty("content", out var gEl) && gEl.ValueKind == JsonValueKind.String ? gEl.GetString() ?? string.Empty : string.Empty;
                    continue;
                }
                if (type == "USER_INPUT")
                {
                    lastPlannerHadTools = true; lastPlannerHasContent = false; lastToolName = string.Empty; lastGenericContent = string.Empty; focus = string.Empty;
                    continue;
                }
                if (type == "PLANNER_RESPONSE")
                {
                    bool hasTools = root.TryGetProperty("tool_calls", out var tcEl) && tcEl.ValueKind == JsonValueKind.Array && tcEl.GetArrayLength() > 0;
                    bool hasContent = root.TryGetProperty("content", out var contentEl) && contentEl.ValueKind == JsonValueKind.String && !string.IsNullOrWhiteSpace(contentEl.GetString());
                    lastPlannerHadTools = hasTools; lastPlannerHasContent = hasContent;
                    if (hasTools)
                    {
                        foreach (var tc in tcEl.EnumerateArray())
                        {
                            string toolName = tc.TryGetProperty("name", out var nEl) ? nEl.GetString() ?? string.Empty : string.Empty;
                            bool hasArgs = tc.TryGetProperty("args", out var argsEl) && argsEl.ValueKind == JsonValueKind.Object;
                            lastToolName = toolName;
                            if (toolName == "update_focus" && hasArgs && argsEl.TryGetProperty("focus", out var fEl))
                            {
                                string parsedFocus = UnwrapJsonString(fEl.GetString());
                                if (!string.IsNullOrWhiteSpace(parsedFocus)) focus = parsedFocus;
                            }
                            else if (toolName == "update_steps" && hasArgs && argsEl.TryGetProperty("steps", out var stEl))
                            {
                                var parsedSteps = ParseStepsJson(stEl.GetString());
                                if (parsedSteps.Count > 0) steps = parsedSteps;
                            }
                            else if (toolName == "run_command" && hasArgs && argsEl.TryGetProperty("toolSummary", out var sumEl))
                            {
                                string summary = UnwrapJsonString(sumEl.GetString());
                                if (!string.IsNullOrWhiteSpace(summary)) lastToolHint = summary;
                            }
                            else if (!string.IsNullOrEmpty(toolName) && toolName != "update_focus" && toolName != "update_steps")
                            {
                                lastToolHint = HumanizeToolName(toolName);
                            }
                        }
                    }
                }
            }
            catch { }
        }

        if (string.Equals(lastToolName, "swarm_wait", StringComparison.OrdinalIgnoreCase) ||
            lastGenericContent.Contains("Waiting for a message", StringComparison.OrdinalIgnoreCase) ||
            lastGenericContent.Contains("Waiting for any message", StringComparison.OrdinalIgnoreCase))
        {
            return Empty;
        }

        var effectiveTime = fileWriteUtc > lastEventUtc ? fileWriteUtc : lastEventUtc;
        AntigravityPhase phase = (lastType == "PLANNER_RESPONSE" && string.Equals(lastStatus, "DONE", StringComparison.OrdinalIgnoreCase) && !lastPlannerHadTools && lastPlannerHasContent)
            ? AntigravityPhase.Done
            : (!string.IsNullOrEmpty(lastType) ? AntigravityPhase.Working : AntigravityPhase.Idle);

        int doneCount = steps.Count(s => string.Equals(s.Status, "done", StringComparison.OrdinalIgnoreCase));
        int totalCount = steps.Count;
        string displayFocus = focus;
        if (string.IsNullOrWhiteSpace(displayFocus))
        {
            var activeStep = steps.FirstOrDefault(s => string.Equals(s.Status, "in_progress", StringComparison.OrdinalIgnoreCase));
            displayFocus = activeStep?.Title ?? lastToolHint;
        }
        if (phase == AntigravityPhase.Done)
            displayFocus = totalCount > 0 && doneCount >= totalCount ? "All steps done" : "Reply ready";
        else if (string.IsNullOrWhiteSpace(displayFocus))
            displayFocus = "Antigravity working";

        return new AntigravitySnapshot(phase, displayFocus, doneCount, totalCount, steps, modelLabel, effectiveTime);
    }

    private static string UnwrapJsonString(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return string.Empty;
        raw = raw.Trim();
        if (raw.Length >= 2 && raw[0] == '"' && raw[^1] == '"')
        {
            try { return JsonSerializer.Deserialize<string>(raw) ?? raw.Trim('"'); }
            catch { return raw.Trim('"'); }
        }
        return raw;
    }

    private static List<AntigravityStep> ParseStepsJson(string? raw)
    {
        var result = new List<AntigravityStep>();
        if (string.IsNullOrWhiteSpace(raw)) return result;
        try
        {
            using var doc = JsonDocument.Parse(raw);
            if (doc.RootElement.ValueKind != JsonValueKind.Array) return result;
            foreach (var el in doc.RootElement.EnumerateArray())
            {
                string title = el.TryGetProperty("title", out var t) ? t.GetString() ?? string.Empty : string.Empty;
                string status = el.TryGetProperty("status", out var s) ? s.GetString() ?? "pending" : "pending";
                if (!string.IsNullOrWhiteSpace(title)) result.Add(new AntigravityStep(title, status));
            }
        }
        catch { }
        return result;
    }

    private static string HumanizeToolName(string tool) => tool switch
    {
        "read_file" or "view_file" => "Reading files",
        "write_file" or "write_to_file" => "Writing file",
        "edit_file" or "replace_file_content" => "Editing code",
        "run_command" => "Running command",
        "search_web" => "Searching the web",
        "call_mcp_tool" => "Using MCP tools",
        "invoke_subagent" => "Starting subagent",
        _ => "Working"
    };

    private static string FormatModel(string model)
    {
        if (model.Contains("neon", StringComparison.OrdinalIgnoreCase)) return "Gemini Neon";
        if (model.Contains("helium", StringComparison.OrdinalIgnoreCase)) return "Gemini Helium";
        if (model.Contains("hydrogen", StringComparison.OrdinalIgnoreCase)) return "Gemini Hydrogen";
        if (model.Contains("carbon", StringComparison.OrdinalIgnoreCase)) return "Gemini Carbon";
        if (model.Contains("claude", StringComparison.OrdinalIgnoreCase)) return "Claude";
        return "Antigravity";
    }
}
