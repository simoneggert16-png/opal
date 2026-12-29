//! Destructive proposals are held before any motor or native action runs.
use std::collections::VecDeque;

use crate::desktop::WindowInfo;

use super::*;

const REPEAT_ACTION_LIMIT: usize = 4;
const REPEAT_HISTORY_LIMIT: usize = 8;
const REPEAT_CLICK_TOLERANCE: f64 = 0.008 + 1e-9;

#[derive(Default)]
pub(super) struct RepeatGuard {
    history: VecDeque<Update>,
    streak: usize,
}

impl RepeatGuard {
    pub(super) fn blocks(&mut self, update: &Update) -> bool {
        if self
            .history
            .back()
            .is_some_and(|last| identical(last, update))
        {
            self.streak = self.streak.saturating_add(1);
        } else {
            self.streak = 1;
        }
        if self.history.len() == REPEAT_HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(update.clone());
        if self.streak >= REPEAT_ACTION_LIMIT {
            return true;
        }
        let len = self.history.len();
        if len >= 4 {
            let a0 = &self.history[len - 4];
            let b0 = &self.history[len - 3];
            let a1 = &self.history[len - 2];
            let b1 = &self.history[len - 1];
            if !identical(a0, b0) && identical(a0, a1) && identical(b0, b1) {
                return true;
            }
        }
        false
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

fn identical(a: &Update, b: &Update) -> bool {
    match (a, b) {
        (
            Update::Ready(Action::Click {
                target: Target::Point(a),
                button: a_button,
                count: a_count,
            }),
            Update::Ready(Action::Click {
                target: Target::Point(b),
                button: b_button,
                count: b_count,
            }),
        ) => {
            a_button == b_button
                && a_count == b_count
                && (a.x - b.x).abs() <= REPEAT_CLICK_TOLERANCE
                && (a.y - b.y).abs() <= REPEAT_CLICK_TOLERANCE
        }
        _ => a == b,
    }
}

pub(super) fn shell(text: &str) -> bool {
    let lower = text.to_lowercase();
    let collapsed = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    // Normalize whitespace around pipes so `foo|sh`, `foo |  bash`, etc. all normalize cleanly.
    let pipe_norm = collapsed
        .split('|')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" | ");
    let multi = [
        "| sh",
        "| bash",
        "| iex",
        "| powershell",
        "| pwsh",
        "| cmd",
        "cmd.exe",
        "git push --force",
        "git push -f",
        "git reset --hard",
        "reg delete",
        "vssadmin delete",
        "cipher /w",
        "> /dev/",
        "invoke-expression",
        "invoke-webrequest",
        "invoke-restmethod",
        "-encodedcommand",
        " -enc ",
    ];
    if multi
        .iter()
        .any(|m| lower.contains(m) || collapsed.contains(m) || pipe_norm.contains(m))
    {
        return true;
    }
    collapsed
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .any(|word| {
            matches!(
                word,
                "rm" | "rmdir"
                    | "del"
                    | "erase"
                    | "shred"
                    | "unlink"
                    | "mkfs"
                    | "dd"
                    | "wipefs"
                    | "truncate"
                    | "chmod"
                    | "chown"
                    | "chgrp"
                    | "setfacl"
                    | "remove-item"
                    | "diskpart"
                    | "icacls"
                    | "revoke"
                    | "grant"
                    | "powershell"
                    | "pwsh"
                    | "cmd"
                    | "bash"
                    | "sh"
                    | "wsl"
                    | "wscript"
                    | "cscript"
                    | "reg"
                    | "taskkill"
                    | "wmic"
                    | "net"
                    | "sc"
                    | "takeown"
                    | "iex"
                    | "iwr"
                    | "curl"
                    | "wget"
                    | "certutil"
                    | "bitsadmin"
                    | "mshta"
                    | "rundll32"
                    | "regsvr32"
                    | "shutdown"
                    | "format"
                    | "bcdedit"
                    | "schtasks"
                    | "netsh"
                    | "sudo"
                    | "pkexec"
                    | "printenv"
                    | "-enc"
                    | "-encodedcommand"
            )
        })
}

fn strip_trailing_extensions(name: &str) -> String {
    let mut current = name.trim().trim_matches('"').trim_matches('\'');
    if let Some(last) = current.rsplit(['/', '\\']).next()
        && !last.is_empty()
    {
        current = last;
    }
    let mut stem = current.to_ascii_lowercase();
    for _ in 0..3 {
        let Some((base, ext)) = stem.rsplit_once('.') else {
            break;
        };
        if !base.is_empty()
            && !ext.is_empty()
            && ext.len() <= 10
            && ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            stem = base.to_owned();
        } else {
            break;
        }
    }
    stem
}

fn is_blocked_interpreter_token(token: &str) -> bool {
    matches!(
        token,
        "powershell"
            | "pwsh"
            | "cmd"
            | "bash"
            | "sh"
            | "zsh"
            | "fish"
            | "wsl"
            | "wslg"
            | "terminal"
            | "windowsterminal"
            | "wt"
            | "conhost"
            | "python"
            | "python3"
            | "py"
            | "node"
            | "wscript"
            | "cscript"
            | "mshta"
            | "rundll32"
            | "regsvr32"
            | "certutil"
            | "bitsadmin"
            | "forfiles"
            | "pcalua"
            | "wmic"
            | "msiexec"
            | "mmc"
            | "hh"
            | "git-bash"
            | "mintty"
            | "ssh"
            | "explorer"
            | "regedit"
            | "diskpart"
            | "bcdedit"
            | "vssadmin"
            | "schtasks"
            | "eingabeaufforderung"
    )
}

pub(super) fn shell_interpreter_app(target: &str) -> bool {
    let trimmed = target.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let collapsed = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    if matches!(
        collapsed.as_str(),
        "windows powershell"
            | "windows terminal"
            | "command prompt"
            | "eingabeaufforderung"
            | "file explorer"
            | "datei-explorer"
            | "git bash"
    ) {
        return true;
    }
    let stem = strip_trailing_extensions(&lower);
    if is_blocked_interpreter_token(&stem) {
        return true;
    }
    if matches!(
        stem.as_str(),
        "windows powershell"
            | "windows terminal"
            | "command prompt"
            | "eingabeaufforderung"
            | "file explorer"
            | "datei-explorer"
            | "git bash"
    ) {
        return true;
    }
    // Check filename/label tokens (never arbitrary ancestor directory names on full paths)
    // preserving hyphens (e.g. `git-bash`, `powershell 7`) and splitting identifiers
    // (e.g. `Microsoft.WindowsTerminal_8wekyb3d8bbwe!App`, `Windows PowerShell (x86)`).
    let filename = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    if filename
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|t| !t.is_empty())
        .any(is_blocked_interpreter_token)
    {
        return true;
    }
    stem.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .any(is_blocked_interpreter_token)
}

pub(crate) fn is_shell_or_run_window(window: Option<&WindowInfo>) -> bool {
    let Some(window) = window else {
        return false;
    };
    let app = window
        .app
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let title = window.title.trim().to_ascii_lowercase();
    if app == "#32770" && matches!(title.as_str(), "run" | "ausführen" | "ausfuehren") {
        return true;
    }
    if matches!(
        app.as_str(),
        "consolewindowclass"
            | "cascadia_hosting_window_class"
            | "cmd"
            | "cmd.exe"
            | "powershell"
            | "powershell.exe"
            | "pwsh"
            | "pwsh.exe"
            | "wt"
            | "wt.exe"
            | "conhost"
            | "conhost.exe"
            | "mintty"
            | "mintty.exe"
            | "wsl"
            | "wsl.exe"
            | "bash"
            | "bash.exe"
    ) {
        return true;
    }
    const SHELL_NEEDLES: &[&str] = &[
        "cmd.exe",
        "powershell",
        "pwsh",
        "windows terminal",
        "command prompt",
        "eingabeaufforderung",
    ];
    SHELL_NEEDLES
        .iter()
        .any(|needle| app.contains(needle) || title.contains(needle))
}

pub(super) fn chord_tokens(chord: &[String]) -> Vec<String> {
    chord
        .iter()
        .flat_map(|k| k.split(['+', ' ']))
        .filter(|p| !p.is_empty())
        .map(|p| p.to_ascii_lowercase())
        .collect()
}

pub(super) fn is_dangerous_system_chord(tokens: &[String]) -> bool {
    let has = |names: &[&str]| tokens.iter().any(|k| names.contains(&k.as_str()));
    let has_alt = has(&["alt", "option"]);
    let has_ctrl = has(&["ctrl", "control"]);
    let has_shift = has(&["shift"]);
    let has_super = has(&["win", "super", "meta", "cmd", "command"]);
    let has_f4 = has(&["f4"]);
    let has_r = has(&["r"]);
    let has_x = has(&["x"]);
    let has_esc = has(&["esc", "escape"]);
    let has_del = has(&["del", "delete"]);

    (has_alt && has_f4)
        || (has_super && has_r)
        || (has_super && has_x)
        || (has_ctrl && has_shift && has_esc)
        || (has_ctrl && has_alt && has_del)
}

pub(super) fn destructive(label: &str) -> bool {
    label
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "delete"
                    | "remove"
                    | "trash"
                    | "erase"
                    | "send"
                    | "submit"
                    | "purchase"
                    | "buy"
                    | "pay"
                    | "checkout"
                    | "publish"
                    | "grant"
                    | "revoke"
                    | "permissions"
                    | "permission"
                    | "approve"
                    | "allow"
                    | "uninstall"
                    | "transfer"
                    | "löschen"
                    | "loeschen"
                    | "entfernen"
                    | "papierkorb"
                    | "kaufen"
                    | "bezahlen"
                    | "zahlen"
                    | "bestellen"
                    | "kostenpflichtig"
                    | "absenden"
                    | "senden"
                    | "veröffentlichen"
                    | "veroeffentlichen"
                    | "freigeben"
                    | "genehmigen"
                    | "erlauben"
                    | "kündigen"
                    | "kuendigen"
                    | "formatieren"
                    | "deinstallieren"
                    | "überweisen"
                    | "ueberweisen"
            )
        })
}

/// High-risk actions strictly blocked in unattended/headless voice mode (where no desktop
/// Confirm button exists). Covers English + German destructive, financial, permission,
/// account-cancellation, and shell-execution intents.
pub(super) fn high_risk_headless(label: &str) -> bool {
    if shell(label) {
        return true;
    }
    label
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "delete"
                    | "remove"
                    | "erase"
                    | "trash"
                    | "purchase"
                    | "buy"
                    | "pay"
                    | "checkout"
                    | "revoke"
                    | "grant"
                    | "permission"
                    | "permissions"
                    | "approve"
                    | "allow"
                    | "uninstall"
                    | "transfer"
                    | "löschen"
                    | "loeschen"
                    | "entfernen"
                    | "papierkorb"
                    | "kaufen"
                    | "bezahlen"
                    | "zahlen"
                    | "bestellen"
                    | "kostenpflichtig"
                    | "kündigen"
                    | "kuendigen"
                    | "formatieren"
                    | "deinstallieren"
                    | "überweisen"
                    | "ueberweisen"
                    | "freigeben"
                    | "genehmigen"
                    | "erlauben"
            )
        })
}

/// Whether an update acts on the desktop (moves or clicks the pointer, presses
/// keys, types, opens or focuses things) as opposed to looking at it, drawing on
/// the HUD or stopping. Matched exhaustively, so a new kind of update has to be
/// placed on one side or the other.
pub(super) fn acts_on_desktop(update: &Update) -> bool {
    match update {
        Update::SemanticAction { .. } => true,
        Update::Ready(action) => match action {
            Action::Move { .. }
            | Action::Click { .. }
            | Action::Drag { .. }
            | Action::Draw { .. }
            | Action::Scroll { .. }
            | Action::Key { .. }
            | Action::Text(_) => true,
            Action::Inspect { .. }
            | Action::Wait(_)
            | Action::Stop
            | Action::Circle { .. }
            | Action::Box { .. }
            | Action::Arrow { .. }
            | Action::Label { .. }
            | Action::Clear => false,
        },
        Update::Begin(_) | Update::Delta(_) | Update::Cancelled(_) | Update::SceneDelta { .. } => {
            false
        }
    }
}

pub(super) fn classify(update: &Update, review_id: u64, timeout: Duration) -> Gate {
    let review = match update {
        Update::Ready(Action::Key { chord }) => {
            if chord.is_empty() || chord.iter().any(|k| k.trim().is_empty()) {
                return Gate::Block("Empty key chord".into());
            }
            let tokens = chord_tokens(chord);
            let has_multi = tokens.len() > 1;
            is_dangerous_system_chord(&tokens)
                || tokens.iter().any(|key| {
                    matches!(key.as_str(), "delete" | "del" | "backspace")
                        || (matches!(key.as_str(), "enter" | "return") && has_multi)
                })
        }
        Update::Ready(Action::Text(text)) => shell(text),
        Update::Ready(Action::Click {
            target: Target::Query(label),
            ..
        }) => destructive(label),
        Update::Ready(Action::Drag { from, to }) => {
            matches!(from, Target::Query(label) if destructive(label))
                || matches!(to, Target::Query(label) if destructive(label))
        }
        Update::SemanticAction {
            intent,
            target,
            expected_effect,
        } => {
            destructive(intent)
                || shell(target)
                || destructive(target)
                || destructive(expected_effect)
                || (intent.eq_ignore_ascii_case("launch_app") && shell_interpreter_app(target))
        }
        _ => false,
    };
    if review {
        Gate::Review {
            review_id,
            deadline: Instant::now() + timeout,
        }
    } else {
        Gate::Allow
    }
}

pub(super) fn summary(update: &Update) -> String {
    let detail = match update {
        Update::Ready(Action::Key { chord }) => chord.join("+"),
        Update::Ready(Action::Text(text)) => format!("Type {text}"),
        Update::Ready(Action::Click {
            target: Target::Query(label),
            ..
        }) => format!("Click {label}"),
        Update::Ready(Action::Drag {
            from: Target::Query(label),
            ..
        }) if destructive(label) => format!("Drag {label}"),
        Update::Ready(Action::Drag {
            to: Target::Query(label),
            ..
        }) => format!("Drag to {label}"),
        Update::SemanticAction {
            expected_effect, ..
        } if destructive(expected_effect) => expected_effect.clone(),
        Update::SemanticAction { intent, target, .. } => format!("{intent} {target}"),
        _ => crate::ui_copy::STATUS_REVIEWING.to_owned(),
    };
    detail.split_whitespace().collect::<Vec<_>>().join(" ")
}

// The frozen observation has no element identity. Require the same focus,
// display layout and image, allowing only small per-channel capture noise
// and negligible localized caret/clock churn on real desktop captures.
// The human pointer can move independently of the target during confirmation.
pub(super) fn recheck(before: &Observation, after: &Observation) -> Gate {
    const MAX_CHANNEL_DRIFT: u8 = 8;
    if before.bounds != after.bounds
        || before.monitors != after.monitors
        || before.active_window != after.active_window
        || before.frame.dimensions() != after.frame.dimensions()
    {
        return Gate::Block(crate::ui_copy::ERR_DRIFT_CANCELLED.into());
    }
    let raw_a = before.frame.as_raw();
    let raw_b = after.frame.as_raw();
    let total_pixels = raw_a.len() / 4;
    let max_changed_pixels = if total_pixels >= 64_000 {
        total_pixels / 1000
    } else {
        0
    };
    let mut changed_pixels = 0usize;
    for (pa, pb) in raw_a.chunks_exact(4).zip(raw_b.chunks_exact(4)) {
        if pa == pb {
            continue;
        }
        if pa[0].abs_diff(pb[0]) > MAX_CHANNEL_DRIFT
            || pa[1].abs_diff(pb[1]) > MAX_CHANNEL_DRIFT
            || pa[2].abs_diff(pb[2]) > MAX_CHANNEL_DRIFT
            || pa[3].abs_diff(pb[3]) > MAX_CHANNEL_DRIFT
        {
            changed_pixels += 1;
            if changed_pixels > max_changed_pixels {
                return Gate::Block(crate::ui_copy::ERR_DRIFT_CANCELLED.into());
            }
        }
    }
    Gate::Allow
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(x: f64, y: f64, button: MouseButton, count: u8) -> Update {
        Update::Ready(Action::Click {
            target: Target::Point(NormPoint { x, y }),
            button,
            count,
        })
    }

    #[test]
    fn neighboring_point_clicks_keep_the_streak_even_after_a_block() {
        let mut guard = RepeatGuard::default();
        for step in 0..5 {
            let offset = f64::from(step) * 0.004;
            let update = click(0.25 + offset, 0.5 - offset, MouseButton::Left, 1);
            assert_eq!(guard.blocks(&update), step >= 3);
        }

        let mut boundary = RepeatGuard::default();
        for step in 0..4 {
            let x = if step < 3 { 0.25 } else { 0.258 };
            assert_eq!(
                boundary.blocks(&click(x, 0.5, MouseButton::Left, 1)),
                step == 3
            );
        }
    }

    #[test]
    fn either_axis_button_or_count_can_break_a_point_click_streak() {
        let original = click(0.25, 0.5, MouseButton::Left, 1);
        for different in [
            click(0.259, 0.5, MouseButton::Left, 1),
            click(0.25, 0.509, MouseButton::Left, 1),
            click(0.25, 0.5, MouseButton::Right, 1),
            click(0.25, 0.5, MouseButton::Left, 2),
        ] {
            let mut guard = RepeatGuard::default();
            for _ in 0..3 {
                assert!(!guard.blocks(&original));
            }
            assert!(!guard.blocks(&different));
            assert!(!guard.blocks(&original));
        }
    }

    #[test]
    fn repeat_guard_blocks_two_point_ping_pong_and_allows_escape() {
        let a = click(0.2, 0.3, MouseButton::Left, 1);
        let b = click(0.8, 0.7, MouseButton::Left, 1);
        let c = click(0.5, 0.5, MouseButton::Left, 1);
        let mut guard = RepeatGuard::default();
        assert!(!guard.blocks(&a));
        assert!(!guard.blocks(&b));
        assert!(!guard.blocks(&a));
        assert!(guard.blocks(&b));
        assert!(guard.blocks(&a));
        assert!(!guard.blocks(&c));
    }

    #[test]
    fn shell_interpreter_and_dangerous_chords_and_drag_from_are_gated() {
        for app in [
            "powershell",
            "pwsh.exe",
            "cmd.com",
            "bash.bat",
            "sh",
            "zsh",
            "fish",
            "wsl",
            "wslg",
            "terminal",
            "Windows Terminal",
            "wt.exe",
            "conhost",
            "python3.12.exe",
            "py",
            "node.js",
            "wscript.exe",
            "cscript",
            "mshta",
            "rundll32",
            "regsvr32",
            "certutil",
            "bitsadmin",
            "forfiles",
            "pcalua",
            "wmic",
            "msiexec",
            "mmc.exe",
            "hh.exe",
            "git-bash.exe",
            "mintty",
            "ssh",
            "explorer.exe",
            "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        ] {
            assert!(shell_interpreter_app(app), "should block {app}");
        }
        for safe in [
            "Google Chrome",
            "Photoshop",
            "Obsidian",
            "Notepad",
            "Calculator",
            "WhatsApp",
            "Visual Studio Code",
            "org.example.Editor",
        ] {
            assert!(!shell_interpreter_app(safe), "should allow {safe}");
        }

        for chord in [
            vec!["Alt", "F4"],
            vec!["Win", "R"],
            vec!["Super", "r"],
            vec!["Meta", "R"],
            vec!["Win", "X"],
            vec!["Ctrl", "Shift", "Esc"],
            vec!["Ctrl", "Alt", "Del"],
        ] {
            let update = Update::Ready(Action::Key {
                chord: chord.into_iter().map(String::from).collect(),
            });
            assert!(
                matches!(classify(&update, 1, Duration::from_secs(10)), Gate::Review { .. }),
                "expected review for {update:?}"
            );
        }

        let drag_from_delete = Update::Ready(Action::Drag {
            from: Target::Query("Delete account".into()),
            to: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
        });
        assert!(matches!(
            classify(&drag_from_delete, 1, Duration::from_secs(10)),
            Gate::Review { .. }
        ));

        for cmd_text in [
            "cmd /c whoami",
            "bash script.sh",
            "sh -c id",
            "wsl ls",
            "wscript a.vbs",
            "cscript b.js",
            "reg query HKLM",
            "taskkill /f /im foo.exe",
            "wmic process list",
            "net user",
            "sc stop foo",
            "takeown /f c:\\x",
            "echo hi|sh",
            "echo hi |   bash",
            "foo -enc AAAA",
        ] {
            assert!(shell(cmd_text), "shell() should flag {cmd_text}");
        }

        let win = |app: &str, title: &str| WindowInfo {
            id: "1".into(),
            title: title.into(),
            app: Some(app.into()),
            bounds: None,
        };
        assert!(is_shell_or_run_window(Some(&win("#32770", "Run"))));
        assert!(is_shell_or_run_window(Some(&win("#32770", "Ausführen"))));
        assert!(is_shell_or_run_window(Some(&win("ConsoleWindowClass", "Prompt"))));
        assert!(is_shell_or_run_window(Some(&win("Cascadia_Hosting_Window_Class", "Tab"))));
        assert!(is_shell_or_run_window(Some(&win("App", "Windows PowerShell"))));
        assert!(!is_shell_or_run_window(Some(&win("Editor", "Draft"))));
    }
}
