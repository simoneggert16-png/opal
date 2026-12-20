# Opal & DeskDive — Systems Architecture

> Core Rust engine (`deskdive-core/`) originally created by **[`@lymvista`](https://github.com/lymvista/DeskDive)** (`MIT OR Apache-2.0`).

## 1. Two-Layer Native Topology

Opal intentionally avoids Electron/Chromium shells by splitting interactive HUD rendering from OS automation across two lightweight native processes communicating over append-only JSONL telemetry (`~/.config/deskdive/logs/session.jsonl`) and UTF-8 standard input pipes:

1. **Layer 1 — `opal-hud` (`.NET 10` WPF, `PerMonitorV2`, `WS_EX_NOACTIVATE`):**
   - Renders the Smoked-Obsidian Liquid Glass Dynamic Island at the top center of the primary display (`60 FPS` `CompositionTarget.Rendering` loop).
   - Never steals focus (`WM_MOUSEACTIVATE -> MA_NOACTIVATE`), allowing seamless click interactions while working inside IDEs or creative software.
   - Samples live desktop pixels behind the capsule (`LiquidBackdropSampler.cs`) and applies convex-lens barrel refraction + luminance-adaptive smoked glass tinting (`alpha 196..246`).
   - Integrates capsule width, height, corner radius, vertical slide, and Dual-Island Split geometry using critical-damped ODE springs (`SpringValue.cs`, `k = 310, d = 26`).
   - Hooks Windows `GlobalSystemMediaTransportControlsSessionManager` (SMTC) for live Spotify/media playback, `SHQueryUserNotificationState` + monitor bounds for DirectX fullscreen game hiding, and `WH_MOUSE_LL` (`XBUTTON1`) for 1-tap voice/interrupt.

2. **Layer 2 — `deskdive-core` (`Rust 1.89`, `~17.1 MB` single binary):**
   - **`desktop::win32`:** `PerMonitorV2` virtual-desktop geometry mapper (`0.0 px` cursor drift across mixed `1.0×` and `2.0×` DPI displays), `MOUSEEVENTF_VIRTUALDESK` `SendInput` injection, detached `ShellExecuteW` fast-launcher (`< 15 ms`), and `147 ms` GDI/DWM screen capture with `WDA_EXCLUDEFROMCAPTURE` self-hiding and direct `CF_DIB` Windows clipboard writes.
   - **`control::owner` & `gate`:** Monotonic `(generation_id, seq, scene_revision)` action fencing. Any physical mouse movement or `2× Escape` invalidates the active generation within `10.74 ms`. Destructive actions pass through confirmation gates and 4-tier autonomy enforcement (`Manual`, `Safe`, `Auto`, `Turbo`).
   - **`models::brain::gemini_live` & `skydive`:** Bidirectional 24 kHz WebSocket voice transport with WebSocket `1008` `sessionResumption` recovery, Windows audio endpoint classification (`0%` open-speaker self-echo vs. `100 ms` headphone barge-in), `stay_silent` Ambient Room Shield, and decoupled visual motor execution.
   - **`models::brain::agent_bridge`:** Discovers local coding/knowledge CLIs (`agy`, `claude`, `codex`, `gemini`) and invokes them headlessly via Win32 `CREATE_NO_WINDOW (0x08000000)` pipes with zero terminal window popups.
   - **`mcp`:** Line-delimited JSON-RPC stdio MCP server (`desktop_observe`, `desktop_act`, `overlay_annotate`, `session_status`, `session_resume`, `session_stop`) enabling `$0` local computer use for external coding agents.
