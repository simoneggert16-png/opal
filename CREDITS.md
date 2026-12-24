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
4. **`opal-ios/` (Opal for iOS — SwiftUI, Metal Liquid Glass, Dynamic Island & Gemini 4 Live + Helium):**
   - Built upon **[skydive-ios](https://github.com/JuanQuenga/skydive-ios)** by [`@JuanQuenga`](https://github.com/JuanQuenga) (`Apache-2.0`), **[cell-use](https://github.com/Raynan00/cell-use)** by [`@Raynan00`](https://github.com/Raynan00), **[DeviceHub](https://github.com/JaviSoto/device-hub-ios)** by [`@JaviSoto`](https://github.com/JaviSoto) (`MIT`), and **[idevice](https://github.com/jkcoxson/idevice)** by [`@jkcoxson`](https://github.com/jkcoxson).
   - Replaces OpenAI WebRTC/OAuth with direct native **Google Gemini 4 Live (`models/gemini-4-live`) + Gemini 4 Helium (`gemini-4-helium`, `reasoning_effort = "none"`)**, pure Apple `AVAudioEngine` duplex voice + spoken replies, non-disruptive Mute button, Obsidian Liquid Glass UI, and dual unsigned `.ipa` builds (`OpalSideload` for Free Apple ID + LocalDevVPN, `OpalFull` with embedded `OpalTunnel`). Copyright notices and full upstream license texts are preserved in [`opal-ios/LICENSE`](./opal-ios/LICENSE), [`opal-ios/NOTICE`](./opal-ios/NOTICE), and [`opal-ios/THIRD_PARTY_NOTICES.md`](./opal-ios/THIRD_PARTY_NOTICES.md).

All Opal additions in this repository are released under the same dual **`MIT OR Apache-2.0`** license terms.
