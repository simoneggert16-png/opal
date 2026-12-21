# Microsoft Store Submission Package (Zero SmartScreen, $0 Individual Account)

Microsoft eliminated the $19 individual registration fee globally. Once published on the Microsoft Store, Microsoft signs the MSIX package with its own Store certificate — **0% Windows SmartScreen warnings** on every Windows 11 PC.

## 1. Free Registration (1-Time Human ID Check)
1. Go to **https://storedeveloper.microsoft.com** and sign in with a personal Microsoft Account.
2. Complete the free **Individual Developer** ID check (government photo ID + mobile selfie).
   - *Switzerland note:* Partner Center requires legal capacity (18+); if under 18, a parent/legal guardian registers the Partner Center account.
3. Reserve the app name **`Opal`** (or **`Opal — Dynamic Island`**) under **Partner Center → Apps and games → New product → MSIX or PWA app**.
4. Open **Product management → Product Identity** and copy your exact:
   - `Package/Identity/Name`
   - `Package/Identity/Publisher` (e.g. `CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`)
   - `Package/Properties/PublisherDisplayName`

## 2. Re-Pack MSIX with Your Official Partner Center Publisher CN (5 Seconds)
```powershell
powershell -ExecutionPolicy Bypass -File .\store\pack-msix.ps1 `
  -IdentityName "<YOUR_IDENTITY_NAME>" `
  -PublisherCn "<YOUR_PUBLISHER_CN>" `
  -PublisherDisplay "<YOUR_PUBLISHER_DISPLAY>" `
  -Version "1.4.6"
```
Upload the resulting `Opal-1.4.6.0-x64.msix` directly in **Partner Center → Packages** (note: Microsoft Store signs the uploaded MSIX automatically; do **not** self-sign before upload).

## 3. Ready-to-Paste Store Listing Copy
- **Category:** Productivity / Utilities & tools
- **Price:** Free (`$0.00`)
- **Privacy Policy URL:** `https://opalbridge.ch/docs`
- **Website:** `https://opalbridge.ch`
- **Support URL:** `https://github.com/simoneggert16-png/opal/issues`
- **Short Description:**
  > Open-source 60 FPS Liquid Glass Dynamic Island & AI computer-use assistant for Windows 11 — with $0 local MCP/Ollama modes and optional BYOK Gemini Live voice.
- **Restricted Capability Justification (`runFullTrust`):**
  > Opal is a Win32/.NET 10 desktop productivity utility and local MCP automation bridge (powered by open-source DeskDive by @lymvista) that requires `runFullTrust` to render its top-of-screen Dynamic Island, read Windows SMTC media controls, and execute user-initiated mouse/keyboard accessibility automation across native desktop windows.
- **Store Icon (`300x300` PNG):** `OpalStorePackage\StoreIcon_300x300.png`
