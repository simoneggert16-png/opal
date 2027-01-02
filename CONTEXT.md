# Live Context — OpalRepo

> Automatisch gepflegt von allen Agents • **Letztes Update:** `2027-01-02 11:14:53` • **Agent:** `Antigravity` • **Chat:** `e7b9e0d0-0642-4242-963f-7bc11a44e7a0`

## ⚡ Aktueller Stand

Wave 1 + Wave 2 complete! C# xUnit suite 156/156 PASSED (0 warnings), win-x64/win-arm64/win-x86 + OpalReleaseStudio all 0 warnings. Full Rust cargo test suite currently running after fixing 1 dead_code warning and 2 test-fixture lines.

## 📂 Wichtige Dateien & Pfade

- deskdive-core/src/control/gate.rs
- deskdive-core/src/control/instant.rs
- deskdive-core/src/control/motion.rs
- deskdive-core/src/control/native.rs
- deskdive-core/src/control/work.rs
- deskdive-core/src/control/owner.rs
- deskdive-core/src/control/owner/dialogue.rs
- deskdive-core/src/control/owner/review.rs
- deskdive-core/src/control/owner/feedback.rs
- deskdive-core/src/interactive.rs
- deskdive-core/src/models/verify/mod.rs
- deskdive-core/src/models/motor/mod.rs
- deskdive-core/src/mcp.rs

## 📝 Letzte Änderungen

- Fixed all 5 integration-suite contracts discovered via `--no-fail-fast`: MCP `take_screenshot` security block, Gemini Live `target` OpenAPI schema + `Direct` `required:[point]`, `OsThenVlx` desktop-sized (>=320x240) zero-delta gate, `chat.rs` Gemini-scoped honesty refusal & desktop-sized zero-delta guard, and `issue19_responses_suite` 1280px downscale expectation.
- Aligned `select all` and `forward` browser-scoped shortcut rules in `control/instant.rs` with `control_suite.rs` live-focus recheck invariants; running full Rust integration test suite now.
- Fixed `#[cfg(test)]` on `gate::summary` (0 lib warnings) and updated `tests/control_support.rs` for new `ControlConfig` fields and `Target::Node(_)`.
- Wave 2A verified: control 42/42, mcp 7/7, verify 6/6 passed (55/55), 0 warnings in Wave 2A files
- Wave 2A fix: replaced eager unwrap() in Owner::run vision_refresh select! arm with safe match and removed unused native::launch()
- Fixed 3 cross-module compile bridges for Wave 2A: `pub(crate) mod gate` in `control/mod.rs`, `std::time::Duration` on `Primitive::PressHold`, and local-only `OsPredicate::Uia*` arms in `models/aggregate.rs`.
- Wave 2A: gate.rs FR/DE/EN high_risk_headless, summary_redacted, PressHold/WaitFor/clipboard_paste_files/search_url/ui_interact gates & PID/start-time recheck
- Wave 2A: instant.rs full Freefall v0.6 + BUA Dive v6 DE+EN $0 fast-path (extended browsers, polite stripping, search URLs incl. CH/DE retail, docs.new, bare hostnames, folders, repeat scroll 15s TTL, cursor clicks, unique UIA button match, UTF-8-safe case-insensitive matching)
- Wave 2A: native.rs reused win32::clipboard::set_clipboard_bytes & is_window_cloaked, added build_allowlisted_search_url/parse_and_build_search_url & resolve_known_user_folder
- Wave 2A: work.rs local zero-LLM WaitFor watchers, Primitive::PressHold, real CF_UNICODETEXT/CF_HDROP clipboard_paste & clipboard_paste_files, ui_interact & keep_mouse_free UIA routing, post-input UIA readback
- Wave 2A: owner/dialogue/review/feedback/interactive monotonic control_epoch, password scrubbing, review_requested/review_resolved HUD events, duration_ms telemetry, ActionFeedback forwards, /confirm /deny /mouse-free /silent /auto-escalate CLI commands
- Wave 2A: verify/mod.rs OsPredicate::Uia* arms + tests; motion.rs/motor/mod.rs Target::Node support; mcp.rs gate::shell reuse, Target::Node without prior screenshot, wait_for/press_hold/new intents, verdict path scrubbing & batch abort-on-wait-timeout

## 📋 Offene Punkte & Nächste Schritte

- Re-run cargo test --lib control, mcp, and verify after coordinator applies control/mod.rs, desktop/mod.rs, aggregate.rs fixes and Wave 2B finishes chat.rs
