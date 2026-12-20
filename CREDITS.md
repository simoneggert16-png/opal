# Credits & Upstream Attribution

## Original Core Engine — DeskDive by `@lymvista`

Opal's native Rust desktop execution engine (`deskdive-core/`), `PerMonitorV2` input foundation, `Owner` / `Envelope` generation fencing, screen capture & exclusion architecture, and local JSON-RPC MCP computer-use server are built directly upon **DeskDive**, originally created and open-sourced by **`@lymvista`**:

- **Original Creator:** [`@lymvista`](https://github.com/lymvista)
- **Upstream Repository:** [https://github.com/lymvista/DeskDive](https://github.com/lymvista/DeskDive)
- **Upstream Documentation:** [https://lymvista.github.io/DeskDive/](https://lymvista.github.io/DeskDive/)
- **License:** Dual-licensed under `MIT OR Apache-2.0` (copyright notices and both license texts are preserved in [`LICENSE-MIT`](./LICENSE-MIT), [`LICENSE-APACHE`](./LICENSE-APACHE), and [`deskdive-core/`](./deskdive-core/)).

---

## Opal HUD & Windows 11 Extensions

Built on top of `@lymvista`'s DeskDive foundation, this repository adds:

1. **`opal-hud/` (`.NET 10` WPF Dark Liquid Glass Dynamic Island for Windows 11):**
   - Smoked-obsidian optical glass capsule sampling and refracting live desktop pixels (`LiquidBackdropSampler`)
   - 60 FPS critical-damped spring physics (`SpringValue`, `k = 310, d = 26`) with `WS_EX_NOACTIVATE` zero-focus-steal windowing
   - Live Windows SMTC media transport (Spotify / browser playback) + Apple-style Dual-Island Split with live agent step telemetry
   - Low-level `WH_MOUSE_LL` rear mouse side button (`XBUTTON1`) 1-tap push-to-talk & mid-speech `/interrupt`
   - Automatic DirectX / fullscreen video hide (`SHQueryUserNotificationState` + monitor bounds watcher)
   - Scriptable zero-window local command inbox (`%LOCALAPPDATA%\Opal\inbox.txt`)
2. **`deskdive-core/` Extensions:**
   - Bidirectional 24 kHz Gemini 4 Live voice transport with WebSocket `1008` `sessionResumption`, Windows audio endpoint speaker anti-echo (`0%` false self-barge-in), and `stay_silent` Ambient Room Shield
   - Zero-LLM `< 15 ms` detached Win32 `ShellExecuteW` app fast-launcher (ensures user apps never close on exit)
   - `147 ms` native DWM PNG + `CF_DIB` clipboard screenshot capture
   - Universal `CREATE_NO_WINDOW` Headless CLI Agent Bridge (`agent_bridge.rs`) for **Antigravity** (Obsidian Vault), **Claude Code**, **OpenAI Codex**, and **Gemini CLI**, governed by a 4-tier autonomy gate (`Manual`, `Safe`, `Auto`, `Turbo`)
3. **`website/`:**
   - Self-contained 5-page product, architecture, `$0` cost-calculator, and documentation website.

All Opal additions in this repository are released under the same dual **`MIT OR Apache-2.0`** license terms.
