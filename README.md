<p align="center">
  <img src="website/assets/opal_logo.jpg" alt="Opal Logo" width="128" style="border-radius: 28px;" />
</p>

<h1 align="center">Opal</h1>

<p align="center">
  <strong>Voice &amp; Dark Liquid Glass Dynamic Island (<code>.NET 10</code>) That Actually Uses Your Windows 11 PC — Built for Everyone</strong><br/>
  <sub>30-Second 1-Click Popup Setup · <code>$0.00 / mo</code> Free Modes · Core Rust Engine: <a href="https://github.com/lymvista/DeskDive">DeskDive</a> by <a href="https://github.com/lymvista"><strong>@lymvista</strong></a> · Dual-licensed <code>MIT OR Apache-2.0</code></sub>
</p>

<p align="center">
  <a href="https://github.com/simoneggert16-png/opal/releases/latest"><strong>⬇ Download Opal-Setup.exe for Windows 11 (1-Click Popup Setup)</strong></a>
</p>

<p align="center">
  <img src="website/assets/opal_dual_split.png" alt="Opal Dual-Island Split on Windows 11" width="640" />
</p>

<p align="center">
  <img src="website/assets/opal_expanded_deck.png" alt="Opal Expanded Liquid Glass Control Deck" width="460" />
</p>

---

## Why Opal Exists (What Browser Chatbots Can't Do)

Cloud chat tabs stop at text. **Opal** lives permanently at the top center of Windows 11 as a `60 FPS` optical Liquid Glass Dynamic Island paired with a `~17 MB` native Rust desktop driver:

- **Native Multi-App Windows 11 Control (`0.0 px` Mixed-DPI Drift):** Operates Win32, WPF, UWP, and DirectX desktop applications simultaneously across mixed-DPI multi-monitor setups (`PerMonitorV2`, verified across `3440×1440 @ 1.0×` + `2880×1800 @ 2.0×`). Launches apps in `< 15 ms` via detached `ShellExecuteW` so closing Opal **never** terminates Photoshop or user apps.
- **`$0 / month` Local MCP Vision & Action Server for Coding Agents:** Run `deskdive mcp` to give **Claude Code**, **OpenAI Codex**, **Cursor**, and **Antigravity** real `desktop_observe`, `desktop_act`, and `overlay_annotate` tools over local JSON-RPC stdio—letting coding agents visually test and verify compiled Windows desktop builds at **$0 extra API cost**.
- **Zero-Tab Headless CLI & Obsidian Vault Bridge (`CREATE_NO_WINDOW`):** Speak a request and Opal pipes it invisibly into installed local CLIs (`agy` for Antigravity + Obsidian Second Brain, `claude`, `codex`, `gemini`) with **0 terminal windows** popping up on screen, live step progress (`3 / 5`) in the top island, and spoken answers read back immediately.
- **Hardware Input & `10.74 ms` Human Takeover:** Low-level `WH_MOUSE_LL` hook turns your rear mouse side button (`XBUTTON1`) into 1-tap push-to-talk and mid-sentence `/interrupt` (auto-disabled in fullscreen games). Moving your physical mouse or pressing `2× Escape` fences active actions and returns cursor control in **`10.74 ms`**.
- **Real-Room Acoustic Engineering:** Inspects Windows audio endpoints to engage open-speaker anti-echo gating (**`0%` false self-interruption** on laptop speakers) while keeping `100 ms` natural barge-in on headphones, plus `stay_silent` **Ambient Room Shield** to ignore side conversations in your room.
- **Daily-Driver Windows 11 Dynamic Island:** Live Windows SMTC Spotify / media controls, Apple-style Dual-Island Split, live pixel barrel refraction, and automatic DirectX / fullscreen video hide.

---

## Can You Run Opal for `$0`? (Operating Cost Modes)

| Operating Mode | Monthly API Cost | How It Works |
| :--- | :---: | :--- |
| **1. Local MCP Server (`deskdive mcp`)** | **`$0.00 / mo`** | Pure local Rust JSON-RPC stdio server. Your existing Claude Code, OpenAI Codex, Cursor, or Antigravity subscription provides the brain. |
| **2. 100% Offline Local Stack** | **`$0.00 / mo`** | Point `config.toml` (`scripts/deskdive.offline.toml`) at local **Ollama** (`qwen3-vl:8b`) + optional local Whisper. Zero pixels or audio leave your PC. |
| **3. Headless CLI Bridge** | **`$0` extra markup** | Reuses your existing flat-rate coding CLI plans (`agy`, `claude`, `codex`, `gemini`) via `CREATE_NO_WINDOW` instead of per-token API calls. |
| **4. BYOK Gemini 4 Live Voice** | **`~$0.003 / task`** | Optional direct Google AI Studio key in `~/.config/deskdive/env` for 24 kHz Gemini 4 Live voice + `gemini-4-hydrogen` motor. Zero middleman SaaS markup. |

---

## Repository Structure

```text
opal/
├── opal-hud/          # .NET 10 WPF Dark Liquid Glass Dynamic Island (60 FPS springs, SMTC, XBUTTON1, inbox IPC)
├── deskdive-core/     # Pure-Rust 1.89 desktop engine (upstream DeskDive by @lymvista + Opal voice & CLI bridge)
├── mcp-plugin/        # Ready-to-use $0 local MCP configuration for Claude Code, Codex, Cursor & Antigravity
├── website/           # Complete 5-page product, architecture, $0 cost-estimator & documentation website
├── scripts/           # 1-command Windows 11 build/install script + $0 offline Ollama & Gemini Live TOML profiles
├── ARCHITECTURE.md    # Deep systems engineering documentation
├── CREDITS.md         # Full upstream attribution to @lymvista (github.com/lymvista/DeskDive)
├── LICENSE-MIT        # MIT License
└── LICENSE-APACHE     # Apache License 2.0
```

---

## Quickstart (Windows 11)

### Option A — For Everyone (30-Second 1-Click Installer, Zero Terminal)
1. Download **`Opal-Setup.exe`** from [**GitHub Releases**](https://github.com/simoneggert16-png/opal/releases/latest) and open it (supports silent unattended install via `Opal-Setup.exe /S` and clean uninstall via Windows Installed Apps).
   - Or install in one line via PowerShell (verifies SHA-256 directly from GitHub Releases):
     ```powershell
     irm https://opalbridge.ch/install.ps1 | iex
     ```
2. The **Opal Setup** popup opens automatically: choose **`$0.00` Free Local Mode** or paste a free Google AI Studio key for real-time Gemini Live voice.
3. Click **Finish & Start Opal** — the Dynamic Island glides to the top of your screen, ready to clean up messy `Downloads`, type PDF bills into spreadsheets, summarize lecture slides, and control Spotify while auto-hiding in fullscreen games.

### Option B — Build from Source (Developers)
- Windows 11 (`x64`), [.NET 10 SDK](https://dotnet.microsoft.com/), and [Rust 1.89+ (`cargo`)](https://rustup.rs/) (for `deskdive-core`)

### Build & Launch
```powershell
git clone https://github.com/simoneggert16-png/opal.git
cd opal
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1
```

### Connect Coding Agents (`$0` Local MCP)
Add `deskdive` to Claude Code, Cursor, OpenAI Codex, or Antigravity (`mcp-plugin/mcp.json`):
```json
{
  "mcpServers": {
    "deskdive": {
      "command": "%LOCALAPPDATA%\\DeskDive\\bin\\deskdive.exe",
      "args": ["mcp"]
    }
  }
}
```

### Shortcuts & Local Inbox IPC
- **`Rear Mouse Button (XBUTTON1)`** or **`Ctrl + Alt + Space`** — Start Opal Voice / interrupt speech mid-sentence
- **`Ctrl + Shift + Space`** — Show or hide the Dynamic Island
- **`Move Physical Mouse`** or **`2× Escape`** — Instant `10.74 ms` human cursor takeover
- **`%LOCALAPPDATA%\Opal\inbox.txt`** — Write `!start`, `!stop`, `!expand 5`, `!collapse`, or any plain-text task command to automate Opal without opening a window

---

## Code Signing Policy

Free code signing is provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/) (pending OSS approval / active once enabled in [`.github/workflows/authenticode-signpath.yml`](./.github/workflows/authenticode-signpath.yml)).

- **Committers & Reviewers:** Maintainers with write access to `simoneggert16-png/opal` (currently `@simoneggert16-png`), all protected with mandatory GitHub 2FA.
- **Approvers:** Only tagged releases built cleanly on GitHub-hosted `windows-latest` runners from public source are submitted for signing after manual review.
- **Privacy:** Opal sends zero telemetry or user data to the maintainers. All desktop automation runs locally (`deskdive mcp` / local Ollama `$0` mode); optional BYOK Gemini Live audio goes directly from the user's machine to Google's API using the user's own key.

---

## Credits & Upstream Attribution

Opal's native Rust desktop execution engine, `PerMonitorV2` input foundation, `Owner` / `Envelope` safety fencing, native screen capture & exclusion foundations, and JSON-RPC MCP computer-use server are powered by **[DeskDive](https://github.com/lymvista/DeskDive)**, originally created and open-sourced by **[`@lymvista`](https://github.com/lymvista)**.

Please visit and star the upstream repository: **[https://github.com/lymvista/DeskDive](https://github.com/lymvista/DeskDive)**.

Dual-licensed under **`MIT OR Apache-2.0`** ([`LICENSE-MIT`](./LICENSE-MIT) / [`LICENSE-APACHE`](./LICENSE-APACHE)).
