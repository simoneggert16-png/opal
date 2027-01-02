//! Recognizes exact local DE+EN+ZH commands (Freefall v0.6 + BUA Dive v6 $0 fast-path)
//! and hands their updates to the control gate.
use std::time::Duration;

use tokio::time::Instant;
use url::Url;

use super::{Action, ControlError, NormPoint, ResultMsg, Target, Update, gate, native, work};
use crate::desktop::{MouseButton, Primitive, Receipt, SemanticNode, SemanticOp, WindowInfo};

const REPEAT_SCROLL_TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InstantAction {
    pub update: Update,
    pub browser_only: bool,
    pub at_cursor: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct InstantContext<'a> {
    pub active_window: Option<&'a WindowInfo>,
    pub last_scroll: Option<(Instant, i32)>,
    pub semantic_nodes: Option<&'a [SemanticNode]>,
}

/// Only called by the owner after normal submission and any required review.
/// These targets are already known. Neither grounding nor model verification is needed.
#[allow(dead_code)]
pub(super) async fn execute(
    work: &mut work::Work,
    update: Update,
) -> Result<ResultMsg, ControlError> {
    execute_action(work, update, true, false).await
}

pub(super) async fn execute_action(
    work: &mut work::Work,
    update: Update,
    browser_only: bool,
    at_cursor: bool,
) -> Result<ResultMsg, ControlError> {
    let receipt = match update {
        Update::Ready(Action::Scroll {
            target: Target::Point(target),
            delta,
        }) => {
            let before = work.before().await?;
            work.apply(before.observation_id, Primitive::Scroll { target, delta })
                .await?
        }
        Update::Ready(Action::Click {
            target: Target::Point(target),
            button,
            count,
        }) => {
            let before = work.before().await?;
            let point = if at_cursor {
                before
                    .pointer
                    .map(|p| p.point)
                    .unwrap_or(NormPoint { x: 0.5, y: 0.5 })
            } else {
                target
            };
            work.apply(
                before.observation_id,
                Primitive::Click {
                    point,
                    button,
                    count,
                },
            )
            .await?
        }
        Update::Ready(Action::Click {
            target: Target::Node(node_id),
            ..
        }) => {
            let started_at = Instant::now();
            let keep_mouse_free = crate::models::brain::live_media::is_keep_mouse_free();
            let observation_id = work
                .last
                .as_ref()
                .map(|o| o.observation_id)
                .unwrap_or_default();
            work.desktop
                .act_semantic(node_id, SemanticOp::Press, keep_mouse_free)?;
            Receipt {
                observation_id,
                started_at,
                completed_at: Instant::now(),
            }
        }
        Update::Ready(Action::Key { chord }) => {
            let before = work.capture(work.capture_request.clone()).await?;
            if browser_only && !is_browser(before.active_window.as_ref()) {
                return Ok(ResultMsg::Failed(
                    "Focused window is no longer a browser".into(),
                ));
            }
            work.apply(before.observation_id, Primitive::Key { chord })
                .await?
        }
        Update::SemanticAction { intent, target, .. }
            if matches!(
                intent.as_str(),
                "open_url" | "launch_app" | "open_folder" | "search_url"
            ) =>
        {
            let observation_id = work
                .last
                .as_ref()
                .map(|o| o.observation_id)
                .unwrap_or_default();
            let started_at = Instant::now();
            work.wait(native::launch_with_cancel(
                &intent,
                &target,
                work.ctx.cancellation_token.child_token(),
            ))
            .await?;
            Receipt {
                observation_id,
                started_at,
                completed_at: Instant::now(),
            }
        }
        _ => {
            return Err(ControlError::InvalidRequest(
                "Unsupported local command".into(),
            ));
        }
    };
    Ok(work::executed(receipt, None))
}

#[cfg(test)]
pub(super) fn parse(text: &str) -> Option<Update> {
    parse_with_context(text, InstantContext::default())
        .filter(|action| !action.browser_only)
        .map(|action| action.update)
}

#[cfg(test)]
pub(super) fn parse_browser(text: &str, active_window: Option<&WindowInfo>) -> Option<Update> {
    parse_with_context(
        text,
        InstantContext {
            active_window,
            ..InstantContext::default()
        },
    )
    .filter(|action| action.browser_only)
    .map(|action| action.update)
}

pub(super) fn parse_with_context(text: &str, ctx: InstantContext<'_>) -> Option<InstantAction> {
    let raw = text.trim();
    if raw.is_empty() || raw.chars().count() > 160 {
        return None;
    }
    let stripped = strip_polite(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if has_composite_connector(&lower) {
        return None;
    }

    // 1. Open URL / bare hostname / known user folder / safe app / docs.new
    if let Some(rest) = strip_open_prefix(trimmed) {
        if let Some(update) = parse_open_target(rest) {
            return Some(InstantAction {
                update,
                browser_only: false,
                at_cursor: false,
            });
        }
        return None;
    }

    let phrase = normalize_phrase(&lower);
    let phrase = phrase.trim_end_matches(['.', '!', '。', '！', '?']);

    // 2. Clear overlay
    if matches!(
        phrase,
        "clear" | "clear screen" | "clear annotations" | "clear overlay" | "清除标注" | "清空标注"
            | "overlay löschen" | "overlay loeschen" | "markierungen löschen" | "markierungen loeschen"
    ) {
        return Some(InstantAction {
            update: Update::Ready(Action::Clear),
            browser_only: false,
            at_cursor: false,
        });
    }

    // 3. New Google Doc (`docs.new`)
    if matches!(
        phrase,
        "new google doc" | "new doc" | "neues dokument" | "neues google doc" | "google doc öffnen" | "google doc oeffnen"
    ) {
        return Some(InstantAction {
            update: Update::SemanticAction {
                intent: "open_url".into(),
                target: "https://docs.new".into(),
                expected_effect: "Open Google Doc".into(),
            },
            browser_only: false,
            at_cursor: false,
        });
    }

    // 4. Direct search URLs (EN + DE + CH/DE retail allowlist)
    if let Some(update) = parse_search_command(trimmed) {
        return Some(InstantAction {
            update,
            browser_only: false,
            at_cursor: false,
        });
    }

    // 5. Repeat scroll memory (15s TTL)
    if let Some((at, last_delta)) = ctx.last_scroll
        && at.elapsed() <= REPEAT_SCROLL_TTL
        && last_delta != 0
    {
        if let Some(delta) = repeat_scroll_delta(phrase, last_delta) {
            return Some(InstantAction {
                update: Update::Ready(Action::Scroll {
                    target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                    delta,
                }),
                browser_only: false,
                at_cursor: false,
            });
        }
    }

    // 6. Scroll commands (simple, fractional pages, multi-pages, capped at +-20)
    if let Some(delta) = scroll_delta(phrase) {
        return Some(InstantAction {
            update: Update::Ready(Action::Scroll {
                target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                delta,
            }),
            browser_only: false,
            at_cursor: false,
        });
    }

    // 7. Pointer clicks at cursor
    if let Some((button, count)) = parse_cursor_click(phrase) {
        return Some(InstantAction {
            update: Update::Ready(Action::Click {
                target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                button,
                count,
            }),
            browser_only: false,
            at_cursor: true,
        });
    }

    // 8. Global & browser-guarded shortcuts (reject quotes!)
    if !contains_quote(trimmed) {
        if let Some(chord) = parse_global_shortcut(phrase) {
            return Some(InstantAction {
                update: Update::Ready(Action::Key { chord }),
                browser_only: false,
                at_cursor: false,
            });
        }
        if is_browser(ctx.active_window)
            && let Some(chord) = parse_browser_shortcut(phrase)
        {
            return Some(InstantAction {
                update: Update::Ready(Action::Key { chord }),
                browser_only: true,
                at_cursor: false,
            });
        }
    }

    // 9. Named UIA button click ONLY when exactly 1 enabled non-password match exists
    if !contains_quote(trimmed)
        && let Some(nodes) = ctx.semantic_nodes
        && let Some(node_id) = match_named_uia_button(trimmed, nodes)
    {
        return Some(InstantAction {
            update: Update::Ready(Action::Click {
                target: Target::Node(node_id),
                button: MouseButton::Left,
                count: 1,
            }),
            browser_only: false,
            at_cursor: false,
        });
    }

    None
}

fn contains_quote(text: &str) -> bool {
    text.contains(['"', '\'', '“', '”', '„', '«', '»', '`'])
}

fn normalize_phrase(lower: &str) -> String {
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_polite(text: &str) -> &str {
    const PREFIXES: &[&str] = &[
        "hey opal",
        "ok opal",
        "okay opal",
        "hallo opal",
        "hi opal",
        "opal",
        "could you please",
        "can you please",
        "would you please",
        "könntest du bitte",
        "koenntest du bitte",
        "kannst du bitte",
        "würdest du bitte",
        "wuerdest du bitte",
        "could you",
        "can you",
        "would you",
        "könntest du",
        "koenntest du",
        "kannst du",
        "würdest du",
        "wuerdest du",
        "please",
        "bitte",
    ];
    const SUFFIXES: &[&str] = &[
        "thank you",
        "thanks",
        "danke schön",
        "danke schoen",
        "danke",
        "please",
        "bitte",
    ];

    let mut cur = text.trim();
    for _ in 0..2 {
        let before = cur;
        let lower = cur.to_lowercase();
        for prefix in PREFIXES {
            if lower.starts_with(prefix) {
                let tail = &cur[prefix.len()..];
                if let Some(first) = tail.chars().next()
                    && (first.is_whitespace() || first == ',' || first == ':' || first == '!')
                {
                    cur = tail.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '!'));
                    break;
                }
            }
        }
        let lower = cur.to_lowercase();
        let trimmed_end = cur.trim_end_matches(['.', '!', '?']);
        let lower_end = lower.trim_end_matches(['.', '!', '?']);
        for suffix in SUFFIXES {
            if lower_end.ends_with(suffix) && lower_end.len() > suffix.len() {
                let cut = lower_end.len() - suffix.len();
                if let Some(prev) = lower_end[..cut].chars().next_back()
                    && (prev.is_whitespace() || prev == ',')
                {
                    cur = trimmed_end[..cut].trim_end_matches(|c: char| c.is_whitespace() || c == ',');
                    break;
                }
            }
        }
        if cur == before {
            break;
        }
    }
    cur
}

fn has_composite_connector(lower: &str) -> bool {
    const CONNECTORS: &[&str] = &[
        " and ",
        " then ",
        " und ",
        " dann ",
        " danach ",
        " zuerst ",
        " nachdem ",
        " sowie ",
        " aber ",
        "然后",
        "接着",
        "并且",
        ";",
        "，",
        ",",
    ];
    CONNECTORS.iter().any(|conn| lower.contains(conn))
}

fn strip_open_prefix(text: &str) -> Option<&str> {
    let lower = text.to_lowercase();
    for prefix in ["open ", "öffne ", "oeffne ", "starte "] {
        if lower.starts_with(prefix) {
            return Some(text[prefix.len()..].trim());
        }
    }
    if lower.starts_with("mach ") && lower.ends_with(" auf") && text.len() > "mach  auf".len() {
        let inner = text["mach ".len()..text.len() - " auf".len()].trim();
        if !inner.is_empty() {
            return Some(inner);
        }
    }
    None
}

fn parse_open_target(raw: &str) -> Option<Update> {
    let target = raw.trim().trim_end_matches(['!', '?']);
    if target.is_empty() {
        return None;
    }
    // Full HTTP/HTTPS URL
    if let Some(url_update) = open_url(target) {
        return Some(url_update);
    }
    // Reject URLs with disallowed schemes (`file:`, `javascript:`, `ftp:`, etc.) or leading `-`
    if target.starts_with('-') || target.contains("://") {
        return None;
    }
    if let Some((scheme, _)) = target.split_once(':')
        && !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        && !target.starts_with("localhost:")
    {
        return None;
    }
    // Known user folders (validated against traversal/symlinks)
    if let Some(folder_key) = match_folder_alias(target) {
        if native::resolve_known_user_folder(folder_key).is_ok() {
            return Some(Update::SemanticAction {
                intent: "open_folder".into(),
                target: folder_key.into(),
                expected_effect: format!("Open {folder_key}"),
            });
        }
        return None;
    }
    // Bare hostname with real TLD (e.g. `open amazon.com.` or `open github.com`)
    if let Some(url_update) = open_bare_hostname(target) {
        return Some(url_update);
    }
    // Known safe desktop app (strictly reject shell/system interpreters)
    if let Some(app) = match_safe_app_alias(target) {
        if !gate::shell_interpreter_app(app) {
            return Some(Update::SemanticAction {
                intent: "launch_app".into(),
                target: app.into(),
                expected_effect: format!("Open {app}"),
            });
        }
    }
    None
}

fn open_url(target: &str) -> Option<Update> {
    if target.starts_with('-') || target.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let url = Url::parse(target).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| Update::SemanticAction {
        intent: "open_url".into(),
        target: target.into(),
        expected_effect: "Open URL".into(),
    })
}

fn open_bare_hostname(target: &str) -> Option<Update> {
    let trimmed = target.trim().trim_end_matches('.');
    if trimmed.is_empty()
        || trimmed.contains(|c: char| c.is_whitespace() || c.is_control())
        || trimmed.contains(['@', '\\', '?'])
        || trimmed.contains("..")
    {
        return None;
    }
    let (host, _rest) = match trimmed.split_once('/') {
        Some((h, p)) => (h, p),
        None => (trimmed, ""),
    };
    let (domain, tld) = host.rsplit_once('.')?;
    if domain.is_empty() || tld.is_empty() {
        return None;
    }
    let valid_label = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !host.split('.').all(valid_label) {
        return None;
    }
    const KNOWN_TLDS: &[&str] = &[
        "com", "org", "net", "edu", "gov", "io", "dev", "app", "ai", "ch", "de", "at", "fr", "uk",
        "eu", "co", "me", "tv", "gg", "new", "info", "biz", "xyz", "so", "sh", "to", "cc", "cloud",
        "news", "tech", "online", "store", "shop",
    ];
    let tld_lower = tld.to_ascii_lowercase();
    if !KNOWN_TLDS.contains(&tld_lower.as_str()) {
        return None;
    }
    let full = format!("https://{trimmed}");
    let parsed = Url::parse(&full).ok()?;
    (parsed.has_host() && parsed.username().is_empty() && parsed.password().is_none()).then(|| {
        Update::SemanticAction {
            intent: "open_url".into(),
            target: full,
            expected_effect: "Open URL".into(),
        }
    })
}

fn match_folder_alias(target: &str) -> Option<&'static str> {
    let lower = target
        .trim()
        .trim_end_matches('.')
        .to_lowercase();
    let cleaned = lower
        .strip_prefix("my ")
        .or_else(|| lower.strip_prefix("the "))
        .or_else(|| lower.strip_prefix("den "))
        .or_else(|| lower.strip_prefix("meinen "))
        .or_else(|| lower.strip_prefix("ordner "))
        .unwrap_or(&lower)
        .strip_suffix(" folder")
        .or_else(|| lower.strip_suffix(" ordner"))
        .unwrap_or(&lower)
        .trim();
    match cleaned {
        "desktop" | "schreibtisch" => Some("desktop"),
        "downloads" | "download" => Some("downloads"),
        "documents" | "dokumente" | "docs" => Some("documents"),
        "pictures" | "bilder" | "photos" | "fotos" => Some("pictures"),
        "music" | "musik" => Some("music"),
        "videos" | "movies" | "filme" => Some("videos"),
        "home" | "benutzerordner" => Some("home"),
        _ => None,
    }
}

fn match_safe_app_alias(target: &str) -> Option<&'static str> {
    let lower = target.trim().trim_end_matches('.').to_lowercase();
    match lower.as_str() {
        "notepad" | "editor" => Some("Notepad"),
        "calculator" | "rechner" | "calc" => Some("Calculator"),
        "paint" | "mspaint" | "ms paint" => Some("Paint"),
        "chrome" | "google chrome" => Some("Google Chrome"),
        "edge" | "microsoft edge" => Some("Microsoft Edge"),
        "firefox" | "mozilla firefox" => Some("Mozilla Firefox"),
        "brave" => Some("Brave"),
        "spotify" => Some("Spotify"),
        "discord" => Some("Discord"),
        "whatsapp" => Some("WhatsApp"),
        "obsidian" => Some("Obsidian"),
        "notion" => Some("Notion"),
        "vscode" | "vs code" | "visual studio code" => Some("Visual Studio Code"),
        "steam" => Some("Steam"),
        "vlc" => Some("VLC"),
        "word" | "microsoft word" => Some("Word"),
        "excel" | "microsoft excel" => Some("Excel"),
        "powerpoint" | "microsoft powerpoint" => Some("PowerPoint"),
        "onenote" | "microsoft onenote" => Some("OneNote"),
        "settings" | "einstellungen" => Some("Settings"),
        "task manager" | "taskmanager" | "task-manager" => Some("Task Manager"),
        "snipping tool" | "snippingtool" => Some("Snipping Tool"),
        "blender" => Some("Blender"),
        "capcut" => Some("CapCut"),
        "audacity" => Some("Audacity"),
        "cursor" => Some("Cursor"),
        _ => None,
    }
}

fn canonical_search_site(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "youtube" | "yt" => Some("youtube"),
        "google" => Some("google"),
        "github" | "gh" => Some("github"),
        "wikipedia" | "wiki" => Some("wikipedia"),
        "migros" => Some("migros"),
        "coop" => Some("coop"),
        "galaxus" => Some("galaxus"),
        "digitec" => Some("digitec"),
        "amazon" => Some("amazon"),
        "rewe" => Some("rewe"),
        "edeka" => Some("edeka"),
        _ => None,
    }
}

fn find_ci(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let lower_hay = haystack.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_hay.len() == haystack.len() {
        let start = lower_hay.find(&lower_needle)?;
        return Some((start, start + lower_needle.len()));
    }
    // Fallback for characters whose lowercase changes UTF-8 byte length.
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let mut char_bounds: Vec<(usize, char)> = haystack.char_indices().collect();
    char_bounds.push((haystack.len(), '\0'));
    for i in 0..char_bounds.len().saturating_sub(1) {
        let mut expanded = Vec::new();
        for j in i..char_bounds.len().saturating_sub(1) {
            expanded.extend(char_bounds[j].1.to_lowercase());
            if expanded.len() == needle_chars.len() && expanded == needle_chars {
                return Some((char_bounds[i].0, char_bounds[j + 1].0));
            }
            if expanded.len() >= needle_chars.len() {
                break;
            }
        }
    }
    None
}

fn rfind_ci(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let lower_hay = haystack.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_hay.len() == haystack.len() {
        let start = lower_hay.rfind(&lower_needle)?;
        return Some((start, start + lower_needle.len()));
    }
    let mut best = None;
    let mut offset = 0;
    while offset < haystack.len() {
        let Some((s, e)) = find_ci(&haystack[offset..], needle) else {
            break;
        };
        best = Some((offset + s, offset + e));
        let step = haystack[offset + s..].chars().next().map_or(1, char::len_utf8);
        offset += s + step;
    }
    best
}

fn strip_ci_prefix<'a>(haystack: &'a str, prefix: &str) -> Option<&'a str> {
    let (start, end) = find_ci(haystack, prefix)?;
    (start == 0).then(|| &haystack[end..])
}

fn parse_search_command(trimmed: &str) -> Option<Update> {
    let clean = trimmed.trim().trim_end_matches(['.', '!', '?']);

    let make = |site: &str, query: &str| -> Option<Update> {
        let canon = canonical_search_site(site)?;
        let q = query
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '„'));
        native::build_allowlisted_search_url(canon, q).ok()?;
        Some(Update::SemanticAction {
            intent: "search_url".into(),
            target: format!("{canon}:{q}"),
            expected_effect: format!("Search {canon}"),
        })
    };

    // EN: `search <site> for <query>` | `search for <query> on <site>`
    if let Some(rest) = strip_ci_prefix(clean, "search ") {
        if let Some((pos, end)) = find_ci(rest, " for ") {
            if let Some(u) = make(&rest[..pos], &rest[end..]) {
                return Some(u);
            }
        }
        if let Some(after_for) = strip_ci_prefix(rest, "for ") {
            if let Some((pos, end)) = rfind_ci(after_for, " on ") {
                if let Some(u) = make(&after_for[end..], &after_for[..pos]) {
                    return Some(u);
                }
            }
        }
    }

    // DE: `(suche|such) auf <site> nach <query>` | `(suche|such) nach <query> auf <site>` | `(suche|such) <query> auf <site>`
    for prefix in ["suche ", "such "] {
        if let Some(rest) = strip_ci_prefix(clean, prefix) {
            if let Some(after_auf) = strip_ci_prefix(rest, "auf ") {
                if let Some((pos, end)) = find_ci(after_auf, " nach ") {
                    if let Some(u) = make(&after_auf[..pos], &after_auf[end..]) {
                        return Some(u);
                    }
                }
            }
            if let Some(after_nach) = strip_ci_prefix(rest, "nach ") {
                if let Some((pos, end)) = rfind_ci(after_nach, " auf ") {
                    if let Some(u) = make(&after_nach[end..], &after_nach[..pos]) {
                        return Some(u);
                    }
                }
            }
            if let Some((pos, end)) = rfind_ci(rest, " auf ") {
                if let Some(u) = make(&rest[end..], &rest[..pos]) {
                    return Some(u);
                }
            }
        }
    }

    // Direct shorthand: `google <query>`, `google nach <query>`
    if let Some(rest) = strip_ci_prefix(clean, "google ") {
        let rest = rest.trim();
        let query = strip_ci_prefix(rest, "nach ").map(str::trim).unwrap_or(rest);
        return make("google", query);
    }

    None
}

fn repeat_scroll_delta(phrase: &str, last_delta: i32) -> Option<i32> {
    match phrase {
        "again" | "more" | "nochmal" | "noch mal" | "weiter scrollen" | "mehr" => Some(last_delta),
        "a little more" | "bit more" | "a bit more" | "little more" | "ein bisschen mehr"
        | "etwas mehr" => {
            let half = (last_delta.abs() / 2).max(1);
            Some(last_delta.signum() * half)
        }
        _ => None,
    }
}

fn parse_small_count(token: &str) -> Option<i32> {
    match token {
        "one" | "ein" | "eine" | "einen" => Some(1),
        "two" | "zwei" => Some(2),
        "three" | "drei" => Some(3),
        "four" | "vier" => Some(4),
        "five" | "fünf" | "fuenf" => Some(5),
        _ if !token.is_empty() && token.bytes().all(|c| c.is_ascii_digit()) => {
            let value = token
                .bytes()
                .fold(0i32, |acc, d| (acc * 10 + i32::from(d - b'0')).min(20));
            (value > 0).then_some(value)
        }
        _ => None,
    }
}

fn scroll_delta(phrase: &str) -> Option<i32> {
    // Positive = up (X11 button 4), Negative = down (X11 button 5).
    match phrase {
        "scroll up" | "hoch scrollen" | "nach oben scrollen" | "向上滚" => return Some(3),
        "scroll down" | "runter scrollen" | "nach unten scrollen" | "向下滚" => return Some(-3),
        "page up" | "seite hoch" | "eine seite hoch" | "seite nach oben" => return Some(8),
        "page down" | "seite runter" | "eine seite runter" | "seite nach unten" => return Some(-8),
        "half a page up" | "half page up" | "halbe seite hoch" | "halbe seite nach oben" => {
            return Some(4)
        }
        "half a page down" | "half page down" | "halbe seite runter" | "halbe seite nach unten" => {
            return Some(-4)
        }
        _ => {}
    }

    // EN: `scroll up/down <N> [page|pages|step|steps]`
    if let Some(rest) = phrase.strip_prefix("scroll ") {
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() == 2 {
            let sign = match parts[0] {
                "up" => 1,
                "down" => -1,
                _ => return None,
            };
            let steps = parse_small_count(parts[1])?;
            return Some(sign * steps.min(20));
        }
        if parts.len() == 3 {
            let sign = match parts[0] {
                "up" => 1,
                "down" => -1,
                _ => return None,
            };
            let count = parse_small_count(parts[1])?;
            let unit = match parts[2] {
                "page" | "pages" => 8,
                "step" | "steps" => 1,
                _ => return None,
            };
            return Some(sign * (count * unit).clamp(1, 20));
        }
    }

    // DE: `<N> seite(n) hoch|runter`
    let parts: Vec<&str> = phrase.split_whitespace().collect();
    if parts.len() == 3 && matches!(parts[1], "seite" | "seiten") {
        let count = parse_small_count(parts[0])?;
        let sign = match parts[2] {
            "hoch" | "rauf" => 1,
            "runter" | "hinunter" => -1,
            _ => return None,
        };
        return Some(sign * (count * 8).clamp(1, 20));
    }
    if parts.len() == 4
        && parts[0] == "halbe"
        && parts[1] == "seite"
        && parts[2] == "nach"
    {
        return match parts[3] {
            "oben" => Some(4),
            "unten" => Some(-4),
            _ => None,
        };
    }

    None
}

fn parse_cursor_click(phrase: &str) -> Option<(MouseButton, u8)> {
    match phrase {
        "click" | "click here" | "left click" | "klick" | "klicke" | "hier klicken"
        | "linksklick" => Some((MouseButton::Left, 1)),
        "double click" | "doppelklick" => Some((MouseButton::Left, 2)),
        "right click" | "rechtsklick" => Some((MouseButton::Right, 1)),
        _ => None,
    }
}

fn parse_global_shortcut(phrase: &str) -> Option<Vec<String>> {
    let modifier = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let preset: Option<&[&str]> = match phrase {
        "undo" | "undo that" | "rückgängig" | "rueckgaengig" | "mach das rückgängig" => {
            Some(&[modifier, "z"])
        }
        "redo" | "wiederherstellen" => Some(&[modifier, "Shift", "z"]),
        "zoom in" | "reinzoomen" | "vergrößern" | "vergroessern" => Some(&[modifier, "="]),
        "zoom out" | "rauszoomen" | "verkleinern" => Some(&[modifier, "-"]),
        _ => None,
    };
    if let Some(keys) = preset {
        return Some(keys.iter().map(|k| (*k).to_owned()).collect());
    }
    // `press <chord>` / `drück <chord>` / `drücke <chord>`
    let chord_text = phrase
        .strip_prefix("press ")
        .or_else(|| phrase.strip_prefix("drücke "))
        .or_else(|| phrase.strip_prefix("druecke "))
        .or_else(|| phrase.strip_prefix("drück "))
        .or_else(|| phrase.strip_prefix("drueck "))?;
    parse_key_chord(chord_text)
}

fn parse_key_chord(raw: &str) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(' ') && !trimmed.contains('+') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut chord = Vec::with_capacity(parts.len());
    for part in parts {
        let key = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl",
            "alt" | "option" => "Alt",
            "shift" => "Shift",
            "win" | "super" | "meta" | "cmd" | "command" => {
                if cfg!(target_os = "macos") {
                    "Cmd"
                } else {
                    "Win"
                }
            }
            "enter" | "return" => "Enter",
            "esc" | "escape" => "Escape",
            "tab" => "Tab",
            "space" => "Space",
            "backspace" => "Backspace",
            "delete" | "del" => "Delete",
            "home" => "Home",
            "end" => "End",
            "pageup" | "page_up" => "PageUp",
            "pagedown" | "page_down" => "PageDown",
            "up" | "arrowup" => "Up",
            "down" | "arrowdown" => "Down",
            "left" | "arrowleft" => "Left",
            "right" | "arrowright" => "Right",
            other if other.len() == 1 && other.as_bytes()[0].is_ascii_alphanumeric() => {
                chord.push(other.to_owned());
                continue;
            }
            other if other.starts_with('f') && other[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => {
                chord.push(other.to_ascii_uppercase());
                continue;
            }
            _ => return None,
        };
        chord.push(key.to_owned());
    }
    Some(chord)
}

fn parse_browser_shortcut(phrase: &str) -> Option<Vec<String>> {
    let mac = cfg!(target_os = "macos");
    let modifier = if mac { "Cmd" } else { "Ctrl" };
    let keys: &[&str] = match phrase {
        "select all" | "alles markieren" | "alles auswählen" | "alles auswaehlen" | "全选" => {
            &[modifier, "a"]
        }
        "next tab" | "nächster tab" | "naechster tab" | "tab weiter" | "下一个标签页" => {
            &["Ctrl", "Tab"]
        }
        "previous tab" | "prev tab" | "vorheriger tab" | "tab zurück" | "tab zurueck"
        | "上一个标签页" => &["Ctrl", "Shift", "Tab"],
        "new tab" | "neuer tab" | "tab öffnen" | "tab oeffnen" => &[modifier, "t"],
        "close tab" | "tab schließen" | "tab schliessen" => &[modifier, "w"],
        "reload" | "refresh" | "neu laden" | "seite neu laden" | "aktualisieren" | "刷新"
        | "刷新页面" | "重新加载" => &[modifier, "r"],
        "back" | "go back" | "zurück" | "zurueck" | "eine seite zurück" | "后退" | "返回上一页" => {
            if mac {
                &["Cmd", "["]
            } else {
                &["Alt", "Left"]
            }
        }
        "forward" | "go forward" | "vorwärts" | "vorwaerts" | "eine seite vor" | "前进" => {
            if mac {
                &["Cmd", "]"]
            } else {
                &["Alt", "Right"]
            }
        }
        "find" | "suchleiste" | "in seite suchen" | "查找" | "页内查找" => &[modifier, "f"],
        _ => return None,
    };
    Some(keys.iter().map(|key| (*key).to_owned()).collect())
}

fn match_named_uia_button(trimmed: &str, nodes: &[SemanticNode]) -> Option<u64> {
    let lower = trimmed.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let name = lower
        .strip_prefix("press ")
        .or_else(|| lower.strip_prefix("click "))
        .or_else(|| lower.strip_prefix("klicke "))
        .or_else(|| lower.strip_prefix("klick "))
        .or_else(|| lower.strip_prefix("drücke "))
        .or_else(|| lower.strip_prefix("druecke "))
        .or_else(|| lower.strip_prefix("drück "))
        .or_else(|| lower.strip_prefix("drueck "))?
        .trim();
    if name.is_empty()
        || name.len() > 64
        || gate::destructive(name)
        || gate::high_risk_headless(name)
    {
        return None;
    }
    let mut matches = nodes.iter().filter(|node| {
        if !node.enabled || node.secure || node.role == "password" {
            return false;
        }
        let title_hit = node
            .title
            .as_deref()
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(name));
        let label_hit = node
            .label
            .as_deref()
            .is_some_and(|l| l.trim().eq_ignore_ascii_case(name));
        title_hit || label_hit
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first.node_id)
}

fn is_browser(window: Option<&WindowInfo>) -> bool {
    const NAMES: &[&str] = &[
        "firefox",
        "chrome",
        "chromium",
        "brave",
        "safari",
        "vivaldi",
        "opera",
        "msedge",
        "edge",
        "arc",
        "orion",
        "zen",
        "librewolf",
        "waterfox",
        "floorp",
        "duckduckgo",
        "thorium",
        "comet",
        "dia",
        "sigmaos",
        "epiphany",
        "konqueror",
        "whale",
    ];
    const CHANNELS: &[&str] = &["beta", "canary", "dev", "nightly", "esr"];
    const TITLE_EXACT: &[&str] = &[
        "firefox",
        "mozilla firefox",
        "google chrome",
        "chromium",
        "brave",
        "safari",
        "vivaldi",
        "opera",
        "microsoft edge",
        "orion",
        "zen",
        "zen browser",
        "librewolf",
        "tor browser",
        "waterfox",
        "floorp",
        "duckduckgo",
        "thorium",
        "comet",
        "dia",
        "sigmaos",
        "epiphany",
        "konqueror",
        "whale",
    ];
    const TITLE_BROWSERS: &[&str] = &[
        "google chrome",
        "chrome",
        "chromium",
        "mozilla firefox",
        "firefox",
        "brave",
        "microsoft edge",
        "edge",
        "vivaldi",
        "opera",
        "safari",
        "orion",
        "zen browser",
        "zen",
        "librewolf",
        "tor browser",
        "waterfox",
        "floorp",
        "duckduckgo",
        "thorium",
        "comet",
        "dia",
        "sigmaos",
        "epiphany",
        "konqueror",
        "whale",
    ];
    let Some(window) = window else { return false };
    let boundary = |c: char| !c.is_alphanumeric();
    let app = window
        .app
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    // Windows reports window classes here. Electron shares Chromium's classes.
    let generic = app.starts_with("chrome_widgetwin_")
        || matches!(
            app.as_str(),
            "chrome_renderwidgethosthwnd" | "mozillawindowclass"
        );
    if !app.is_empty() && !generic {
        if app.contains("tor browser") || app.contains("tor-browser") {
            return true;
        }
        return app
            .split(boundary)
            .any(|token| NAMES.contains(&token));
    }
    let title = window.title.trim().to_ascii_lowercase();
    if TITLE_EXACT.contains(&title.as_str()) {
        return true;
    }
    TITLE_BROWSERS.iter().any(|browser| {
        let match_suffix = |name: &str| {
            title.ends_with(&format!(" - {name}"))
                || title.ends_with(&format!(" — {name}"))
                || title.ends_with(&format!(" | {name}"))
                || title.ends_with(&format!(" ({name})"))
        };
        if match_suffix(browser) {
            return true;
        }
        CHANNELS
            .iter()
            .any(|ch| match_suffix(&format!("{browser} {ch}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser_win(app: &str, title: &str) -> WindowInfo {
        WindowInfo {
            id: String::new(),
            title: title.into(),
            app: Some(app.into()),
            bounds: None,
            ..Default::default()
        }
    }

    #[test]
    fn exact_clear_and_scroll_phrases_follow_the_desktop_scroll_sign() {
        for text in [
            "clear",
            "  CLEAR\t SCREEN!  ",
            "clear annotations.",
            "clear overlay",
            "清除标注。",
            "清空标注！",
            "hey opal, clear screen please",
        ] {
            assert_eq!(parse(text), Some(Update::Ready(Action::Clear)), "{text}");
        }
        for (text, delta) in [
            ("scroll up", 3),
            ("向上滚", 3),
            ("scroll up 5", 5),
            ("scroll up 100000000000000000000", 20),
            ("page up", 8),
            ("half a page up", 4),
            ("halbe seite hoch", 4),
            ("scroll up 2 pages", 16),
            ("scroll down", -3),
            ("向下滚", -3),
            ("scroll down 25", -20),
            ("page down", -8),
            ("half page down", -4),
            ("halbe seite runter", -4),
            ("scroll down 3 pages", -20),
            ("2 seiten runter", -16),
        ] {
            assert_eq!(
                parse(text),
                Some(Update::Ready(Action::Scroll {
                    target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                    delta,
                })),
                "{text}"
            );
        }
    }

    #[test]
    fn repeat_scroll_memory_respects_ttl_and_half_step() {
        let recent = InstantContext {
            last_scroll: Some((Instant::now(), -8)),
            ..InstantContext::default()
        };
        assert_eq!(
            parse_with_context("again", recent).map(|a| a.update),
            Some(Update::Ready(Action::Scroll {
                target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                delta: -8,
            }))
        );
        assert_eq!(
            parse_with_context("ein bisschen mehr", recent).map(|a| a.update),
            Some(Update::Ready(Action::Scroll {
                target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                delta: -4,
            }))
        );
        assert_eq!(
            parse_with_context(
                "a little more",
                InstantContext {
                    last_scroll: Some((Instant::now(), 1)),
                    ..InstantContext::default()
                },
            )
            .map(|a| a.update),
            Some(Update::Ready(Action::Scroll {
                target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                delta: 1,
            }))
        );
        assert_eq!(
            parse_with_context(
                "nochmal",
                InstantContext {
                    last_scroll: Some((Instant::now() - Duration::from_secs(16), -8)),
                    ..InstantContext::default()
                },
            ),
            None
        );
    }

    #[test]
    fn rejects_composite_and_unrecognized_commands() {
        for text in [
            "",
            "   ",
            "clear screen AND scroll up",
            "clear THEN next tab",
            "hoch scrollen und runter scrollen",
            "scroll down dann zurück",
            "scroll down danach neu laden",
            "zuerst scroll up",
            "清除标注然后向上滚",
            "清除标注接着向上滚",
            "清除标注并且向上滚",
            "clear;scroll down",
            "clear,scroll down",
            "清除标注，向上滚",
            "scroll down 0",
            "scroll up -5",
            "type hello",
            "again",
            "open terminal",
            "open powershell",
            "forward",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        let long = format!("open https://example.com/{}", "界".repeat(160));
        assert_eq!(parse(&long), None);
    }

    #[test]
    fn tab_switching_and_extended_browser_families_guard_electron() {
        let firefox = browser_win("FireFox", "Inbox");
        let chrome = browser_win("org.chromium.Chromium", "Draft");
        let safari = browser_win("", "Inbox (Safari)");
        let editor = browser_win("Editor", "Knowledge");
        let next = Some(Update::Ready(Action::Key {
            chord: vec!["Ctrl".into(), "Tab".into()],
        }));
        let previous = Some(Update::Ready(Action::Key {
            chord: vec!["Ctrl".into(), "Shift".into(), "Tab".into()],
        }));
        for app in [
            "Chrome_WidgetWin_1",
            "chrome_widgetwin_0",
            "Chrome_WidgetWin_2",
            "Chrome_RenderWidgetHostHWND",
        ] {
            assert_eq!(
                parse_browser("next tab", Some(&browser_win(app, "main.rs — Visual Studio Code"))),
                None
            );
            for title in [
                "Inbox — Google Chrome",
                "Inbox — Microsoft Edge",
                "Docs — Zen Browser",
                "Docs — LibreWolf Nightly",
            ] {
                assert_eq!(parse_browser("next tab", Some(&browser_win(app, title))), next);
            }
        }
        for app in ["Orion", "Zen", "LibreWolf", "Waterfox", "Floorp", "DuckDuckGo", "Thorium", "Comet", "Dia", "SigmaOS", "Epiphany", "Konqueror", "Whale", "Tor Browser"] {
            assert!(is_browser(Some(&browser_win(app, "Page"))), "expected browser: {app}");
        }
        assert_eq!(parse_browser("next tab", Some(&firefox)), next);
        assert_eq!(parse_browser("nächster tab", Some(&firefox)), next);
        assert_eq!(parse_browser("下一个标签页", Some(&chrome)), next);
        for text in ["previous tab", "prev tab", "vorheriger tab", "上一个标签页"] {
            assert_eq!(parse_browser(text, Some(&safari)), previous);
        }
        assert_eq!(parse_browser("next tab", Some(&editor)), None);
        assert_eq!(parse_browser("next tab", None), None);
        assert_eq!(parse("next tab"), None);
        // Browser navigation shortcuts require an active browser window (rejected in editors / non-browsers).
        assert_eq!(parse_browser("forward", Some(&editor)), None);
        assert!(parse_browser("forward", Some(&firefox)).is_some());
        assert!(parse_browser("go forward", Some(&firefox)).is_some());
        assert!(parse_browser("vorwärts", Some(&firefox)).is_some());
        assert!(parse_browser("select all", Some(&firefox)).is_some());
        assert_eq!(parse_browser("select all", Some(&editor)), None);
        assert!(parse_browser("neuer tab", Some(&firefox)).is_some());
        assert!(parse_browser("suchleiste", Some(&firefox)).is_some());
    }

    #[test]
    fn global_shortcuts_reject_quotes_and_do_not_require_browser() {
        assert_eq!(
            parse_with_context("undo", InstantContext::default()).map(|a| (a.update, a.browser_only)),
            Some((
                Update::Ready(Action::Key {
                    chord: vec![if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }.into(), "z".into()],
                }),
                false
            ))
        );
        assert!(parse("rückgängig").is_some());
        assert!(parse("reinzoomen").is_some());
        assert!(parse("rauszoomen").is_some());
        assert!(parse("press ctrl+c").is_some());
        assert_eq!(parse("press \"ctrl+c\""), None);
        assert_eq!(parse("«undo»"), None);
    }

    #[test]
    fn opens_urls_bare_hostnames_search_urls_docs_new_and_rejects_bad_schemes() {
        for target in ["https://example.com/Mixed?q=2", "http://localhost:8080"] {
            assert_eq!(
                parse(&format!("  OpEn  {target}  ")),
                Some(Update::SemanticAction {
                    intent: "open_url".into(),
                    target: target.into(),
                    expected_effect: "Open URL".into(),
                })
            );
        }
        assert_eq!(
            parse("open amazon.com."),
            Some(Update::SemanticAction {
                intent: "open_url".into(),
                target: "https://amazon.com".into(),
                expected_effect: "Open URL".into(),
            })
        );
        assert_eq!(
            parse("neues google doc"),
            Some(Update::SemanticAction {
                intent: "open_url".into(),
                target: "https://docs.new".into(),
                expected_effect: "Open Google Doc".into(),
            })
        );
        assert_eq!(
            parse("search youtube for lo-fi beats"),
            Some(Update::SemanticAction {
                intent: "search_url".into(),
                target: "youtube:lo-fi beats".into(),
                expected_effect: "Search youtube".into(),
            })
        );
        assert_eq!(
            parse("bitte suche auf galaxus nach tastatur"),
            Some(Update::SemanticAction {
                intent: "search_url".into(),
                target: "galaxus:tastatur".into(),
                expected_effect: "Search galaxus".into(),
            })
        );
        assert_eq!(
            parse("such milch auf migros"),
            Some(Update::SemanticAction {
                intent: "search_url".into(),
                target: "migros:milch".into(),
                expected_effect: "Search migros".into(),
            })
        );
        for text in [
            "open ",
            "open https://",
            "open -https://example.com",
            "open ftp://example.com/",
            "open file:///tmp/example",
            "open https://user:pass@evil.test/",
            "open javascript:alert(1)",
            "open ms-msdt:/id",
            "open data:text/html,x",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn cursor_clicks_and_unique_uia_button_resolution() {
        let double = parse_with_context("doppelklick", InstantContext::default()).unwrap();
        assert!(double.at_cursor);
        assert!(matches!(
            double.update,
            Update::Ready(Action::Click {
                button: MouseButton::Left,
                count: 2,
                ..
            })
        ));
        let nodes = vec![
            SemanticNode {
                node_id: 42,
                role: "button".into(),
                title: Some("Save".into()),
                label: None,
                id: None,
                bounds: None,
                enabled: true,
                secure: false,
                focused: false,
                value: None,
                toggle_state: None,
                patterns: 1,
            },
            SemanticNode {
                node_id: 43,
                role: "button".into(),
                title: Some("Cancel".into()),
                label: None,
                id: None,
                bounds: None,
                enabled: true,
                secure: false,
                focused: false,
                value: None,
                toggle_state: None,
                patterns: 1,
            },
            SemanticNode {
                node_id: 44,
                role: "button".into(),
                title: Some("Cancel".into()),
                label: None,
                id: None,
                bounds: None,
                enabled: true,
                secure: false,
                focused: false,
                value: None,
                toggle_state: None,
                patterns: 1,
            },
            SemanticNode {
                node_id: 45,
                role: "button".into(),
                title: Some("Delete".into()),
                label: None,
                id: None,
                bounds: None,
                enabled: true,
                secure: false,
                focused: false,
                value: None,
                toggle_state: None,
                patterns: 1,
            },
        ];
        let ctx = InstantContext {
            semantic_nodes: Some(&nodes),
            ..InstantContext::default()
        };
        assert_eq!(
            parse_with_context("click Save", ctx).map(|a| a.update),
            Some(Update::Ready(Action::Click {
                target: Target::Node(42),
                button: MouseButton::Left,
                count: 1,
            }))
        );
        // Ambiguous button name must NOT match.
        assert_eq!(parse_with_context("click Cancel", ctx), None);
        // Destructive button name must NOT bypass gate via instant path.
        assert_eq!(parse_with_context("click Delete", ctx), None);
    }
}
