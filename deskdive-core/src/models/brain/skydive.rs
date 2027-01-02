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
    control::{Action, Envelope, ResultMsg, Update, WaitCondition},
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
            (true, true) => (1200.0, 4.4, 18, grace_ms.max(850)),
            (true, false) => (850.0, 3.8, 12, grace_ms.max(550)),
            (false, true) => (820.0, 4.0, 17, grace_ms.max(450)),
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
    is_direct_search: bool,
}

pub(super) fn report_is_uncertain_or_failed(report: &str) -> bool {
    let lower = report.to_lowercase();
    [
        "step_limit",
        "schritt-limit",
        "step limit",
        "ausführungsfehler",
        "nicht gefunden",
        "nicht finden",
        "not found",
        "konnte nicht",
        "could not",
        "couldn't",
        "failed",
        "still empty",
        "didn't change",
        "timed out",
        "unavailable",
        "stalled",
        "fehlgeschlagen",
        "nicht installiert",
        "not installed",
        "no result",
        "unterbrochen",
        "unverändert",
        "keine änderung",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn is_current_page_search(lower: &str) -> bool {
    [
        "suche hier",
        "such hier",
        "search here",
        "hier suchen",
        "hier nach",
        "here for",
        "auf dieser seite",
        "in diesem tab",
        "on this page",
        "in this tab",
    ]
    .iter()
    .any(|p| contains_whole_phrase(lower, p))
}

fn has_post_search_followup(lower: &str) -> bool {
    const POST_VERBS: &[&str] = &[
        "click", "klick", "klicke", "play", "spiel", "spiele", "buy", "kauf", "kaufe", "cart",
        "warenkorb", "add", "leg", "lege", "download", "herunterladen", "send", "sende", "schick",
        "schicke", "write", "schreib", "schreibe", "abspielen", "öffne das erste",
        "oeffne das erste", "open the first",
    ];
    POST_VERBS.iter().any(|w| contains_whole_phrase(lower, w))
        || contains_whole_phrase(lower, " und ")
        || contains_whole_phrase(lower, " and ")
        || contains_whole_phrase(lower, " dann ")
        || contains_whole_phrase(lower, " then ")
}

fn detect_direct_search_or_docs(goal: &str, active_window: Option<&str>) -> Option<FastLaunch> {
    let trimmed = goal.trim();
    let lower = trimmed.to_lowercase();
    if is_current_page_search(&lower) {
        return None;
    }
    if contains_whole_phrase(&lower, "neues google doc")
        || contains_whole_phrase(&lower, "new google doc")
        || contains_whole_phrase(&lower, "docs.new")
    {
        return Some(FastLaunch {
            intent: "open_url",
            target: "https://docs.new".into(),
            window_hint: String::new(),
            display_name: "Google Docs".into(),
            is_only_open: !has_post_search_followup(&lower),
            is_direct_search: true,
        });
    }

    let search_sites: &[(&[&str], &str, &str)] = &[
        (
            &["youtube"],
            "https://www.youtube.com/results?search_query=",
            "YouTube",
        ),
        (
            &["google"],
            "https://www.google.com/search?q=",
            "Google",
        ),
        (
            &["github"],
            "https://github.com/search?q=",
            "GitHub",
        ),
        (
            &["wikipedia"],
            "https://de.wikipedia.org/w/index.php?search=",
            "Wikipedia",
        ),
        (
            &["migros"],
            "https://www.migros.ch/de/search?query=",
            "Migros",
        ),
        (
            &["coop"],
            "https://www.coop.ch/de/search/?text=",
            "Coop",
        ),
        (
            &["galaxus"],
            "https://www.galaxus.ch/de/search?q=",
            "Galaxus",
        ),
        (
            &["digitec"],
            "https://www.digitec.ch/de/search?q=",
            "Digitec",
        ),
        (
            &["amazon"],
            "https://www.amazon.de/s?k=",
            "Amazon",
        ),
    ];

    // DE: "Suche auf <site> nach <q>" / "Such bei <site> nach <q>"
    // EN: "Search <site> for <q>" / "Search on <site> for <q>"
    let de_prefixes = [
        "suche auf ",
        "such auf ",
        "suche bei ",
        "such bei ",
        "suche in ",
        "such in ",
    ];
    let en_prefixes = ["search on ", "search in ", "search "];

    let mut matched: Option<(&str, &str, String)> = None;
    for p in de_prefixes {
        if let Some(idx) = lower.find(p) {
            let after_chars = lower[..idx + p.len()].chars().count();
            let rest: String = trimmed.chars().skip(after_chars).collect();
            let rest_lower = rest.to_lowercase();
            if let Some(nach_idx) = rest_lower.find(" nach ") {
                let site_chars = rest_lower[..nach_idx].chars().count();
                let after_nach = rest_lower[..nach_idx + " nach ".len()].chars().count();
                let site_raw: String = rest.chars().take(site_chars).collect();
                let query_raw: String = rest.chars().skip(after_nach).collect();
                let site_norm = site_raw.trim().to_ascii_lowercase();
                for (keys, base_url, label) in search_sites {
                    if keys.iter().any(|k| site_norm == *k) {
                        matched = Some((base_url, label, query_raw));
                        break;
                    }
                }
            }
            if matched.is_some() {
                break;
            }
        }
    }
    if matched.is_none() {
        for p in en_prefixes {
            if let Some(idx) = lower.find(p) {
                let after_chars = lower[..idx + p.len()].chars().count();
                let rest: String = trimmed.chars().skip(after_chars).collect();
                let rest_lower = rest.to_lowercase();
                if let Some(for_idx) = rest_lower.find(" for ") {
                    let site_chars = rest_lower[..for_idx].chars().count();
                    let after_for = rest_lower[..for_idx + " for ".len()].chars().count();
                    let site_raw: String = rest.chars().take(site_chars).collect();
                    let query_raw: String = rest.chars().skip(after_for).collect();
                    let site_norm = site_raw.trim().to_ascii_lowercase();
                    for (keys, base_url, label) in search_sites {
                        if keys.iter().any(|k| site_norm == *k) {
                            let url_base = if *label == "Wikipedia" {
                                "https://en.wikipedia.org/w/index.php?search="
                            } else {
                                base_url
                            };
                            matched = Some((url_base, label, query_raw));
                            break;
                        }
                    }
                }
                if matched.is_some() {
                    break;
                }
            }
        }
    }

    let (base_url, label, query_raw) = matched?;
    let mut query = query_raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | '"' | '\''))
        .trim()
        .to_owned();
    let mut has_followup = false;
    let q_lower = query.to_lowercase();
    for sep in [" und ", " and ", " dann ", " then "] {
        if let Some(pos) = q_lower.find(sep) {
            let cut_chars = q_lower[..pos].chars().count();
            query = query.chars().take(cut_chars).collect::<String>().trim().to_owned();
            has_followup = true;
            break;
        }
    }
    if query.is_empty() {
        return None;
    }
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let full_url = format!("{base_url}{encoded}");
    // Preserve duplicate-tab guard when the user explicitly says "Open <site> and search..."
    // on an already-active site.
    let starts_with_open = ["open ", "öffne ", "oeffne "]
        .iter()
        .any(|p| lower.starts_with(p));
    if starts_with_open && active_window_matches_url(&full_url, active_window) {
        return None;
    }
    Some(FastLaunch {
        intent: "open_url",
        target: full_url,
        window_hint: String::new(),
        display_name: label.into(),
        is_only_open: !has_followup && !has_post_search_followup(&q_lower),
        is_direct_search: true,
    })
}

fn url_host_brand(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host == "x.com"
        || host.ends_with(".x.com")
        || host == "twitter.com"
        || host.ends_with(".twitter.com")
    {
        return Some("x".into());
    }
    if host == "spotify.com" || host.ends_with(".spotify.com") {
        return Some("spotify".into());
    }
    if host == "steampowered.com"
        || host.ends_with(".steampowered.com")
        || host == "steamcommunity.com"
        || host.ends_with(".steamcommunity.com")
    {
        return Some("steam".into());
    }
    if host == "mail.google.com" {
        return Some("gmail".into());
    }
    let labels: Vec<&str> = host.split('.').collect();
    let mut start = 0usize;
    while start + 2 <= labels.len()
        && matches!(
            labels[start],
            "www" | "m" | "mobile" | "open" | "store" | "app" | "web" | "play" | "shop" | "de"
                | "en" | "fr" | "it"
        )
    {
        start += 1;
    }
    let stem = *labels.get(start)?;
    (stem.len() >= 3).then(|| stem.to_owned())
}

fn validate_direct_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Distinguish explicit resource deep-links (`/watch?v=...`, `/org/repo`, `/status/...`) from
/// homepages and generic search URLs so navigating to a specific video/repo isn't suppressed
/// just because the browser is already on the same domain.
fn is_specific_deep_link(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let path = parsed.path().trim_matches('/');
    if path.is_empty()
        || matches!(
            path.to_ascii_lowercase().as_str(),
            "de" | "en" | "fr" | "it" | "home" | "index" | "index.html"
        )
    {
        return false;
    }
    let path_lower = path.to_ascii_lowercase();
    let query_lower = parsed.query().unwrap_or("").to_ascii_lowercase();
    if path_lower == "search"
        || path_lower.ends_with("/search")
        || path_lower == "results"
        || query_lower.contains("search_query=")
        || query_lower.starts_with("query=")
        || query_lower.contains("&query=")
    {
        return false;
    }
    true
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
    let Some(brand) = url_host_brand(url) else {
        return false;
    };
    if brand == "x" {
        win.contains("/ x")
            || win.contains("x.com")
            || win.starts_with("x -")
            || win.contains("twitter")
    } else {
        win.contains(&brand)
    }
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let prev_ok = haystack[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let next_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if prev_ok && next_ok {
            return true;
        }
        start = end;
    }
    false
}

fn has_word_with_prefix(haystack: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(prefix) {
        let idx = start + rel;
        let prev_ok = haystack[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        if prev_ok {
            return true;
        }
        start = idx + prefix.len();
    }
    false
}

/// True only for German separable-verb open phrasing `"mach ... auf"` without `"zu"`/`"aus"`.
fn has_mach_auf(lower: &str) -> bool {
    contains_whole_phrase(lower, "mach")
        && contains_whole_phrase(lower, "auf")
        && !contains_whole_phrase(lower, "zu")
        && !contains_whole_phrase(lower, "aus")
}

/// Word-bounded check for interactive follow-up verbs so substrings like `"display"` (`play`),
/// `"legal"` (`leg`), `"beispiel"` (`spiel`), or `"address"` (`add`) never false-trigger!
/// URL tokens (`http://...`, `https://...`) are excluded so `/search?` inside a URL doesn't false-trigger.
fn goal_has_interactive_followup(goal: &str) -> bool {
    let lower: String = goal
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    const WHOLE_WORDS: &[&str] = &[
        "click",
        "clicks",
        "klick",
        "klicke",
        "klicken",
        "play",
        "plays",
        "spiel",
        "spiele",
        "spielen",
        "login",
        "scroll",
        "scrollen",
        "download",
        "herunterladen",
        "draw",
        "zeichne",
        "zeichnen",
        "send",
        "sende",
        "senden",
        "schick",
        "schicke",
        "schicken",
        "write",
        "schreib",
        "schreibe",
        "schreiben",
        "type",
        "tipp",
        "tippe",
        "tippen",
        "buy",
        "kauf",
        "kaufe",
        "kaufen",
        "cart",
        "warenkorb",
        "add",
        "leg",
        "lege",
        "legen",
        "anmelden",
        "anmeldung",
        "such",
        "suche",
        "search",
        "find",
        "finde",
        "chat",
        "message",
        "nachricht",
        "skip",
        "vorspulen",
        "fazit",
        "conclusion",
        "verdict",
    ];
    if WHOLE_WORDS.iter().any(|w| contains_whole_phrase(&lower, w)) {
        return true;
    }
    const PHRASES: &[&str] = &[
        "suche hier",
        "such hier",
        "search here",
        "sign in",
        "add to cart",
        "in den warenkorb",
    ];
    PHRASES.iter().any(|p| contains_whole_phrase(&lower, p))
}

fn is_explicit_x_open(lower: &str) -> bool {
    const EXPLICIT_X_PHRASES: &[&str] = &[
        "x.com",
        "twitter",
        "öffne x",
        "oeffne x",
        "öffne bitte x",
        "oeffne bitte x",
        "öffne mal x",
        "oeffne mal x",
        "geh auf x",
        "gehe auf x",
        "open x",
        "go to x",
        "navigate to x",
        "mach x auf",
        "mach bitte x auf",
        "mach mal x auf",
    ];
    EXPLICIT_X_PHRASES
        .iter()
        .any(|p| contains_whole_phrase(lower, p))
}

fn is_modified_editor_phrase(lower: &str) -> bool {
    const MODIFIERS: &[&str] = &[
        "video",
        "code",
        "photo",
        "foto",
        "bild",
        "image",
        "audio",
        "sound",
        "musik",
        "music",
        "text",
        "pdf",
        "3d",
        "level",
        "map",
        "hex",
        "shader",
        "registry",
        "registrierungs",
    ];
    MODIFIERS.iter().any(|m| {
        contains_whole_phrase(lower, &format!("{m} editor"))
            || contains_whole_phrase(lower, &format!("{m}-editor"))
            || contains_whole_phrase(lower, &format!("{m}editor"))
    })
}

fn is_desktop_or_no_window(active_window: Option<&str>) -> bool {
    let Some(w) = active_window.map(|s| s.trim().to_ascii_lowercase()) else {
        return true;
    };
    w.is_empty()
        || w == "program manager"
        || w == "desktop"
        || w == "task switching"
        || w == "windows shell experience host"
}

fn allows_windows_settings_launch(lower: &str, active_window: Option<&str>) -> bool {
    let explicit_os = contains_whole_phrase(lower, "windows")
        || contains_whole_phrase(lower, "system")
        || contains_whole_phrase(lower, "systemeinstellungen")
        || contains_whole_phrase(lower, "ms-settings")
        || contains_whole_phrase(lower, "pc einstellungen")
        || contains_whole_phrase(lower, "pc-einstellungen");
    if explicit_os {
        return true;
    }
    // Never steal focus to Windows Settings when a real app/browser window is active!
    if !is_desktop_or_no_window(active_window) {
        return false;
    }
    // Only allow bare "Öffne Einstellungen" / "Open settings" when no other app/noun is mentioned.
    const ALLOWED_TOKENS: &[&str] = &[
        "open",
        "launch",
        "start",
        "show",
        "please",
        "the",
        "öffne",
        "oeffne",
        "starte",
        "mach",
        "auf",
        "bitte",
        "mal",
        "mir",
        "die",
        "settings",
        "einstellungen",
        "app",
    ];
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .all(|t| ALLOWED_TOKENS.contains(&t))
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
    let mach_auf = has_mach_auf(&lower);
    let prefixes: &[&str] = if mach_auf {
        &[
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
        ]
    } else {
        &[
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
        ]
    };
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
        "settings",
        "einstellungen",
        "systemeinstellungen",
        "editor",
        "painting",
        "zu",
        "aus",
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
    // DE+EN direct search URL & docs.new short-circuit BEFORE invoking Helium.
    if let Some(search_fast) = detect_direct_search_or_docs(goal, active_window) {
        return Some(search_fast);
    }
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
            is_direct_search: false,
        });
    }
    let wants_open = [
        "open", "launch", "start", "öffne", "oeffne", "starte", "geh auf", "gehe auf", "show",
    ]
    .iter()
    .any(|kw| contains_whole_phrase(&lower, kw))
        || has_mach_auf(&lower)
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
    let has_followup = ["and", "und", "then", "dann", "review", "video", "kapitel", "chapter"]
        .iter()
        .any(|kw| contains_whole_phrase(&normalized_for_followup, kw))
        || goal_has_interactive_followup(&normalized_for_followup);

    // Check explicit URL first
    if let Some(url) = goal
        .split_whitespace()
        .find(|w| w.starts_with("https://") || w.starts_with("http://"))
    {
        let raw_clean = url.trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | '"' | '\''));
        if let Some(clean) = validate_direct_url(raw_clean) {
            if active_window_matches_url(&clean, active_window) && !is_specific_deep_link(&clean) {
                return None;
            }
            return Some(FastLaunch {
                intent: "open_url",
                target: clean,
                window_hint: String::new(),
                display_name: "die Website".into(),
                is_only_open: !has_followup,
                is_direct_search: false,
            });
        }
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
        (
            &["google.com", "google.de", "google.ch"],
            "https://www.google.com",
            "Google",
        ),
    ];
    for (keys, url, label) in sites {
        if keys.iter().any(|k| contains_whole_phrase(&lower, k)) {
            if active_window_matches_url(url, active_window) {
                return None;
            }
            return Some(FastLaunch {
                intent: "open_url",
                target: (*url).into(),
                window_hint: String::new(),
                display_name: (*label).into(),
                is_only_open: !has_followup,
                is_direct_search: false,
            });
        }
    }
    if is_explicit_x_open(&lower) && !active_window_matches_url("https://x.com", active_window) {
        return Some(FastLaunch {
            intent: "open_url",
            target: "https://x.com".into(),
            window_hint: String::new(),
            display_name: "X".into(),
            is_only_open: !has_followup,
            is_direct_search: false,
        });
    }

    let apps: &[(&[&str], &str, &str, &str)] = &[
        (
            &["visual studio code", "vs code", "vscode"],
            "Visual Studio Code",
            "visual studio code",
            "Visual Studio Code",
        ),
        (
            &["mspaint", "ms paint", "paint"],
            "mspaint",
            "paint",
            "Microsoft Paint",
        ),
        (&["steam"], "Steam", "steam", "Steam"),
        (&["notepad", "editor"], "Notepad", "editor", "Editor"),
        (&["calculator", "rechner"], "Calculator", "rechner", "Rechner"),
        (&["chrome"], "Google Chrome", "chrome", "Google Chrome"),
        (&["firefox"], "Firefox", "firefox", "Firefox"),
        (&["spotify"], "Spotify", "spotify", "Spotify"),
        (&["discord"], "Discord", "discord", "Discord"),
        (&["obsidian"], "Obsidian", "obsidian", "Obsidian"),
        (&["notion"], "Notion", "notion", "Notion"),
        (&["whatsapp"], "WhatsApp", "whatsapp", "WhatsApp"),
        (&["onenote"], "OneNote", "onenote", "OneNote"),
        (
            &["settings", "einstellungen", "systemeinstellungen"],
            "Settings",
            "einstellungen",
            "Einstellungen",
        ),
        (&["explorer", "datei-explorer"], "Explorer", "explorer", "Explorer"),
    ];
    let active_lower = active_window.unwrap_or_default().to_ascii_lowercase();
    for (keys, target, hint, label) in apps {
        if keys.iter().any(|k| contains_whole_phrase(&lower, k)) {
            if *target == "Notepad"
                && !contains_whole_phrase(&lower, "notepad")
                && is_modified_editor_phrase(&lower)
            {
                continue;
            }
            if *target == "Settings" && !allows_windows_settings_launch(&lower, active_window) {
                continue;
            }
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
                is_direct_search: false,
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
            is_direct_search: false,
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
    let is_media = [
        "youtube", "video", "song", "musik", "music", "spotify", "podcast",
    ]
    .iter()
    .any(|m| contains_whole_phrase(&lower, m));

    if !is_media
        && (has_word_with_prefix(&lower, "play ") || has_word_with_prefix(&lower, "spiele "))
    {
        return true;
    }

    const PLAY_PHRASES: &[&str] = &[
        "spiel das",
        "spiel dieses",
        "spiel eine",
        "spiel gegen",
        "spielen",
        "chess",
        "schach",
        "stockfish",
        "lichess",
        "chess.com",
        "runde",
        "runden",
        "round",
        "rounds",
        "obscure",
        "kategorie",
        "category",
    ];
    PLAY_PHRASES.iter().any(|kw| contains_whole_phrase(&lower, kw))
        || has_word_with_prefix(&lower, "nischig")
}

struct ExecOutbox {
    queue: VecDeque<BrainInput>,
}

impl ExecOutbox {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn push_observation(&mut self, observation: Observation, scene_revision: u64) {
        if let Some(BrainInput::Observation { .. }) = self.queue.back() {
            *self.queue.back_mut().expect("non-empty") = BrainInput::Observation {
                observation,
                scene_revision,
            };
        } else {
            self.queue.push_back(BrainInput::Observation {
                observation,
                scene_revision,
            });
        }
    }

    fn push_other(&mut self, item: BrainInput) {
        self.queue.push_back(item);
    }

    fn pop_front(&mut self) -> Option<BrainInput> {
        self.queue.pop_front()
    }

    fn clear(&mut self) {
        self.queue.clear();
    }

    fn flush_nonblocking(&mut self, tx: &mpsc::Sender<BrainInput>) {
        while let Some(front) = self.queue.pop_front() {
            match tx.try_send(front) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(item)) => {
                    self.queue.push_front(item);
                    break;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    self.queue.clear();
                    break;
                }
            }
        }
    }
}

struct TranscriptCleanup {
    executor: Arc<chat::Chat>,
    session_id: String,
}

impl Drop for TranscriptCleanup {
    fn drop(&mut self) {
        self.executor.remove_session(&self.session_id);
    }
}

fn live_tool_cancelled(value: &serde_json::Value, live_call_id: &str) -> bool {
    value["toolCallCancellation"]["ids"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(live_call_id)))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_task(
    executor: Arc<chat::Chat>,
    ctx: Ctx,
    task_seq: u64,
    live_call_id: String,
    goal: String,
    direct_url: Option<String>,
    open_only_hint: bool,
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
    let mut buffered_inputs: VecDeque<BrainInput> = VecDeque::new();

    // If `last_observation` was invalidated (e.g., right after a voice barge-in bumped
    // Owner::scene_revision), pull a guaranteed fresh Observation + live scene_revision first
    // (bounded by a 3s deadline so we can never hang permanently!).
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
            let sync_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            let mut synced = false;
            let mut need_retry = false;
            while !synced {
                let next_buffered = buffered_inputs.pop_front();
                let item_opt = if let Some(b) = next_buffered {
                    Some(Some(b))
                } else {
                    tokio::select! {
                        biased;
                        _ = ctx.cancellation_token.cancelled() => {
                            return Ok(TaskOutcome::Cancelled);
                        }
                        _ = tokio::time::sleep_until(sync_deadline) => {
                            crate::session_log::record("skydive_sync_timeout", json!({ "task_seq": task_seq }));
                            None
                        }
                        item = input.next(), if *open => Some(item),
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
                                    if live_tool_cancelled(&value, &live_call_id) {
                                        return Ok(TaskOutcome::Cancelled);
                                    }
                                }
                                Ok(None) | Err(_) => socket_closed = true,
                            }
                            continue;
                        }
                    }
                };
                let Some(item) = item_opt else {
                    break;
                };
                match item {
                    None => {
                        *open = false;
                        return Ok(TaskOutcome::Cancelled);
                    }
                    Some(BrainInput::Observation {
                        observation,
                        scene_revision,
                    }) => {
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
                    Some(BrainInput::Text(extra)) if !extra.trim().is_empty() => {
                        return Ok(TaskOutcome::Completed {
                            report: format!(
                                "Aufgabe vor Start durch neue Benutzereingabe unterbrochen: {}",
                                extra.trim()
                            ),
                            steps,
                            socket_closed,
                        });
                    }
                    Some(BrainInput::ToolResult { command_id, result })
                        if command_id == sync_id =>
                    {
                        if let ResultMsg::Nack {
                            current_revision, ..
                        } = &result
                        {
                            latest_scene_rev = *current_revision;
                            need_retry = true;
                        }
                        while let Some(next_item) =
                            tokio::task::unconstrained(input.next()).now_or_never()
                        {
                            match next_item {
                                Some(BrainInput::Observation {
                                    observation,
                                    scene_revision,
                                }) => {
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
                                Some(other) => {
                                    buffered_inputs.push_back(other);
                                    break;
                                }
                                None => {
                                    *open = false;
                                    break;
                                }
                            }
                        }
                        synced = true;
                    }
                    Some(_) => {}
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

    // 0-LLM instant fast-launch pre-pass: use Gemini Live's validated direct `url` first (5 ms!),
    // or auto-detect known apps/URLs/screenshots BEFORE invoking the secondary vision model!
    // Never reload a duplicate tab if the user asked to interact on a website that is ALREADY open
    // (unless navigating to an explicit deep-link URL like `/watch?v=...` or `/org/repo`).
    let mut prepass_note: Option<String> = None;
    let fast_launch = direct_url
        .as_deref()
        .and_then(validate_direct_url)
        .and_then(|u| {
            if active_window_matches_url(&u, active_window.as_deref())
                && !is_specific_deep_link(&u)
            {
                return None;
            }
            let is_only_open = open_only_hint && !goal_has_interactive_followup(&goal);
            Some(FastLaunch {
                intent: "open_url",
                target: u,
                window_hint: String::new(),
                display_name: "die Website".into(),
                is_only_open,
                is_direct_search: false,
            })
        })
        .or_else(|| detect_fast_launch(&goal, active_window.as_deref()));
    if let Some(mut fast) = fast_launch {
        // Respect `open_only_hint` for general launches; direct voice search URLs / docs.new
        // also short-circuit cleanly unless a real post-search followup action is requested.
        fast.is_only_open = if fast.is_direct_search {
            fast.is_only_open && !has_post_search_followup(&goal.to_lowercase())
        } else {
            open_only_hint && fast.is_only_open && !goal_has_interactive_followup(&goal)
        };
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

            // Wait for Owner's ToolResult + fresh post-launch Observation (8s deadline).
            let fast_deadline = tokio::time::Instant::now() + Duration::from_secs(8);
            let mut launch_done = false;
            launch_result = None;
            while !launch_done {
                let next_buffered = buffered_inputs.pop_front();
                let item_opt = if let Some(b) = next_buffered {
                    Some(Some(b))
                } else {
                    tokio::select! {
                        biased;
                        _ = ctx.cancellation_token.cancelled() => {
                            return Ok(TaskOutcome::Cancelled);
                        }
                        _ = tokio::time::sleep_until(fast_deadline) => {
                            crate::session_log::record("skydive_fast_launch_timeout", json!({ "task_seq": task_seq, "target": fast.target }));
                            None
                        }
                        item = input.next(), if *open => Some(item),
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
                                    if live_tool_cancelled(&value, &live_call_id) {
                                        return Ok(TaskOutcome::Cancelled);
                                    }
                                }
                                Ok(None) | Err(_) => socket_closed = true,
                            }
                            continue;
                        }
                    }
                };
                let Some(item) = item_opt else {
                    break;
                };
                match item {
                    None => {
                        *open = false;
                        return Ok(TaskOutcome::Cancelled);
                    }
                    Some(BrainInput::Observation {
                        observation,
                        scene_revision,
                    }) => {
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
                    Some(BrainInput::Text(extra)) if !extra.trim().is_empty() => {
                        return Ok(TaskOutcome::Completed {
                            report: format!(
                                "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                extra.trim()
                            ),
                            steps,
                            socket_closed,
                        });
                    }
                    Some(BrainInput::ToolResult { command_id, result })
                        if command_id == cmd_id =>
                    {
                        if let ResultMsg::Nack {
                            current_revision, ..
                        } = &result
                        {
                            latest_scene_rev = *current_revision;
                            if let Some((_, rev)) = last_observation.as_mut() {
                                *rev = *current_revision;
                            }
                        }
                        launch_result = Some(result);
                        while let Some(next_item) =
                            tokio::task::unconstrained(input.next()).now_or_never()
                        {
                            match next_item {
                                Some(BrainInput::Observation {
                                    observation,
                                    scene_revision,
                                }) => {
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
                                Some(other) => {
                                    buffered_inputs.push_back(other);
                                    break;
                                }
                                None => {
                                    *open = false;
                                    break;
                                }
                            }
                        }
                        launch_done = true;
                    }
                    Some(_) => {}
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
                    // Process any trailing inputs preserved during fast-launch before returning/snapping.
                    while let Some(buffered) = buffered_inputs.pop_front() {
                        match buffered {
                            BrainInput::Observation {
                                observation,
                                scene_revision,
                            } => {
                                latest_scene_rev = scene_revision;
                                *last_observation = Some((observation, scene_revision));
                            }
                            BrainInput::Audio(pcm) => {
                                if let Some(pre_roll) = busy_voice.push(pcm) {
                                    return Ok(TaskOutcome::VoiceInterrupted {
                                        pre_roll,
                                        socket_closed,
                                    });
                                }
                            }
                            BrainInput::Text(extra) if !extra.trim().is_empty() => {
                                return Ok(TaskOutcome::Completed {
                                    report: format!(
                                        "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                        extra.trim()
                                    ),
                                    steps,
                                    socket_closed,
                                });
                            }
                            _ => {}
                        }
                    }
                    // For direct `open_url` fast-launches, wait reactively with `Action::WaitFor`
                    // (returns in ~200ms once pixels change instead of hardcoded 1150ms/900ms sleeps!)
                    if fast.intent == "open_url" && !ctx.cancellation_token.is_cancelled() {
                        let cur_title_now = last_observation
                            .as_ref()
                            .and_then(|(o, _)| o.active_window.as_ref())
                            .map(|w| w.title.as_str());
                        if is_browser_loading_shell(cur_title_now, &fast.target) {
                            *live_seq += 1;
                            let wait_id = format!("skydive_wait_{task_seq}_{}", *live_seq);
                            let _ = events
                                .emit(BrainEvent::Update {
                                    envelope: Envelope {
                                        session_id: ctx.session_id.clone(),
                                        generation_id: ctx.generation_id,
                                        seq: *live_seq,
                                        command_id: wait_id.clone(),
                                        observation_id: None,
                                        scene_revision: latest_scene_rev,
                                    },
                                    update: Update::Ready(Action::WaitFor {
                                        condition: WaitCondition::Change,
                                        timeout_ms: 2500,
                                        poll_ms: Some(100),
                                        roi: None,
                                        min_change_fraction: Some(0.02),
                                    }),
                                })
                                .await;
                            let wait_deadline =
                                tokio::time::Instant::now() + std::time::Duration::from_millis(2900);
                            loop {
                                tokio::select! {
                                    biased;
                                    _ = ctx.cancellation_token.cancelled() => {
                                        return Ok(TaskOutcome::Cancelled);
                                    }
                                    _ = tokio::time::sleep_until(wait_deadline) => break,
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
                                        Some(BrainInput::Text(extra)) if !extra.trim().is_empty() => {
                                            return Ok(TaskOutcome::Completed {
                                                report: format!(
                                                    "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                                    extra.trim()
                                                ),
                                                steps,
                                                socket_closed,
                                            });
                                        }
                                        Some(BrainInput::ToolResult { command_id, result }) if command_id == wait_id => {
                                            if let ResultMsg::Nack { current_revision, .. } = &result {
                                                latest_scene_rev = *current_revision;
                                            }
                                            while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                                                match next_item {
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
                                                    Some(other) => {
                                                        buffered_inputs.push_back(other);
                                                        break;
                                                    }
                                                    None => {
                                                        *open = false;
                                                        break;
                                                    }
                                                }
                                            }
                                            break;
                                        }
                                        Some(other) => {
                                            buffered_inputs.push_back(other);
                                        }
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
                                            if live_tool_cancelled(&value, &live_call_id) {
                                                return Ok(TaskOutcome::Cancelled);
                                            }
                                        }
                                        Ok(None) | Err(_) => socket_closed = true,
                                    }
                                }
                            }
                        }
                        *live_seq += 1;
                        let snap_id = format!("skydive_snap_{task_seq}_{}", *live_seq);
                        let _ = events
                            .emit(BrainEvent::Update {
                                envelope: Envelope {
                                    session_id: ctx.session_id.clone(),
                                    generation_id: ctx.generation_id,
                                    seq: *live_seq,
                                    command_id: snap_id.clone(),
                                    observation_id: None,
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
                                    Some(BrainInput::Text(extra)) if !extra.trim().is_empty() => {
                                        return Ok(TaskOutcome::Completed {
                                            report: format!(
                                                "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                                extra.trim()
                                            ),
                                            steps,
                                            socket_closed,
                                        });
                                    }
                                    Some(BrainInput::ToolResult { command_id, result }) if command_id == snap_id => {
                                        let _ = &result;
                                        while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                                            match next_item {
                                                Some(BrainInput::Observation { observation, scene_revision }) => {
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
                                                Some(other) => {
                                                    buffered_inputs.push_back(other);
                                                    break;
                                                }
                                                None => {
                                                    *open = false;
                                                    break;
                                                }
                                            }
                                        }
                                        break;
                                    }
                                    Some(other) => {
                                        buffered_inputs.push_back(other);
                                    }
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
                                        if live_tool_cancelled(&value, &live_call_id) {
                                            return Ok(TaskOutcome::Cancelled);
                                        }
                                    }
                                    Ok(None) | Err(_) => socket_closed = true,
                                }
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

    // Drain any preserved trailing inputs captured during initial sync / fast-launch.
    while let Some(buffered) = buffered_inputs.pop_front() {
        match buffered {
            BrainInput::Observation {
                observation,
                scene_revision,
            } => {
                latest_scene_rev = scene_revision;
                *last_observation = Some((observation, scene_revision));
            }
            BrainInput::Audio(pcm) => {
                if let Some(pre_roll) = busy_voice.push(pcm) {
                    return Ok(TaskOutcome::VoiceInterrupted {
                        pre_roll,
                        socket_closed,
                    });
                }
            }
            BrainInput::Text(extra) if !extra.trim().is_empty() => {
                return Ok(TaskOutcome::Completed {
                    report: format!(
                        "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                        extra.trim()
                    ),
                    steps,
                    socket_closed,
                });
            }
            _ => {}
        }
    }

    let exec_cancel = ctx.cancellation_token.child_token();
    let exec_session_id = format!("{}-skydive-{task_seq}", ctx.session_id);
    // Always evict this ephemeral task session from `Chat::transcripts` on every exit path!
    let _transcript_cleanup = TranscriptCleanup {
        executor: Arc::clone(&executor),
        session_id: exec_session_id.clone(),
    };
    let exec_ctx = Ctx {
        session_id: exec_session_id,
        generation_id: ctx.generation_id,
        deadline: ctx.deadline,
        cancellation_token: exec_cancel.clone(),
    };
    let (exec_tx, mut exec_rx) = mpsc::channel::<BrainInput>(64);
    let mut outbox = ExecOutbox::new();
    if let Some((obs, rev)) = last_observation.clone() {
        outbox.push_observation(obs, rev);
    }
    let exec_goal = match prepass_note {
        Some(note) => format!("{goal}\n\n{note}"),
        None => goal.clone(),
    };
    outbox.push_other(BrainInput::Text(exec_goal));
    outbox.flush_nonblocking(&exec_tx);

    let mut exec_events = executor.open(
        exec_ctx,
        stream::poll_fn(move |cx| exec_rx.poll_recv(cx)).boxed(),
    );

    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(18),
        Duration::from_secs(18),
    );
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut report = String::new();

    loop {
        tokio::select! {
            biased;
            _ = ctx.cancellation_token.cancelled() => {
                exec_cancel.cancel();
                crate::session_log::record("skydive_task_cancelled", json!({ "task_seq": task_seq, "reason": "ctx_cancelled", "steps": steps }));
                return Ok(TaskOutcome::Cancelled);
            }
            _ = keepalive.tick() => {
                // Keep Owner's `model_timeout` refreshed during multi-minute autonomous games/tasks
                // without spamming an empty TextDelta before every single Update!
                let _ = events.emit(BrainEvent::TextDelta(String::new())).await;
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
            permit = exec_tx.reserve(), if !outbox.is_empty() => {
                match permit {
                    Ok(permit) => {
                        if let Some(item) = outbox.pop_front() {
                            permit.send(item);
                        }
                        outbox.flush_nonblocking(&exec_tx);
                    }
                    Err(_) => {
                        outbox.clear();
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
                        outbox.push_observation(observation, scene_revision);
                        outbox.flush_nonblocking(&exec_tx);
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
                        // preserving strict FIFO order for subsequent ToolResult items and never
                        // dropping Audio or crashing Chat with mid-task Text!
                        let mut trailing = VecDeque::new();
                        let mut text_interrupt: Option<String> = None;
                        while let Some(next_item) = tokio::task::unconstrained(input.next()).now_or_never() {
                            match next_item {
                                Some(BrainInput::Observation { observation, scene_revision }) => {
                                    latest_scene_rev = scene_revision;
                                    *last_observation = Some((observation.clone(), scene_revision));
                                    outbox.push_observation(observation, scene_revision);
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
                                    if !extra.trim().is_empty() {
                                        text_interrupt = Some(extra);
                                    }
                                    break;
                                }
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
                        if let Some(extra) = text_interrupt {
                            exec_cancel.cancel();
                            crate::session_log::record(
                                "skydive_task_text_interrupt",
                                json!({ "task_seq": task_seq, "steps": steps }),
                            );
                            return Ok(TaskOutcome::Completed {
                                report: format!(
                                    "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                    extra.trim()
                                ),
                                steps,
                                socket_closed,
                            });
                        }
                        outbox.push_other(BrainInput::ToolResult { command_id, result });
                        while let Some(other) = trailing.pop_front() {
                            outbox.push_other(other);
                        }
                        outbox.flush_nonblocking(&exec_tx);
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
                        if extra.trim().is_empty() {
                            continue;
                        }
                        // Cancel the active visual executor cleanly instead of forwarding Text into
                        // Chat while pending tool results exist (which would crash with "Missing tool results").
                        exec_cancel.cancel();
                        crate::session_log::record(
                            "skydive_task_text_interrupt",
                            json!({ "task_seq": task_seq, "steps": steps }),
                        );
                        return Ok(TaskOutcome::Completed {
                            report: format!(
                                "Aufgabe nach {steps} Schritten durch neue Benutzereingabe unterbrochen: {}",
                                extra.trim()
                            ),
                            steps,
                            socket_closed,
                        });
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
                        if live_tool_cancelled(&value, &live_call_id) {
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
    let status = if report_is_uncertain_or_failed(&final_report) {
        "uncertain"
    } else {
        "completed"
    };
    crate::session_log::record(
        "skydive_task_complete",
        json!({
            "task_seq": task_seq,
            "steps": steps,
            "status": status,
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

        // Media playback and substring false positives must stay quick-executor
        assert!(!is_long_horizon_goal("Play the latest video on YouTube", false));
        assert!(!is_long_horizon_goal("Play my favorite song on Spotify", false));
        assert!(!is_long_horizon_goal("Change the background color", false));
        assert!(!is_long_horizon_goal("Lies den technischen Artikel", false));
    }

    #[test]
    fn fast_launch_blocks_false_positive_tabs_and_focus_stealing() {
        // Closing X button must NEVER open x.com
        assert!(detect_fast_launch("Mach das X oben rechts zu", None).is_none());
        assert!(detect_fast_launch("Mach das Fenster zu", None).is_none());
        assert!(detect_fast_launch("Mach den Ton aus", None).is_none());
        // Explicit X open phrasing works (unless already on X)
        let open_x = detect_fast_launch("Öffne X", None).expect("explicit open X");
        assert_eq!(open_x.target, "https://x.com");
        assert!(
            detect_fast_launch("Öffne X", Some("Home / X - Google Chrome")).is_none()
        );
        assert!(detect_fast_launch("Mach bitte Blender auf", None).is_some());

        // Whole-word / modifier guards for settings, editor, paint
        assert!(detect_fast_launch("Open video editor", None).is_none());
        assert!(detect_fast_launch("Open code editor", None).is_none());
        assert!(detect_fast_launch("Open painting app", None).is_none());
        assert!(detect_fast_launch("Öffne die Einstellungen", Some("Discord")).is_none());
        assert!(detect_fast_launch("Open Telegram settings", None).is_none());
        assert_eq!(
            detect_fast_launch("Öffne Windows Einstellungen", Some("Discord"))
                .unwrap()
                .target,
            "Settings"
        );

        // Brand parsing + deep links + URL validation
        assert_eq!(url_host_brand("https://x.com").as_deref(), Some("x"));
        assert_eq!(
            url_host_brand("https://open.spotify.com/track/123").as_deref(),
            Some("spotify")
        );
        assert_eq!(
            url_host_brand("https://store.steampowered.com/app/10").as_deref(),
            Some("steam")
        );
        assert!(is_specific_deep_link("https://www.youtube.com/watch?v=abc123"));
        assert!(is_specific_deep_link("https://github.com/lymvista/DeskDive"));
        assert!(!is_specific_deep_link("https://www.migros.ch/de/search?query=Mangos"));
        assert!(validate_direct_url("https://user:pass@evil.example/").is_none());
        assert!(validate_direct_url("javascript:alert(1)").is_none());
        assert!(validate_direct_url("https://example.com/path").is_some());

        // Deep link on same domain is NOT suppressed
        let yt_deep = detect_fast_launch(
            "Open https://www.youtube.com/watch?v=abc123",
            Some("YouTube - Google Chrome"),
        )
        .expect("deep link should open");
        assert_eq!(yt_deep.target, "https://www.youtube.com/watch?v=abc123");

        // Interactive followup word-boundary check doesn't false-trigger on substrings
        assert!(!goal_has_interactive_followup("Show the display legal example"));
        assert!(goal_has_interactive_followup("Open Migros and leg Mangos in den Warenkorb"));
    }

    #[test]
    fn fast_launch_direct_search_urls_docs_new_and_here_guard() {
        let yt_de = detect_fast_launch("Suche auf YouTube nach Rust Tutorials", None)
            .expect("DE YouTube search");
        assert_eq!(yt_de.intent, "open_url");
        assert_eq!(
            yt_de.target,
            "https://www.youtube.com/results?search_query=Rust+Tutorials"
        );
        assert!(yt_de.is_only_open);
        assert!(yt_de.is_direct_search);

        let yt_en = detect_fast_launch("Search YouTube for Lo-Fi beats", None)
            .expect("EN YouTube search");
        assert_eq!(
            yt_en.target,
            "https://www.youtube.com/results?search_query=Lo-Fi+beats"
        );
        assert!(yt_en.is_only_open);

        let gh = detect_fast_launch("Search GitHub for deskdive rust", None)
            .expect("GitHub search");
        assert_eq!(gh.target, "https://github.com/search?q=deskdive+rust");

        let g = detect_fast_launch("Suche auf Google nach Wetter Diepoldsau", None)
            .expect("Google search");
        assert_eq!(g.target, "https://www.google.com/search?q=Wetter+Diepoldsau");

        let wiki_de = detect_fast_launch("Suche auf Wikipedia nach Zürich", None)
            .expect("DE Wikipedia");
        assert!(wiki_de.target.starts_with("https://de.wikipedia.org/w/index.php?search="));

        let wiki_en = detect_fast_launch("Search Wikipedia for Rust", None)
            .expect("EN Wikipedia");
        assert_eq!(wiki_en.target, "https://en.wikipedia.org/w/index.php?search=Rust");

        let migros = detect_fast_launch("Suche bei Migros nach Bio Äpfel", None)
            .expect("Migros search");
        assert!(migros.target.starts_with("https://www.migros.ch/de/search?query="));

        let coop = detect_fast_launch("Suche auf Coop nach Milch", None)
            .expect("Coop search");
        assert_eq!(coop.target, "https://www.coop.ch/de/search/?text=Milch");

        let galaxus = detect_fast_launch("Suche auf Galaxus nach OLED Monitor", None)
            .expect("Galaxus search");
        assert_eq!(galaxus.target, "https://www.galaxus.ch/de/search?q=OLED+Monitor");

        let digitec = detect_fast_launch("Suche auf Digitec nach RTX 5090", None)
            .expect("Digitec search");
        assert_eq!(digitec.target, "https://www.digitec.ch/de/search?q=RTX+5090");

        let amazon = detect_fast_launch("Search Amazon for USB C cable", None)
            .expect("Amazon search");
        assert_eq!(amazon.target, "https://www.amazon.de/s?k=USB+C+cable");

        // Followup action after search must NOT be only_open
        let yt_play = detect_fast_launch("Suche auf YouTube nach Katze und spiel das erste Video ab", None)
            .expect("YouTube search + play");
        assert!(!yt_play.is_only_open);

        // docs.new short-circuits
        let doc_de = detect_fast_launch("Neues Google Doc", None).expect("DE docs.new");
        assert_eq!(doc_de.target, "https://docs.new");
        assert!(doc_de.is_only_open);
        let doc_en = detect_fast_launch("New Google Doc", None).expect("EN docs.new");
        assert_eq!(doc_en.target, "https://docs.new");
        let doc_url = detect_fast_launch("Öffne docs.new", None).expect("docs.new");
        assert_eq!(doc_url.target, "https://docs.new");

        // CRITICAL guard: NEVER trigger on "suche hier nach ..." / "search here for ..."
        assert!(detect_fast_launch("Suche hier nach Mangos", Some("Migros - Google Chrome")).is_none());
        assert!(detect_fast_launch("search here for headphones", Some("Amazon - Google Chrome")).is_none());
        assert!(detect_fast_launch("Suche auf YouTube hier nach Cats", Some("YouTube - Google Chrome")).is_none());

        // Uncertain report classifier
        assert!(report_is_uncertain_or_failed("STEP_LIMIT: reached 180 steps"));
        assert!(report_is_uncertain_or_failed("Ausführungsfehler nach 2 Schritten: timeout"));
        assert!(report_is_uncertain_or_failed("Konnte den Button nicht finden"));
        assert!(!report_is_uncertain_or_failed("YouTube wurde geöffnet."));
    }
}
