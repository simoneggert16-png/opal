using System.IO;
using System.Text;
using System.Text.Json;
using Opal.Services;
using Xunit;

namespace Opal.Tests;

public sealed class OpalBridgeTests : IDisposable
{
    private readonly string _tempDir;
    private readonly string _logPath;

    public OpalBridgeTests()
    {
        _tempDir = Path.Combine(Path.GetTempPath(), $"opal_bridge_test_{Guid.NewGuid():N}");
        Directory.CreateDirectory(_tempDir);
        _logPath = Path.Combine(_tempDir, "session.jsonl");
    }

    public void Dispose()
    {
        try
        {
            if (Directory.Exists(_tempDir))
                Directory.Delete(_tempDir, recursive: true);
        }
        catch { }
    }

    private OpalBridge CreateBridge(bool silentReplies = false)
    {
        var prefs = new OpalBehaviorSettings
        {
            KeepMouseFree = false,
            SilentReplies = silentReplies,
            AutoEscalateHardTasks = true,
            ShowLatencyChip = true
        };
        return new OpalBridge(_logPath, configPath: Path.Combine(_tempDir, "config.toml"), behaviorSettings: prefs, startWatcher: false);
    }

    private static void FeedEvent(OpalBridge bridge, string eventName, string payloadJson = "{}")
    {
        using var doc = JsonDocument.Parse(payloadJson);
        List<Action>? notifications = null;
        bridge.ProcessSessionEventLocked(eventName, doc.RootElement, ref notifications);
        if (notifications is not null)
        {
            foreach (var a in notifications) a();
        }
    }

    [Theory]
    [InlineData("nein", true)]
    [InlineData("Nein!", true)]
    [InlineData("stopp", true)]
    [InlineData("Stopp, bitte", true)]
    [InlineData("halt", true)]
    [InlineData("abbruch", true)]
    [InlineData("abbrechen", true)]
    [InlineData("nicht klicken", true)]
    [InlineData("no", true)]
    [InlineData("No, wait", true)]
    [InlineData("stop", true)]
    [InlineData("cancel", true)]
    [InlineData("abort", true)]
    [InlineData("don't", true)]
    [InlineData("don’t do that", true)]
    [InlineData("dont", true)]
    [InlineData("wait", true)]
    [InlineData("non", true)]
    [InlineData("arrête", true)]
    [InlineData("arrete", true)]
    [InlineData("arrêter", true)]
    [InlineData("annule", true)]
    [InlineData("annuler", true)]
    [InlineData("  \"Stop!\" ", true)]
    [InlineData("nothing to see", false)]
    [InlineData("notebook", false)]
    [InlineData("notable update", false)]
    [InlineData("open chrome", false)]
    [InlineData("okay let's go", false)]
    [InlineData("", false)]
    [InlineData("   ", false)]
    public void IsSpokenAbortOrDeny_MatchesDeEnFrStandaloneOrLeadingTokens(string transcript, bool expected)
    {
        Assert.Equal(expected, OpalBridge.IsSpokenAbortOrDeny(transcript));
    }

    [Theory]
    [InlineData("gemini_live_speech_start", "{}")]
    [InlineData("gemini_live_user_heard", "{\"text\":\"hello\"}")]
    [InlineData("web_search_start", "{\"query\":\"weather\"}")]
    [InlineData("agent_bridge_start", "{\"prompt\":\"fix bug\"}")]
    [InlineData("antigravity_bridge_start", "{\"prompt\":\"build\"}")]
    [InlineData("skydive_task_start", "{\"goal\":\"click submit\"}")]
    [InlineData("skydive_quick_action_start", "{\"kind\":\"click\"}")]
    [InlineData("skydive_fast_launch", "{\"target\":\"chrome\"}")]
    [InlineData("gemini_live_barge_in", "{}")]
    [InlineData("manual_speech_interrupt", "{}")]
    [InlineData("gemini_live_busy_voice_barge_in", "{}")]
    [InlineData("agent_bridge_voice_barge_in", "{}")]
    [InlineData("skydive_voice_barge_in", "{}")]
    public void ClearTurnReply_ResetsStaleReplyOnEveryTurnResetEvent(string eventName, string payloadJson)
    {
        using var bridge = CreateBridge();
        FeedEvent(bridge, "web_search_complete", "{\"reply\":\"Old cached answer\"}");
        Assert.Equal("Old cached answer", bridge.GetSnapshotForTesting().LastReplyText);

        FeedEvent(bridge, eventName, payloadJson);
        Assert.Equal(string.Empty, bridge.GetSnapshotForTesting().LastReplyText);
    }

    [Fact]
    public void SendTextCommandAndStop_ClearReplyAndResetActiveAgentLabel()
    {
        using var bridge = CreateBridge();
        FeedEvent(bridge, "agent_bridge_start", "{\"agent_label\":\"Claude Code\",\"prompt\":\"inspect\"}");
        Assert.Equal("Claude Code", bridge.ActiveAgentLabelForTesting);

        FeedEvent(bridge, "agent_bridge_complete", "{\"reply\":\"Done analyzing\"}");
        Assert.Equal("Done analyzing", bridge.GetSnapshotForTesting().LastReplyText);

        bridge.SendTextCommand("open notepad");
        Assert.Equal(string.Empty, bridge.GetSnapshotForTesting().LastReplyText);

        FeedEvent(bridge, "skydive_task_start", "{\"goal\":\"move window\"}");
        Assert.Equal("Agent", bridge.ActiveAgentLabelForTesting);

        FeedEvent(bridge, "agent_bridge_start", "{\"agent_label\":\"Codex\"}");
        Assert.Equal("Codex", bridge.ActiveAgentLabelForTesting);
        long beforeStop = bridge.SessionEpochForTesting;
        bridge.Stop(synchronous: true);
        Assert.True(bridge.SessionEpochForTesting > beforeStop);
        Assert.Equal("Agent", bridge.ActiveAgentLabelForTesting);
        Assert.Equal(string.Empty, bridge.GetSnapshotForTesting().LastReplyText);
    }

    [Fact]
    public void HandleConsoleLine_IgnoresStaleEpochAndAvoidsGenericErrorFalsePositive()
    {
        using var bridge = CreateBridge();
        long currentEpoch = bridge.SessionEpochForTesting;

        // Generic stderr line with "Error:" (no auth/key failure) must NOT trigger API key error
        bridge.HandleConsoleLine(null, currentEpoch, "Error: temporary audio glitch at port 4012", isStderr: true);
        Assert.NotEqual(VoicePhase.Error, bridge.GetSnapshotForTesting().Phase);

        // Stale epoch auth error must be ignored
        bridge.HandleConsoleLine(null, currentEpoch - 1, "HTTP 401 Unauthorized", isStderr: true);
        Assert.NotEqual(VoicePhase.Error, bridge.GetSnapshotForTesting().Phase);

        // Current epoch auth error patterns DO trigger VoicePhase.Error
        foreach (string authLine in new[]
        {
            "Missing environment variable GEMINI_API_KEY",
            "HTTP 401 Unauthorized",
            "Status 403 Forbidden",
            "API_KEY_INVALID in response",
            "invalid api key supplied"
        })
        {
            using var b = CreateBridge();
            b.HandleConsoleLine(null, b.SessionEpochForTesting, authLine, isStderr: true);
            Assert.Equal(VoicePhase.Error, b.GetSnapshotForTesting().Phase);
        }
    }

    [Fact]
    public void JsonlTailer_SkipsOversizedLineOver2MbAndParsesNextLine()
    {
        using var bridge = CreateBridge();

        // Build a single JSONL line slightly larger than 2 MB followed by a valid event line.
        const int bigPayloadBytes = 2 * 1024 * 1024 + 4096;
        using (var fs = new FileStream(_logPath, FileMode.Create, FileAccess.Write, FileShare.Read))
        {
            byte[] prefix = Encoding.UTF8.GetBytes("{\"event\":\"oversized_blob\",\"data\":\"");
            fs.Write(prefix, 0, prefix.Length);
            byte[] filler = new byte[64 * 1024];
            Array.Fill(filler, (byte)'x');
            int written = 0;
            while (written < bigPayloadBytes)
            {
                int chunk = Math.Min(filler.Length, bigPayloadBytes - written);
                fs.Write(filler, 0, chunk);
                written += chunk;
            }
            byte[] suffix = Encoding.UTF8.GetBytes("\"}\n{\"event\":\"web_search_complete\",\"details\":{\"reply\":\"Recovered after 2MB line\",\"latency_ms\":87}}\n");
            fs.Write(suffix, 0, suffix.Length);
        }

        bridge.PollSessionLogForTesting();

        var snap = bridge.GetSnapshotForTesting();
        Assert.Equal("Recovered after 2MB line", snap.LastReplyText);
        Assert.Equal(87, snap.LastToolLatencyMs);
    }

    [Fact]
    public void JsonlTailer_HandlesLogTruncationAndReadsFreshEvents()
    {
        using var bridge = CreateBridge();

        File.WriteAllText(_logPath, "{\"event\":\"web_search_complete\",\"details\":{\"reply\":\"First message with padding 01234567890123456789\"}}\n");
        bridge.PollSessionLogForTesting();
        Assert.Equal("First message with padding 01234567890123456789", bridge.GetSnapshotForTesting().LastReplyText);
        long firstOffset = bridge.LogOffsetForTesting;
        Assert.True(firstOffset > 50);

        // Rotate/truncate to a shorter file
        File.WriteAllText(_logPath, "{\"event\":\"web_search_complete\",\"details\":{\"reply\":\"Fresh\"}}\n");
        bridge.PollSessionLogForTesting();
        Assert.Equal("Fresh", bridge.GetSnapshotForTesting().LastReplyText);
    }

    [Fact]
    public void ConfirmationAndTalkHotkey_BringsConfirmationForwardInsteadOfToggling()
    {
        using var bridge = CreateBridge();
        int broughtForwardCount = 0;
        bridge.BringConfirmationForwardRequested += () => broughtForwardCount++;

        FeedEvent(bridge, "review_requested", "{\"review_id\":42,\"summary\":\"Delete draft file\",\"timeout_ms\":10000}");
        var snap = bridge.GetSnapshotForTesting();
        Assert.Equal(VoicePhase.Confirming, snap.Phase);
        Assert.Equal((ulong)42, snap.PendingReviewId);
        Assert.Equal("Delete draft file", snap.PendingReviewSummary);
        Assert.NotNull(snap.PendingReviewDeadlineUtc);

        // Talk hotkey must NOT toggle or interrupt — must raise BringConfirmationForwardRequested
        bridge.InterruptOrToggle();
        Assert.Equal(1, broughtForwardCount);
        Assert.Equal(VoicePhase.Confirming, bridge.GetSnapshotForTesting().Phase);
        Assert.Equal((ulong)42, bridge.GetSnapshotForTesting().PendingReviewId);

        // Spoken DE abort denies the pending review immediately
        FeedEvent(bridge, "gemini_live_user_heard", "{\"text\":\"Nein\"}");
        var afterDeny = bridge.GetSnapshotForTesting();
        Assert.Null(afterDeny.PendingReviewId);
        Assert.Equal(VoicePhase.Listening, afterDeny.Phase);
    }

    [Fact]
    public void PauseTransitions_SetAndImmediatelyClearIsPaused()
    {
        using var bridge = CreateBridge();

        FeedEvent(bridge, "takeover_pause", "{\"reason\":\"User grabbed mouse\"}");
        Assert.True(bridge.GetSnapshotForTesting().IsPaused);
        Assert.Equal(VoicePhase.Paused, bridge.GetSnapshotForTesting().Phase);

        FeedEvent(bridge, "session_state_change", "{\"to\":\"Listening\"}");
        Assert.False(bridge.GetSnapshotForTesting().IsPaused);
        Assert.Equal(VoicePhase.Listening, bridge.GetSnapshotForTesting().Phase);

        FeedEvent(bridge, "session_state_change", "{\"to\":\"Paused\"}");
        Assert.True(bridge.GetSnapshotForTesting().IsPaused);

        FeedEvent(bridge, "session_state_change", "{\"to\":\"Running\"}");
        Assert.False(bridge.GetSnapshotForTesting().IsPaused);
        Assert.Equal(VoicePhase.Executing, bridge.GetSnapshotForTesting().Phase);

        FeedEvent(bridge, "session_state_change", "{\"to\":\"Paused\"}");
        Assert.True(bridge.GetSnapshotForTesting().IsPaused);

        FeedEvent(bridge, "session_state_change", "{\"to\":\"Idle\"}");
        Assert.False(bridge.GetSnapshotForTesting().IsPaused);
    }

    [Fact]
    public void LatencyTelemetry_ParsesExplicitLatencyAndStopwatchFallbackAndIgnoresHighlightDisplayDuration()
    {
        using var bridge = CreateBridge();

        // Explicit latency_ms on tool_result
        FeedEvent(bridge, "tool_result", "{\"tool\":\"click\",\"duration_ms\":134}");
        var snap1 = bridge.GetSnapshotForTesting();
        Assert.Equal(134, snap1.LastToolLatencyMs);
        Assert.Equal("click", snap1.LastToolName);

        // screen_highlight display duration_ms (6500) must NOT overwrite latency when latency_ms is absent
        FeedEvent(bridge, "screen_highlight", "{\"pixel_x\":10,\"pixel_y\":20,\"width\":100,\"height\":40,\"duration_ms\":6500,\"label\":\"Save\"}");
        Assert.Equal(134, bridge.GetSnapshotForTesting().LastToolLatencyMs);

        // screen_highlight with explicit latency_ms DOES update latency
        FeedEvent(bridge, "screen_highlight", "{\"pixel_x\":10,\"pixel_y\":20,\"width\":100,\"height\":40,\"duration_ms\":6500,\"latency_ms\":48,\"label\":\"Save\"}");
        Assert.Equal(48, bridge.GetSnapshotForTesting().LastToolLatencyMs);

        // Stopwatch fallback between tool_start and tool_result without duration_ms
        FeedEvent(bridge, "tool_start", "{\"tool\":\"type_text\"}");
        Thread.Sleep(25);
        FeedEvent(bridge, "tool_result", "{\"tool\":\"type_text\"}");
        var snapFallback = bridge.GetSnapshotForTesting();
        Assert.Equal("type_text", snapFallback.LastToolName);
        Assert.True(snapFallback.LastToolLatencyMs >= 15, $"Expected >=15ms elapsed latency, got {snapFallback.LastToolLatencyMs}");
    }

    [Fact]
    public void SilentReplies_SkipsSpeakingPhaseAndPublishesReplyImmediately()
    {
        using var bridge = CreateBridge(silentReplies: true);

        FeedEvent(bridge, "web_search_complete", "{\"reply\":\"Silent caption ready\"}");
        var snap = bridge.GetSnapshotForTesting();
        Assert.Equal(VoicePhase.Listening, snap.Phase);
        Assert.Equal("Silent caption ready", snap.LastReplyText);

        FeedEvent(bridge, "gemini_live_speaking", "{}");
        Assert.Equal(VoicePhase.Listening, bridge.GetSnapshotForTesting().Phase);
    }
}
