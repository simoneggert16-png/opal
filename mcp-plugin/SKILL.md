---
name: opal-deskdive-computer-use
description: Control and visually test native Windows 11 desktop applications at $0 API cost using DeskDive's local Rust MCP server (desktop_observe, desktop_act, overlay_annotate). Core engine originally created by @lymvista.
---

# Opal + DeskDive Local MCP Computer Use

Connects coding agents (Claude Code, OpenAI Codex, Cursor, Antigravity) to live Windows 11 desktop windows over local JSON-RPC stdio (`deskdive.exe mcp`).

## Workflow
1. **Observe (`desktop_observe`):** Capture a `147 ms` hardware DWM frame (`WDA_EXCLUDEFROMCAPTURE` hides Opal's HUD automatically) along with the current `(session_id, generation_id, seq, scene_revision)` envelope.
2. **Annotate (`overlay_annotate`):** Optionally highlight target UI bounds or labels on screen; pass `shapes: []` to clear.
3. **Act (`desktop_act`):** Submit normalized `[0..1]` clicks, drags, key chords, or Unicode text fenced by the observed `envelope`.
4. **Re-verify (`desktop_observe`):** Always inspect the resulting frame visually before declaring a UI check complete.
