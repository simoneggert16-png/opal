# Opal for iOS — Voice & Visual iPhone Control (Gemini 4 Live + Helium)

**Opal for iOS** brings real-time voice control, spoken Gemini 4 Live replies, Dynamic Island Live Activities (`Listening`, `Working`, `Needs help`, `Muted`, `Paused`), and autonomous touch/swipe/typing/app control directly to your physical iPhone — powered by your own **Google Gemini API key** (\$0 OpenAI subscription required).

## Two Unsigned `.ipa` Builds (Built Automatically via GitHub Actions)

1. **`opal-ios-sideloadly-unsigned.ipa` (Recommended for Windows 11 + Free Apple ID)**
   - **Zero `NetworkExtension` entitlement** — signs cleanly with any **free Apple ID** in [Sideloadly](https://sideloadly.io/), AltStore, or SideStore on Windows 11.
   - Pair once with iPhone Developer Mode + free **[LocalDevVPN](https://apps.apple.com/us/app/localdevvpn/id6755608044)** from the App Store.
2. **`opal-ios-full-unsigned.ipa` (Paid Apple Developer Team / Xcode)**
   - Bundles the embedded `OpalTunnel` Packet Tunnel extension (`CellUseTunnel`) so no external VPN app is needed.

## Features
- **Gemini 4 Live (`models/gemini-4-live`)**: Full-duplex real-time 16 kHz voice input + 24 kHz spoken voice output (`Aoede`, `Puck`, `Kore`, `Fenrir`, `Charon`) over native `AVAudioEngine` (zero 150 MB WebRTC bloat).
- **Gemini 4 Helium (`gemini-4-helium`, `reasoning_effort = "none"`)**: Sub-second portrait UI grounding & multi-step control (`tap`, `swipe`, `scroll`, `type_text`, `press_home`, `open_spotlight`, direct `launch_app` for Clock/Spotify/Maps, plus 1s live Google Search grounding).
- **Dynamic Island Live Activity**: Shows live voice waveform bars, `Working` step progress, auto-expanding **`Needs help`** clarification cards before destructive/ambiguous actions, **`Muted`** indicator, and **30-reply history inbox**.
- **Non-Disruptive Mute Button**: Tap **Mute** while Opal is working to talk freely to friends without interrupting active iPhone tasks.
- **Obsidian Liquid Glass UI + Action Button Shortcut (`Start Opal`)**: Matches Opal for Windows 11.

## Quick Install on Windows 11 (Sideloadly + Free Apple ID)
1. Download `opal-ios-sideloadly-unsigned.ipa` from the latest **Opal iOS Build** workflow run on GitHub Actions.
2. Connect your iPhone (iOS 27, Developer Mode ON) to Windows 11 and sign/install via **Sideloadly**.
3. Install free **LocalDevVPN** from the App Store and switch it ON.
4. Open **Opal**, paste your **Google Gemini API key** (stored only in iPhone Keychain), complete the 6-digit Developer Mode pairing once, and tap **Start session**!

## Credits & License (Apache-2.0)
Built on the open-source work of:
- **[skydive-ios](https://github.com/JuanQuenga/skydive-ios)** by `@JuanQuenga` (Apache-2.0) — SwiftUI/Metal glass UI, Dynamic Island Live Activity, and session architecture
- **[cell-use](https://github.com/Raynan00/cell-use)** by `@Raynan00` — iOS phone control runtime & embedded local packet tunnel
- **[DeviceHub](https://github.com/JaviSoto/device-hub-ios)** by `@JaviSoto` (MIT) & **[idevice](https://github.com/jkcoxson/idevice)** by `@jkcoxson` — Rust iOS remote pairing & screen/input bridge
- **[DeskDive](https://github.com/lymvista/DeskDive)** by `@lymvista` (MIT OR Apache-2.0) — Opal desktop engine & Gemini 4 Live/Helium patterns

See `LICENSE`, `NOTICE`, and `THIRD_PARTY_NOTICES.md`.
