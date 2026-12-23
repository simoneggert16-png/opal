//! Skydive autonomous desktop task executor invoked from Gemini Live Voice Mode.
//!
//! Splits real-time voice conversation (`gemini-4-live`) from multi-step visual
//! desktop planning & verification (`gemini-4-hydrogen` + 2-stage `gemini-grounding`),
//! while routing every physical desktop action through DeskDive's normal `Owner`
//! pipeline (grounded motor, confirmation gate, HUD cues, and 2x Escape cancel).
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{FutureExt, StreamExt, stream};
use serde_json::json;
use tokio::sync::mpsc;

use super::{
    Brain, BrainEvent, BrainInput, Ctx, Input, ModelError, chat,
    gemini_live::LivePool,
    transport::{Events, Socket, receive},
};
use crate::{
    control::{Action, Envelope, ResultMsg, Update},
    desktop::Observation,
};

pub(super) enum TaskOutcome {
    Completed {
        report: String,
        steps: usize,
        socket_closed: bool,
    },
    VoiceInterrupted {
        pre_roll: Vec<Vec<i16>>,
        socket_closed: bool,
    },
    Cancelled,
}

/// Detects deliberate user speech while a background tool (`run_agent`, `web_search`,
/// or `desktop_task`) is executing so Opal NEVER ignores follow-up questions or
/// "Stopp / Warte" voice interruptions!
pub(super) struct BusyVoiceDetector {
    noise_floor_rms: f64,
    min_rms: f64,
    floor_mult: f64,
    required_windows: usize,
    voiced_windows: usize,
    quiet_windows: usize,
    grace_until: Instant,
    pre_roll: VecDeque<Vec<i16>>,
}

impl BusyVoiceDetector {
    /// Sensitive detector while silently waiting on `run_agent` or `web_search` (~280 ms speech).
    pub(super) fn for_background_wait(noise_floor_rms: f64) -> Self {
        Self {
            noise_floor_rms: noise_floor_rms.clamp(60.0, 420.0),
            min_rms: 480.0,
            floor_mult: 3.6,
            required_windows: 15,
            voiced_windows: 0,
            quiet_windows: 0,
            grace_until: Instant::now() + Duration::from_millis(450),
            pre_roll: VecDeque::with_capacity(12),
        }
    }

    /// Echo-safe deliberate speech detector during `desktop_task`.
    /// During `desktop_task`, Gemini Live itself is silent (after `grace_ms` clears any trailing
    /// speaker echo), so normal desk-volume speech ("Stopp!", "Warte!", "Mach was anderes",
    /// ~900-1800 RMS for >=260 ms) cleanly interrupts the running task on the first try!
    pub(super) fn for_desktop_task(
        noise_floor_rms: f64,
        open_speakers: bool,
        grace_ms: u64,
        long_horizon: bool,
    ) -> Self {
        let (min_rms, floor_mult, required_windows, effective_grace) = match (open_speakers, long_horizon) {
            (true, true) => (950.0, 4.0, 13, grace_ms.max(700)),
            (true, false) => (850.0, 3.8, 12, grace_ms.max(550)),
            (false, true) => (520.0, 3.5, 12, grace_ms.min(350)),
            (false, false) => (480.0, 3.4, 11, grace_ms.min(300)),
        };
        Self {
            noise_floor_rms: noise_floor_rms.clamp(60.0, 420.0),
            min_rms,
            floor_mult,
            required_windows,
            voiced_windows: 0,
            quiet_windows: 0,
            grace_until: Instant::now() + Duration::from_millis(effective_grace),
            pre_roll: VecDeque::with_capacity(12),
        }
    }

    pub(super) fn push(&mut self, pcm: Vec<i16>) -> Option<Vec<Vec<i16>>> {
        if pcm.is_empty() {
            return None;
        }
        if self.pre_roll.len() >= 12 {
            self.pre_roll.pop_front();
        }
        self.pre_roll.push_back(pcm);
        if Instant::now() < self.grace_until {
            self.voiced_windows = 0;
            self.quiet_windows = 0;
            return None;
        }
        let latest = self.pre_roll.back().expect("just pushed");
        let mut triggered = false;
        for sub in latest.chunks(320) {
            let rms = (sub.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
                / sub.len().max(1) as f64)
                .sqrt();
            let thresh = (self.noise_floor_rms * self.floor_mult).max(self.min_rms);
            if rms >= thresh {
                self.voiced_windows += 1;
                self.quiet_windows = 0;
                if self.voiced_windows >= self.required_windows {
                    triggered = true;
                }
            } else {
                self.noise_floor_rms =
                    (0.95 * self.noise_floor_rms + 0.05 * rms).clamp(60.0, 420.0);
                if self.voiced_windows > 0 {
                    self.quiet_windows += 1;
                    // Allow up to 80 ms inter-syllable dips (4 * 20 ms) before resetting.
                    if self.quiet_windows > 4 {
                        self.voiced_windows = 0;
                        self.quiet_windows = 0;
                    }
                }
            }
        }
        if triggered {
            self.voiced_windows = 0;
            self.quiet_windows = 0;
            Some(self.pre_roll.drain(..).collect())
        } else {
            None
        }
    }
}

struct FastLaunch {
    intent: &'static str,
    target: String,
    window_hint: String,
    display_name: String,
    is_only_open: bool,
}

fn url_host_brand(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let trimmed = host.strip_prefix("www.").unwrap_or(&host);
    let stem = trimmed.split('.').next().unwrap_or("");
    (stem.len() >= 3).then(|| stem.to_owned())
}

fn active_window_matches_url(url: &str, active_window: Option<&str>) -> bool {
    let Some(win) = active_window.map(|w| w.to_ascii_lowercase()) else {
        return false;
    };
    let is_browser = ["chrome", "edge", "firefox", "brave", "opera", "vivaldi", "arc"]
        .iter()
        .any(|b| win.contains(b));
    if !is_browser {
        return false;
    }
    url_host_brand(url).is_some_and(|brand| win.contains(&brand))
}

fn is_browser_loading_shell(title: Option<&str>, url: &str) -> bool {
    let Some(raw) = title else {
        return true;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.starts_with("unbenannt")
        || lower.starts_with("untitled")
        || lower.starts_with("new tab")
        || lower.starts_with("neuer tab")
    {
        return true;
    }
    // Many SPAs (e.g. Migros) initially show just "Migros - Google Chrome" while JS/products load,
    // then update to "Migros Supermarkt – ... • Migros - Google Chrome" once rendered.
    if let Some(brand) = url_host_brand(url) {
        for suffix in [
            " - google chrome",
            " - microsoft edge",
            " - mozilla firefox",
            " - brave",
        ] {
            if let Some(prefix) = lower.strip_suffix(suffix)
                && prefix.trim() == brand
            {
                return true;
            }
        }
    }
    false
}

/// Extract a dynamic app name from a pure open command like "Öffne bitte Blender." or
/// "Starte Visual Studio Code" so ANY installed Windows app opens in <0.5s with 0 LLM calls.
fn extract_dynamic_app_name(goal: &str) -> Option<String> {
    let trimmed = goal.trim();
    if trimmed.is_empty() || trimmed.len() > 72 {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let prefixes = [
        "öffne bitte ",
        "oeffne bitte ",
        "öffne mal ",
        "oeffne mal ",
        "öffne mir ",
        "oeffne mir ",
        "öffne ",
        "oeffne ",
        "starte bitte ",
        "starte mal ",
        "starte ",
        "open please ",
        "please open ",
        "open ",
        "launch ",
        "start ",
        "mach bitte ",
        "mach mal ",
        "mach ",
    ];
    let mut rest: Option<String> = None;
    for p in prefixes {
        if let Some(idx) = lower.find(p) {
            // Only match when the verb is near the start of the goal.
            if lower[..idx].chars().count() <= 20 {
                let after_chars = lower[..idx + p.len()].chars().count();
                let tail: String = trimmed.chars().skip(after_chars).collect();
                rest = Some(tail.trim().to_owned());
                break;
            }
        }
    }
    let mut candidate = rest?
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | '"' | '\''))
        .trim()
        .to_owned();
    // Strip trailing German separable verb / politeness suffixes ("auf", "bitte", "please", "app", "programm").
    for suffix in [
        " auf", " bitte", " mal", " please", " app", " application", " programm", " program",
    ] {
        if candidate.to_lowercase().ends_with(suffix) {
            let suffix_chars = suffix.chars().count();
            let total_chars = candidate.chars().count();
            candidate = candidate
                .chars()
                .take(total_chars.saturating_sub(suffix_chars))
                .collect::<String>()
                .trim()
                .to_owned();
        }
    }
    // Strip leading articles/politeness words ("bitte", "mal", "mir", "die", "das", "den", "the", "app").
    loop {
        let low = candidate.to_lowercase();
        let mut stripped = false;
        for lead in [
            "bitte ", "mal ", "mir ", "doch ", "die ", "das ", "den ", "the ", "app ",
            "application ", "programm ", "program ",
        ] {
            if low.starts_with(lead) {
                let lead_chars = lead.chars().count();
                candidate = candidate
                    .chars()
                    .skip(lead_chars)
                    .collect::<String>()
                    .trim()
                    .to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let words: Vec<&str> = candidate.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return None;
    }
    if candidate.len() < 2
        || candidate.len() > 36
        || candidate.contains(['/', '\\', ':', '?'])
        || candidate.starts_with('-')
    {
        return None;
    }
    let c_lower = candidate.to_ascii_lowercase();
    const NON_APP_NOUNS: &[&str] = &[
        "tab",
        "fenster",
        "window",
        "post",
        "video",
        "link",
        "seite",
        "page",
        "website",
        "webseite",
        "bild",
        "image",
        "dokument",
        "document",
        "datei",
        "file",
        "ordner",
        "folder",
        "email",
        "e-mail",
        "mail",
        "chat",
        "nachricht",
        "message",
        "profil",
        "profile",
        "kanal",
        "channel",
        "menü",
        "menu",
        "suche",
        "search",
        "erste",
        "ersten",
        "first",
        "second",
        "zweite",
        "letzte",
        "browser",
    ];
    if words
        .iter()
        .any(|w| NON_APP_NOUNS.contains(&w.to_ascii_lowercase().as_str()))
        || c_lower.contains("http")
        || c_lower.contains(".com")
        || c_lower.contains(".de")
        || c_lower.contains(".ch")
        || c_lower.contains(".org")
    {
        return None;
    }
    Some(candidate)
}

/// Zero-LLM 5ms fast-launch pre-pass: if the user's goal starts by opening a website or
/// Windows app that is not yet focused, launch it immediately BEFORE waiting for an LLM turn!
/// If the goal is purely opening that app/URL (no follow-up task), skip the LLM completely.
fn detect_fast_launch(goal: &str, active_window: Option<&str>) -> Option<FastLaunch> {
    let lower = goal.to_lowercase();
    // Instant native screenshot (saves PNG + copies to Windows Clipboard for immediate Ctrl+V!)
    let wants_screenshot = lower.contains("screenshot")
        || lower.contains("bildschirmfoto")
        || lower.contains("screenshotten");
    if wants_screenshot {
        let has_send_or_followup = [
            "send", "schick", "attach", "anhäng", "paste", "einfüg", "whatsapp", "discord",
            "chat", "mail", "email", "max", "gruppe", "group", "post", "upload",
        ]
        .iter()
        .any(|kw| lower.contains(kw));
        let target = if lower.contains("whole screen")
            || lower.contains("full screen")
            || lower.contains("ganzen bildschirm")
            || lower.contains("monitor")
            || lower.contains("desktop")
        {
            "screen"
        } else {
            "window"
        };
        return Some(FastLaunch {
            intent: "take_screenshot",
            target: target.into(),
            window_hint: String::new(),
            display_name: "Screenshot".into(),
            is_only_open: !has_send_or_followup,
        });
    }
    let wants_open = [
        "open ", "launch ", "start ", "öffne ", "oeffne ", "starte ", "geh auf ", "gehe auf ",
        "mach ", "show ",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
        || lower.starts_with("http://")
        || lower.starts_with("https://");
    if !wants_open {
        return None;
    }
    // Strip harmless paraphrased open phrases ("open the browser and navigate to X.com") so
    // pure open commands NEVER trigger an unnecessary 2-second Helium follow-up turn!
    let mut normalized_for_followup = lower.clone();
    for boilerplate in [
        "open the browser and navigate to ",
        "open browser and navigate to ",
        "open chrome and navigate to ",
        "open the browser and go to ",
        "open browser and go to ",
        "open chrome and go to ",
        "open the browser and open ",
        "öffne den browser und geh auf ",
        "öffne den browser und gehe auf ",
        "öffne chrome und geh auf ",
        "öffne chrome und öffne ",
        " and navigate to ",
        " and go to ",
        " and open ",
        " und geh auf ",
        " und gehe auf ",
        " und öffne ",
    ] {
        normalized_for_followup = normalized_for_followup.replace(boilerplate, " ");
    }
    let has_followup = [
        " and ", " und ", " then ", " dann ", "draw", "zeichne", "mal ", "male ", "search",
        "suche", "find", "finde", "type", "schreib", "tipp", "click", "klick", "play", "spiel",
        "chat", "message", "nachricht", "scroll", "login", "sign in", "anmeld", "fazit",
        "conclusion", "verdict", "skip", "vorspul", "review", "video", "kapitel", "chapter",
    ]
    .iter()
    .any(|kw| normalized_for_followup.contains(kw));

    // Check explicit URL first
    if let Some(url) = goal
        .split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
    {
        let clean = url.trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | '"' | '\''));
        if active_window_matches_url(clean, active_window) {
            return None;
        }
        return Some(FastLaunch {
            intent: "open_url",
            target: clean.to_owned(),
            window_hint: String::new(),
            display_name: "die Website".into(),
            is_only_open: !has_followup,
        });
    }

    let sites: &[(&[&str], &str, &str)] = &[
        (&["youtube"], "https://www.youtube.com", "YouTube"),
        (&["x.com", "twitter"], "https://x.com", "X"),
        (&["twitch"], "https://www.twitch.tv", "Twitch"),
        (&["chatgpt"], "https://chatgpt.com", "ChatGPT"),
        (&["gmail"], "https://mail.google.com", "Gmail"),
        (&["netflix"], "https://www.netflix.com", "Netflix"),
        (&["github"], "https://github.com", "GitHub"),
        (&["reddit"], "https://www.reddit.com", "Reddit"),
        (&["migros"], "https://www.migros.ch/de", "Migros"),
        (&["coop"], "https://www.coop.ch/de", "Coop"),
        (&["galaxus"], "https://www.galaxus.ch/de", "Galaxus"),
        (&["digitec"], "https://www.digitec.ch/de", "Digitec"),
        (&["amazon"], "https://www.amazon.de", "Amazon"),
        (&["rewe"], "https://www.rewe.de", "REWE"),
        (&["edeka"], "https://www.edeka.de", "EDEKA"),
        (&["wikipedia"], "https://de.wikipedia.org", "Wikipedia"),
        (&["sbb"], "https://www.sbb.ch", "SBB"),
        (&["google.com", "google.de", "google.ch"], "https://www.google.com", "Google"),
    ];
    for (keys, url, label) in sites {
        if keys.iter().any(|k| lower.contains(k)) {
            if active_window_matches_url(url, active_window) {
                return None;
            }
            return Some(FastLaunch {
                intent: "open_url",
                target: (*url).into(),
                window_hint: String::new(),
                display_name: (*label).into(),
                is_only_open: !has_followup,
            });
        }
    }
    if lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == "x")
        && !active_window
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("/ x")
    {
        return Some(FastLaunch {
            intent: "open_url",
            target: "https://x.com".into(),
            window_hint: String::new(),
            display_name: "X".into(),
            is_only_open: !has_followup,
        });
    }

    let apps: &[(&[&str], &str, &str, &str)] = &[
        (&["mspaint", "ms paint", "paint"], "mspaint", "paint", "Microsoft Paint"),
        (&["steam"], "Steam", "steam", "Steam"),
        (&["notepad", "editor"], "Notepad", "editor", "Editor"),
        (&["calculator", "rechner"], "Calculator", "rechner", "Rechner"),
        (&["chrome"], "Google Chrome", "chrome", "Google Chrome"),
        (&["firefox"], "Firefox", "firefox", "Firefox"),
        (&["spotify"], "Spotify", "spotify", "Spotify"),
        (&["discord"], "Discord", "discord", "Discord"),
        (&["obsidian"], "Obsidian", "obsidian", "Obsidian"),
        (&["notion"], "Notion", "notion", "Notion"),
        (&["visual studio code", "vs code", "vscode"], "Visual Studio Code", "visual studio code", "Visual Studio Code"),
        (&["whatsapp"], "WhatsApp", "whatsapp", "WhatsApp"),
        (&["onenote"], "OneNote", "onenote", "OneNote"),
        (&["settings", "einstellungen"], "Settings", "einstellungen", "Einstellungen"),
        (&["explorer", "datei-explorer"], "Explorer", "explorer", "Explorer"),
    ];
    let active_lower = active_window.unwrap_or_default().to_ascii_lowercase();
    for (keys, target, hint, label) in apps {
        if keys.iter().any(|k| lower.contains(k)) {
            if !hint.is_empty() && active_lower.contains(hint) {
                // Already open & focused!
                return None;
            }
            return Some(FastLaunch {
                intent: "launch_app",
                target: (*target).into(),
                window_hint: (*hint).into(),
                display_name: (*label).into(),
                is_only_open: !has_followup,
            });
        }
    }

    // Universal dynamic app open: "Öffne Blender", "Starte CapCut", "Open Kdenlive", etc.
    if !has_followup
        && let Some(app_name) = extract_dynamic_app_name(goal)
    {
        let hint = app_name.to_ascii_lowercase();
        if !hint.is_empty() && active_lower.contains(&hint) {
            return None;
        }
        return Some(FastLaunch {
            intent: "launch_app",
            target: app_name.clone(),
            window_hint: hint,
            display_name: app_name,
            is_only_open: true,
        });
    }

    None
}

/// Detect when the user explicitly asked Opal to play a game continuously/autonomously
/// ("spiele gegen ihn", "spiel Schach", "spiel weiter", "play against him", "keep playing")
/// rather than making a single one-off move ("mach nur den nächsten Zug").
pub(super) fn is_continuous_play_request(user_text: &str) -> bool {
    let lower = user_text.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    // Single-move commands must NOT be hijacked into a full autonomous game loop.
    if ["nächsten zug", "naechsten zug", "einen zug", "one move", "next move"]
        .iter()
        .any(|s| lower.contains(s))
    {
        return false;
    }
    // Pure navigation button clicks ("gehe auf gegen den computer spielen", "klicke auf ...")
    if ["gehe auf", "geh auf", "klick", "click", "öffne", "oeffne", "open "]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return false;
    }
    const CONTINUOUS_PHRASES: &[&str] = &[
        "spiel gegen",
        "spiele gegen",
        "gegen ihn",
        "spiel schach",
        "spiele schach",
        "spiel weiter",
        "spiele weiter",
        "weiterspielen",
        "spiel für mich",
        "spiele für mich",
        "spiel fuer mich",
        "alleine spielen",
        "selber spielen",
        "spiel dieses spiel",
        "spiel das spiel",
        "spiel krillion",
        "spiele krillion",
        "spiel eine partie",
        "spiele eine partie",
        "play against",
        "play chess",
        "keep playing",
        "play for me",
        "play this game",
        "play the game",
        "play autonomously",
    ];
    CONTINUOUS_PHRASES.iter().any(|p| lower.contains(p))
}

/// Prevent Gemini Live from lazily downgrading a continuous gameplay command (e.g.
/// "spiele gegen ihn") into a 1-move micromanaged goal (`long_horizon: false`).
pub(super) fn enforce_continuous_play_goal(
    user_text: &str,
    goal: &str,
    long_horizon: bool,
) -> (String, bool) {
    if !is_continuous_play_request(user_text) {
        return (goal.to_owned(), long_horizon);
    }
    let upgraded = format!(
        "AUTONOMOUS CONTINUOUS GAMEPLAY MODE (User requested: \"{}\"). \
         Original summary: {}. \
         MANDATORY RULES: Play the ENTIRE game on screen autonomously move after move / round after round until the game ends (checkmate, draw, resignation, or game over) or the user interrupts — NEVER stop after 1 move! \
         If this is a chess game (Lichess, Chess.com, etc.), ALWAYS use the built-in `chess_play` engine tool paired with `wait(ms=1200)` in the same turn on EVERY move so our ~2200 Elo engine computes strong, legal moves and drags them with pixel accuracy continuously!",
        user_text.trim(),
        goal.trim()
    );
    (upgraded, true)
}

pub(super) fn is_long_horizon_goal(goal: &str, hint: bool) -> bool {
    if hint {
        return true;
    }
    let lower = goal.trim().to_lowercase();
    const STRONG_MULTI_STEP: &[&str] = &[
        "krillion",
        "durchspielen",
        "mehrere",
        "komplett",
        "step by step",
        "alle schritte",
        "autonomous",
        "continuous",
        "weiterspielen",
        "alleine spielen",
        "keep playing",
        "play against",
        "play chess",
        "spiel schach",
        "spiele schach",
        "gegen ihn",
        "warenkorb",
        "shopping cart",
        "add to cart",
        "checkout",
        "formular",
        "auto-fill",
        "autofill",
        "ausfüllen",
        "photoshop",
        "colorgrad",
        "excel",
        "spreadsheet",
    ];
    if STRONG_MULTI_STEP.iter().any(|kw| lower.contains(kw)) {
        return true;
    }
    // Single UI click / press / open commands (e.g. "Klicke auf die Schaltfläche für ein
    // 1+0 Bullet Spiel" or "Klicke auf 'Gegen den Computer spielen'") belong on `helium-fast`
    // (~1s, honors `finish_on_success`) even when the target label contains "Spiel"!
    let starts_single_ui = [
        "klick", "click", "drück", "drueck", "press", "öffne", "oeffne", "open ", "schließ",
        "close ",
    ]
    .iter()
    .any(|p| lower.starts_with(p));
    let has_chain = ["danach", "und dann", "then ", "and then"]
        .iter()
        .any(|c| lower.contains(c));
    if starts_single_ui && !has_chain {
        return false;
    }
    const PLAY_KEYWORDS: &[&str] = &[
        "spiele ",
        "spiel das",
        "spiel dieses",
        "spiel eine",
        "spiel gegen",
        "spielen",
        "play ",
        "chess",
        "schach",
        "stockfish",
        "lichess",
        "chess.com",
        "runde",
        "round",
        "nisch",
        "obscure",
        "kategorie",
        "category",
    ];
    PLAY_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_task(
    executor: Arc<chat::Chat>,
    ctx: Ctx,
    task_seq: u64,
    live_call_id: String,
    goal: String,
    direct_url: Option<String>,
    _open_only_hint: bool,
    open_speakers: bool,
    barge_grace_ms: u64,
    executor_tag: &'static str,
    input: &mut Input<BrainInput>,
    open: &mut bool,
    socket: &mut Socket,
    events: &Events<BrainEvent>,
    live_seq: &mut u64,
    last_observation: &mut Option<(Observation, u64)>,
    pool: &Arc<LivePool>,
    resumption_handle: &mut Option<String>,
    noise_floor_rms: f64,
) -> Result<TaskOutcome, ModelError> {
    let _desktop_task_guard = super::live_media::DesktopTaskGuard::enter();
    let is_long_horizon = executor_tag.ends_with("-long");
    let mut busy_voice = BusyVoiceDetector::for_desktop_task(
        noise_floor_rms,
        open_speakers,
        barge_grace_ms,
        is_long_horizon,
    );
    let active_window = last_observation
        .as_ref()
        .and_then(|(o, _)| o.active_window.as_ref())
        .map(|w| w.title.clone());
    crate::session_log::record(
        "skydive_task_start",
        json!({
            "task_seq": task_seq,
            "live_call_id": live_call_id,
            "executor": executor_tag,
            "goal": goal,
            "active_window": active_window,
        }),
    );

    // Emit a brief status line to console/HUD and refresh Owner's deadline.
    let _ = events
        .emit(BrainEvent::TextDelta(format!("[Skydive] {goal}\n")))
        .await;

    let mut steps = 0usize;
    let mut socket_closed = false;
    let mut latest_scene_rev: u64 = last_observation.as_ref().map(|(_, rev)| *rev).unwrap_or(0);

    // If `last_observation` was invalidated (e.g., right after a voice barge-in bumped
    // Owner::scene_revision), pull a guaranteed fresh Observation + live scene_revision first
    // (auto-adapting if Owner's revision is already > 0) so NO tool call can ever fail with
    // `Stale scene revision`!
    if last_observation.is_none() {
        for _attempt in 0..3 {
            *live_seq += 1;
            let sync_id = format!("skydive_sync_{task_seq}_{}", *live_seq);
            events
                .emit(BrainEvent::Update {
                    envelope: Envelope {
                        session_id: ctx.session_id.clone(),
                        generation_id: ctx.generation_id,
                        seq: *live_seq,
                        command_id: sync_id.clone(),
                        observation_id: None,
                        scene_revision: latest_scene_rev,
                    },
                    update: Update::Ready(Action::Inspect { target: None }),
                })
                .await?;
            let mut synced = false;
            let mut need_retry = false;
            while !synced {
                tokio::select! {
                    biased;
                    _ = ctx.cancellation_token.cancelled() => {
                        return Ok(TaskOutcome::Cancelled);
                    }
                    item = input.next(), if *open => match item {
                        None => {
                            *open = false;
                            return Ok(TaskOutcome::Cancelled);
                        }
                        Some(BrainInput::Observation { observation, scene_revision }) => {
                            latest_scene_rev = scene_revision;
                            *last_observation = Some((observation, scene_revision));
                        }
                        Some(BrainInput::ToolResult { command_id, result }) if command_id == sync_id => {
                            if let ResultMsg::Nack { current_revision, .. } = &result {
                                latest_scene_rev = *current_revision;
                                need_retry = true;
                            }
                            while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                                if let Some(BrainInput::Observation { observation, scene_revision }) = next_item {
                                    latest_scene_rev = scene_revision;
                                    *last_observation = Some((observation, scene_revision));
                                } else if next_item.is_none() {
                                    *open = false;
                                    break;
                                }
                            }
                            synced = true;
                        }
                        Some(_) => {}
                    },
                    live_msg = receive(socket), if !socket_closed => match live_msg {
                        Ok(Some(value)) => {
                            if let Some(h) = value["sessionResumptionUpdate"]["newHandle"].as_str()
                                && value["sessionResumptionUpdate"]["resumable"] == true
                                && !h.is_empty()
                            {
                                *resumption_handle = Some(h.to_owned());
                                pool.save_handle(&ctx.session_id, h).await;
                            }
                        }
                        Ok(None) | Err(_) => socket_closed = true,
                    }
                }
            }
            if !need_retry || last_observation.is_some() {
                break;
            }
        }
    }

    let active_window = last_observation
        .as_ref()
        .and_then(|(o, _)| o.active_window.as_ref())
        .map(|w| w.title.clone());

    // 0-LLM instant fast-launch pre-pass: use Gemini Live's direct `url` first (5 ms!),
    // or auto-detect known apps/URLs/screenshots BEFORE invoking the secondary vision model!
    // Never reload a duplicate tab if the user asked to interact on a website that is ALREADY open.
    let mut prepass_note: Option<String> = None;
    let fast_launch = direct_url
        .as_deref()
        .map(str::trim)
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .and_then(|u| {
            // NEVER open a duplicate tab if the user is ALREADY on this website in the active
            // foreground browser window (e.g. "Suche hier nach Mangos" while Migros is open)!
            // Fall through to `helium-fast` so it directly clicks the visible search input / UI
            // inside the existing tab instead of spawning a new tab!
            if active_window_matches_url(u, active_window.as_deref()) {
                return None;
            }
            let lower_goal = goal.to_lowercase();
            let needs_extra_ui = [
                "click", "klick", "play", "spiel", "login", "anmeld", "scroll", "download",
                "herunterlad", "draw", "zeichne", "send", "schick", "write", "schreib",
                "type", "tipp", "buy", "kauf", "cart", "warenkorb", "add", "leg",
                "suche hier", "such hier", "search here",
            ]
            .iter()
            .any(|kw| lower_goal.contains(kw));
            let is_only_open = !needs_extra_ui;
            Some(FastLaunch {
                intent: "open_url",
                target: u.to_owned(),
                window_hint: String::new(),
                display_name: "die Website".into(),
                is_only_open,
            })
        })
        .or_else(|| detect_fast_launch(&goal, active_window.as_deref()));
    if let Some(fast) = fast_launch {
        let mut launch_result: Option<ResultMsg> = None;
        for fast_attempt in 0..2 {
            *live_seq += 1;
            steps += 1;
            let cmd_id = format!("skydive_fast_{task_seq}_{}", *live_seq);
            let obs_id = None;
            if fast_attempt == 0 {
                crate::session_log::record(
                    "skydive_fast_launch",
                    json!({
                        "intent": fast.intent,
                        "target": fast.target,
                        "only_open": fast.is_only_open,
                    }),
                );
            }
            events
                .emit(BrainEvent::Update {
                    envelope: Envelope {
                        session_id: ctx.session_id.clone(),
                        generation_id: ctx.generation_id,
                        seq: *live_seq,
                        command_id: cmd_id.clone(),
                        observation_id: obs_id,
                        scene_revision: latest_scene_rev,
                    },
                    update: Update::SemanticAction {
                        intent: fast.intent.into(),
                        target: fast.target.clone(),
                        expected_effect: format!("{} opens", fast.display_name),
                    },
                })
                .await?;

            // Wait for Owner's ToolResult + fresh post-launch Observation.
            let mut launch_done = false;
            launch_result = None;
            while !launch_done {
                tokio::select! {
                    biased;
                    _ = ctx.cancellation_token.cancelled() => {
                        return Ok(TaskOutcome::Cancelled);
                    }
                    item = input.next(), if *open => match item {
                        None => {
                            *open = false;
                            return Ok(TaskOutcome::Cancelled);
                        }
                        Some(BrainInput::Observation { observation, scene_revision }) => {
                            latest_scene_rev = scene_revision;
                            *last_observation = Some((observation, scene_revision));
                        }
                        Some(BrainInput::ToolResult { command_id, result }) if command_id == cmd_id => {
                            if let ResultMsg::Nack { current_revision, .. } = &result {
                                latest_scene_rev = *current_revision;
                                if let Some((_, rev)) = last_observation.as_mut() {
                                    *rev = *current_revision;
                                }
                            }
                            launch_result = Some(result);
                            while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                                if let Some(BrainInput::Observation { observation, scene_revision }) = next_item {
                                    latest_scene_rev = scene_revision;
                                    *last_observation = Some((observation, scene_revision));
                                } else if next_item.is_none() {
                                    *open = false;
                                    break;
                                }
                            }
                            launch_done = true;
                        }
                        Some(_) => {}
                    },
                    live_msg = receive(socket), if !socket_closed => match live_msg {
                        Ok(Some(value)) => {
                            if let Some(h) = value["sessionResumptionUpdate"]["newHandle"].as_str()
                                && value["sessionResumptionUpdate"]["resumable"] == true
                                && !h.is_empty()
                            {
                                *resumption_handle = Some(h.to_owned());
                                pool.save_handle(&ctx.session_id, h).await;
                            }
                        }
                        Ok(None) | Err(_) => socket_closed = true,
                    }
                }
            }
            // Instant 0ms recovery if Owner NACKed due to a stale scene_revision/observation!
            if !matches!(launch_result, Some(ResultMsg::Nack { .. })) {
                break;
            }
        }
        // Pure open/screenshot request -> DONE in <0.5s with ZERO LLM call!
        if fast.is_only_open {
            match launch_result {
                Some(ResultMsg::Failed(reason)) => {
                    if reason.to_ascii_lowercase().contains("not installed") {
                        let report = format!(
                            "Die Anwendung '{}' wurde auf diesem PC nicht gefunden und scheint nicht installiert zu sein.",
                            fast.display_name
                        );
                        crate::session_log::record(
                            "skydive_task_complete",
                            json!({
                                "task_seq": task_seq,
                                "steps": steps,
                                "fast_only": true,
                                "not_installed": true,
                                "socket_closed": socket_closed,
                                "report": report,
                            }),
                        );
                        return Ok(TaskOutcome::Completed {
                            report,
                            steps,
                            socket_closed,
                        });
                    }
                    // Other failure: fall through to Helium visual executor cleanly.
                }
                Some(ResultMsg::Nack { .. }) => {
                    // Fall through to Helium visual executor cleanly.
                }
                Some(ResultMsg::Verified(ev)) if fast.intent == "take_screenshot" => {
                    let detail = match ev.verdict {
                        crate::models::Verdict::Confirmed { reason } => reason,
                        _ => "Screenshot gespeichert und in die Zwischenablage kopiert.".into(),
                    };
                    crate::session_log::record(
                        "skydive_task_complete",
                        json!({
                            "task_seq": task_seq,
                            "steps": steps,
                            "fast_only": true,
                            "socket_closed": socket_closed,
                            "report": detail,
                        }),
                    );
                    return Ok(TaskOutcome::Completed {
                        report: detail,
                        steps,
                        socket_closed,
                    });
                }
                _ => {
                    // For direct `open_url` fast-launches, wait for the SPA/page to actually paint
                    // (taking a second snap if the browser is still on a loading shell title) so
                    // Gemini Live can read real prices/content straight off the loaded page!
                    if fast.intent == "open_url" && !ctx.cancellation_token.is_cancelled() {
                        for snap_round in 0..2 {
                            let cur_title_now = last_observation
                                .as_ref()
                                .and_then(|(o, _)| o.active_window.as_ref())
                                .map(|w| w.title.as_str());
                            let already_titled = !is_browser_loading_shell(cur_title_now, &fast.target);
                            let wait_ms = if snap_round == 0 {
                                if already_titled { 650 } else { 1150 }
                            } else {
                                900
                            };
                            let wait_until = tokio::time::Instant::now()
                                + std::time::Duration::from_millis(wait_ms);
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = ctx.cancellation_token.cancelled() => {
                                        return Ok(TaskOutcome::Cancelled);
                                    }
                                    _ = tokio::time::sleep_until(wait_until) => break,
                                    item = input.next(), if *open => match item {
                                        None => {
                                            *open = false;
                                            return Ok(TaskOutcome::Cancelled);
                                        }
                                        Some(BrainInput::Observation { observation, scene_revision }) => {
                                            latest_scene_rev = scene_revision;
                                            *last_observation = Some((observation, scene_revision));
                                        }
                                        Some(BrainInput::Audio(pcm)) => {
                                            if let Some(pre_roll) = busy_voice.push(pcm) {
                                                return Ok(TaskOutcome::VoiceInterrupted {
                                                    pre_roll,
                                                    socket_closed,
                                                });
                                            }
                                        }
                                        Some(_) => {}
                                    }
                                }
                            }
                            *live_seq += 1;
                            let snap_id = format!("skydive_snap_{task_seq}_{}", *live_seq);
                            let snap_obs_id = None;
                            let _ = events
                                .emit(BrainEvent::Update {
                                    envelope: Envelope {
                                        session_id: ctx.session_id.clone(),
                                        generation_id: ctx.generation_id,
                                        seq: *live_seq,
                                        command_id: snap_id.clone(),
                                        observation_id: snap_obs_id,
                                        scene_revision: latest_scene_rev,
                                    },
                                    update: Update::Ready(Action::Inspect { target: None }),
                                })
                                .await;
                            let snap_deadline =
                                tokio::time::Instant::now() + std::time::Duration::from_millis(900);
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = ctx.cancellation_token.cancelled() => {
                                        return Ok(TaskOutcome::Cancelled);
                                    }
                                    _ = tokio::time::sleep_until(snap_deadline) => break,
                                    item = input.next(), if *open => match item {
                                        None => {
                                            *open = false;
                                            return Ok(TaskOutcome::Cancelled);
                                        }
                                        Some(BrainInput::Observation { observation, scene_revision }) => {
                                            latest_scene_rev = scene_revision;
                                            *last_observation = Some((observation, scene_revision));
                                        }
                                        Some(BrainInput::ToolResult { command_id, result }) if command_id == snap_id => {
                                            if let ResultMsg::Nack { current_revision, .. } = &result {
                                                latest_scene_rev = *current_revision;
                                            }
                                            while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                                                if let Some(BrainInput::Observation { observation, scene_revision }) = next_item {
                                                    latest_scene_rev = scene_revision;
                                                    *last_observation = Some((observation, scene_revision));
                                                } else if next_item.is_none() {
                                                    *open = false;
                                                    break;
                                                }
                                            }
                                            break;
                                        }
                                        Some(_) => {}
                                    }
                                }
                            }
                            let cur_title = last_observation
                                .as_ref()
                                .and_then(|(o, _)| o.active_window.as_ref())
                                .map(|w| w.title.as_str());
                            if !is_browser_loading_shell(cur_title, &fast.target) {
                                break;
                            }
                        }
                    }
                    let report = if fast.intent == "take_screenshot" {
                        "Der Screenshot wurde aufgenommen, gespeichert und in die Zwischenablage kopiert.".into()
                    } else if fast.intent == "open_url" {
                        let visible_win = last_observation
                            .as_ref()
                            .and_then(|(o, _)| o.active_window.as_ref())
                            .map(|w| w.title.as_str())
                            .unwrap_or("unbekannt");
                        format!(
                            "{} ({}) wurde im Browser geöffnet. Aktives Vordergrundfenster: '{}'. Der aktuelle Screenshot liegt vor — fasse kurz in 1-2 Sätzen zusammen, was tatsächlich darauf zu sehen ist (nur beschreiben, was im Screenshot wirklich sichtbar ist).",
                            fast.display_name, fast.target, visible_win
                        )
                    } else {
                        format!("{} wurde geöffnet.", fast.display_name)
                    };
                    crate::session_log::record(
                        "skydive_task_complete",
                        json!({
                            "task_seq": task_seq,
                            "steps": steps,
                            "fast_only": true,
                            "socket_closed": socket_closed,
                            "report": report,
                        }),
                    );
                    return Ok(TaskOutcome::Completed {
                        report,
                        steps,
                        socket_closed,
                    });
                }
            }
        } else if fast.intent == "take_screenshot"
            && matches!(launch_result, Some(ResultMsg::Verified(_) | ResultMsg::Executed { .. }))
        {
            prepass_note = Some(
                "[Pre-pass completed] Screenshot of the active window is ALREADY captured, saved to Pictures\\Screenshots, and copied to the Windows Clipboard! Do NOT press PrintScreen or take another screenshot — simply click the chat/message input box, press key([\"Ctrl\",\"v\"]) to paste the screenshot, wait for the image preview, and press key([\"Enter\"]) to send it.".into(),
            );
        }
        let _ = fast.window_hint;
    }

    let exec_cancel = ctx.cancellation_token.child_token();
    let exec_ctx = Ctx {
        session_id: format!("{}-skydive-{task_seq}", ctx.session_id),
        generation_id: ctx.generation_id,
        deadline: ctx.deadline,
        cancellation_token: exec_cancel.clone(),
    };
    let (exec_tx, mut exec_rx) = mpsc::channel::<BrainInput>(64);
    if let Some((obs, rev)) = last_observation.clone() {
        let _ = exec_tx
            .send(BrainInput::Observation {
                observation: obs,
                scene_revision: rev,
            })
            .await;
    }
    let exec_goal = match prepass_note {
        Some(note) => format!("{goal}\n\n{note}"),
        None => goal.clone(),
    };
    let _ = exec_tx.send(BrainInput::Text(exec_goal)).await;

    let mut exec_events = executor.open(
        exec_ctx,
        stream::poll_fn(move |cx| exec_rx.poll_recv(cx)).boxed(),
    );

    let mut report = String::new();

    loop {
        tokio::select! {
            biased;
            _ = ctx.cancellation_token.cancelled() => {
                exec_cancel.cancel();
                crate::session_log::record("skydive_task_cancelled", json!({ "task_seq": task_seq, "reason": "ctx_cancelled", "steps": steps }));
                return Ok(TaskOutcome::Cancelled);
            }
            ev = exec_events.next() => {
                match ev {
                    Some(Ok(BrainEvent::Update { mut envelope, update })) => {
                        steps += 1;
                        *live_seq += 1;
                        envelope.session_id = ctx.session_id.clone();
                        envelope.generation_id = ctx.generation_id;
                        envelope.seq = *live_seq;
                        if !matches!(update, Update::SceneDelta { .. }) {
                            envelope.scene_revision = latest_scene_rev;
                        }
                        if !matches!(update, Update::Cancelled(_)) {
                            envelope.observation_id = None;
                        }
                        // Refresh Owner's deadline on every autonomous step so multi-minute
                        // games (40+ chess moves, Krillion) never hit model_timeout.
                        let _ = events.emit(BrainEvent::TextDelta(String::new())).await;
                        events.emit(BrainEvent::Update { envelope, update }).await?;
                    }
                    Some(Ok(BrainEvent::TextDelta(delta))) => {
                        report.push_str(&delta);
                    }
                    Some(Ok(BrainEvent::Finished)) | None => {
                        break;
                    }
                    Some(Ok(BrainEvent::Audio(_))) | Some(Ok(BrainEvent::Interrupted)) => {}
                    Some(Err(err)) => {
                        crate::session_log::record("skydive_task_error", json!({ "task_seq": task_seq, "steps": steps, "error": err.to_string() }));
                        if report.trim().is_empty() {
                            report = format!("Ausführungsfehler nach {steps} Schritten: {err}");
                        }
                        break;
                    }
                }
            }
            item = input.next(), if *open => {
                match item {
                    None => {
                        *open = false;
                        exec_cancel.cancel();
                        crate::session_log::record("skydive_task_cancelled", json!({ "task_seq": task_seq, "reason": "input_closed", "steps": steps }));
                        return Ok(TaskOutcome::Cancelled);
                    }
                    Some(BrainInput::Observation { observation, scene_revision }) => {
                        latest_scene_rev = scene_revision;
                        *last_observation = Some((observation.clone(), scene_revision));
                        let _ = exec_tx.send(BrainInput::Observation { observation, scene_revision }).await;
                    }
                    Some(BrainInput::ToolResult { command_id, result }) => {
                        if let ResultMsg::Nack { current_revision, .. } = &result {
                            latest_scene_rev = *current_revision;
                            if let Some((_, rev)) = last_observation.as_mut() {
                                *rev = *current_revision;
                            }
                        }
                        // Owner::respond enqueues Observation synchronously right behind ToolResult.
                        // Forward immediately queued Observations BEFORE this ToolResult, while
                        // preserving strict FIFO order for any subsequent ToolResult/Text items
                        // (so back-to-back Nacks NEVER get inverted into `Unexpected tool result`!).
                        let mut trailing = VecDeque::new();
                        while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                            match next_item {
                                Some(BrainInput::Observation { observation, scene_revision }) => {
                                    latest_scene_rev = scene_revision;
                                    *last_observation = Some((observation.clone(), scene_revision));
                                    let _ = exec_tx.send(BrainInput::Observation { observation, scene_revision }).await;
                                }
                                Some(BrainInput::Audio(_)) => {}
                                Some(other) => {
                                    trailing.push_back(other);
                                    break;
                                }
                                None => {
                                    *open = false;
                                    break;
                                }
                            }
                        }
                        let _ = exec_tx.send(BrainInput::ToolResult { command_id, result }).await;
                        while let Some(other) = trailing.pop_front() {
                            let _ = exec_tx.send(other).await;
                        }
                    }
                    Some(BrainInput::Audio(pcm)) => {
                        if let Some(pre_roll) = busy_voice.push(pcm) {
                            exec_cancel.cancel();
                            crate::session_log::record(
                                "skydive_voice_barge_in",
                                json!({ "task_seq": task_seq, "steps": steps, "pre_roll_chunks": pre_roll.len() }),
                            );
                            return Ok(TaskOutcome::VoiceInterrupted {
                                pre_roll,
                                socket_closed,
                            });
                        }
                    }
                    Some(BrainInput::Text(extra)) => {
                        // Treat unexpected typed text during a task as an interruption hint.
                        let _ = exec_tx.send(BrainInput::Text(extra)).await;
                    }
                }
            }
            live_msg = receive(socket), if !socket_closed => {
                match live_msg {
                    Ok(Some(value)) => {
                        if let Some(h) = value["sessionResumptionUpdate"]["newHandle"].as_str()
                            && value["sessionResumptionUpdate"]["resumable"] == true
                            && !h.is_empty()
                        {
                            *resumption_handle = Some(h.to_owned());
                            pool.save_handle(&ctx.session_id, h).await;
                        }
                        if let Some(ids) = value["toolCallCancellation"]["ids"].as_array()
                            && ids.iter().any(|v| v.as_str() == Some(live_call_id.as_str()))
                        {
                            exec_cancel.cancel();
                            crate::session_log::record("skydive_task_cancelled", json!({ "task_seq": task_seq, "reason": "live_tool_cancelled", "steps": steps }));
                            return Ok(TaskOutcome::Cancelled);
                        }
                    }
                    Ok(None) | Err(_) => {
                        // Keep finishing the desktop task even if the Live WebSocket timed out;
                        // caller will reconnect via sessionResumption to speak the final summary.
                        socket_closed = true;
                        crate::session_log::record("skydive_live_socket_closed_mid_task", json!({ "task_seq": task_seq, "steps": steps }));
                    }
                }
            }
        }
    }

    exec_cancel.cancel();
    let final_report = if report.trim().is_empty() {
        format!("Aufgabe nach {steps} Schritten abgeschlossen.")
    } else {
        report.trim().to_owned()
    };
    crate::session_log::record(
        "skydive_task_complete",
        json!({
            "task_seq": task_seq,
            "steps": steps,
            "socket_closed": socket_closed,
            "report": final_report,
        }),
    );
    Ok(TaskOutcome::Completed {
        report: final_report,
        steps,
        socket_closed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_launch_handles_paraphrased_open_url_without_followup() {
        let fast = detect_fast_launch("Open the browser and navigate to X.com", None)
            .expect("should fast launch X.com");
        assert_eq!(fast.intent, "open_url");
        assert_eq!(fast.target, "https://x.com");
        assert!(fast.is_only_open);
    }

    #[test]
    fn fast_launch_never_reopens_duplicate_tab_when_site_already_active() {
        assert!(active_window_matches_url(
            "https://www.migros.ch/de/search?query=Mangos",
            Some("Migros Supermarkt – Online bestellen • Migros - Google Chrome")
        ));
        assert!(
            detect_fast_launch(
                "Suche hier nach Mangos",
                Some("Migros Supermarkt – Online bestellen • Migros - Google Chrome")
            )
            .is_none()
        );
        assert!(
            detect_fast_launch(
                "Open Migros and search for Mangos",
                Some("Migros Supermarkt – Online bestellen • Migros - Google Chrome")
            )
            .is_none()
        );
        assert!(
            detect_fast_launch(
                "Show https://www.migros.ch/de/search?query=Mangos",
                Some("Migros - Google Chrome")
            )
            .is_none()
        );
    }

    #[test]
    fn fast_launch_handles_dynamic_apps_like_blender_and_obsidian() {
        let blender = detect_fast_launch("Öffne bitte Blender.", None).expect("Blender fast launch");
        assert_eq!(blender.intent, "launch_app");
        assert_eq!(blender.target, "Blender");
        assert!(blender.is_only_open);

        let obsidian = detect_fast_launch("Starte Obsidian", None).expect("Obsidian fast launch");
        assert_eq!(obsidian.intent, "launch_app");
        assert_eq!(obsidian.target, "Obsidian");
        assert!(obsidian.is_only_open);

        // Multi-step goal must NOT short-circuit as only_open
        let paint_draw = detect_fast_launch("Öffne Paint und zeichne ein Strichmännchen", None)
            .expect("Paint pre-launch");
        assert!(!paint_draw.is_only_open);

        // Non-app UI click must NOT trigger dynamic launch_app
        assert!(detect_fast_launch("Öffne den ersten Post", None).is_none());
    }

    #[test]
    fn fast_launch_handles_pure_and_attach_screenshot_goals() {
        let pure = detect_fast_launch("Mach einen Screenshot bitte", None)
            .expect("pure screenshot fast-path");
        assert_eq!(pure.intent, "take_screenshot");
        assert_eq!(pure.target, "window");
        assert!(pure.is_only_open);

        let full = detect_fast_launch("Mach einen Screenshot vom ganzen Bildschirm", None)
            .expect("full monitor screenshot");
        assert_eq!(full.intent, "take_screenshot");
        assert_eq!(full.target, "screen");
        assert!(full.is_only_open);

        let attach = detect_fast_launch(
            "Take a screenshot of the current WhatsApp window, save it, and attach/send it in the current group chat to Max.",
            None,
        )
        .expect("screenshot + send pre-pass");
        assert_eq!(attach.intent, "take_screenshot");
        assert_eq!(attach.target, "window");
        assert!(!attach.is_only_open);
    }

    #[test]
    fn long_horizon_routing_separates_games_from_quick_clicks() {
        assert!(is_long_horizon_goal(
            "Spiele eine neue Runde Krillion und tippe eine extrem nischige Antwort ein",
            false
        ));
        assert!(is_long_horizon_goal(
            "Play the Krillion game shown on screen, click DESCEND, and continue playing autonomously across multiple rounds.",
            false
        ));
        assert!(is_long_horizon_goal("Add the best Mango to the shopping cart", false));
        assert!(is_long_horizon_goal("Any custom task", true));
        assert!(!is_long_horizon_goal("Klick auf Begin Descent", false));
        assert!(!is_long_horizon_goal(
            "Klicke auf die Schaltfläche für ein 1+0 Bullet Spiel, um eine neue Partie zu starten.",
            false
        ));
        assert!(!is_long_horizon_goal(
            "Klicke auf die 1+0 Bullet Schaltfläche auf Lichess, um ein neues Spiel zu starten.",
            false
        ));
        assert!(!is_long_horizon_goal("Klicke auf 'Gegen den Computer spielen' auf Lichess", false));
        assert!(!is_long_horizon_goal("Öffne YouTube", false));
        assert!(is_continuous_play_request("spiele gegen ihn"));
        assert!(is_continuous_play_request("Spiel Schach gegen den Computer"));
        assert!(!is_continuous_play_request("Mach den nächsten Zug."));
        assert!(!is_continuous_play_request("Gehe auf gegen den Computer spielen."));
        let (upgraded, lh) = enforce_continuous_play_goal(
            "spiele gegen ihn",
            "Make a move in the chess game on Lichess against Stockfish by moving e4 to e5",
            false,
        );
        assert!(lh);
        assert!(upgraded.contains("chess_play"));
    }
}
