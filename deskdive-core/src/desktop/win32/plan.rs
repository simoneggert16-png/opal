//! Pure Win32 policy decisions for coverage checks, taskbar occlusion, and focus guards.
//! Kept free of Win32 FFI so every branch is unit-testable on any host.

use crate::desktop::{FocusIdentity, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoverageBlock {
    ProtectedFocus,
    UnverifiedHud,
    ProtectedWindowOverlap,
    EnumerationFailed,
}

impl CoverageBlock {
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::ProtectedFocus => "Protected input field is focused",
            Self::UnverifiedHud => "Unverified DeskDive HUD capture exclusion",
            Self::ProtectedWindowOverlap => {
                "Protected content window overlaps the selected display"
            }
            Self::EnumerationFailed => "Desktop window enumeration failed",
        }
    }

    pub(crate) const fn is_always_fatal(self) -> bool {
        matches!(self, Self::ProtectedFocus | Self::UnverifiedHud)
    }
}

/// Classifies a visible, non-minimized top-level window for coverage safety.
/// Check `is_hud_layer` before `cloaked` so an unverified DeskDive HUD fails
/// closed even while cloaked. A cloaked non-HUD protected window renders no
/// pixels on screen. Missing bounds (`None`) fail closed.
pub(crate) fn classify_coverage_window(
    is_hud_layer: bool,
    hud_proven: bool,
    has_protected_affinity: bool,
    cloaked: bool,
    overlaps_source: Option<bool>,
) -> Option<CoverageBlock> {
    if is_hud_layer {
        return (!hud_proven).then_some(CoverageBlock::UnverifiedHud);
    }
    if has_protected_affinity {
        if cloaked {
            return None;
        }
        if overlaps_source != Some(false) {
            return Some(CoverageBlock::ProtectedWindowOverlap);
        }
    }
    None
}

/// Returns `true` when `block` should abort `observe()`.
/// `ProtectedFocus` and `UnverifiedHud` always fail closed; external DRM
/// window overlaps or enumeration failures only fail closed when
/// `DESKDIVE_STRICT_COVERAGE=1` is set so everyday apps (Spotify, Netflix,
/// Discord) do not break desktop observation.
#[allow(dead_code)]
pub(crate) fn should_fail_closed_coverage(block: CoverageBlock, strict_env: bool) -> bool {
    block.is_always_fatal() || strict_env
}

/// Returns the blocking taskbar rectangle when `(target.0, target.1)` hits a
/// visible, non-auto-hidden taskbar and the caller did not explicitly target
/// the taskbar itself.
pub(crate) fn shell_covering_decision(
    target: (i32, i32),
    taskbar_rects: &[(Rect, bool)],
    target_is_taskbar: bool,
) -> Option<Rect> {
    if target_is_taskbar {
        return None;
    }
    taskbar_rects
        .iter()
        .find(|(rect, auto_hide)| !*auto_hide && !rect.is_empty() && rect.contains(target.0, target.1))
        .map(|(rect, _)| *rect)
}

/// Verifies that `current` still belongs to the exact same window, process,
/// and process start time as `expected`, and is not inside a password field.
pub(crate) fn focus_matches(
    expected: &FocusIdentity,
    current: Option<&FocusIdentity>,
) -> Result<(), &'static str> {
    let Some(cur) = current else {
        return Err("foreground window lost");
    };
    if cur.is_password {
        return Err("focus entered a password or protected field");
    }
    if cur.hwnd != expected.hwnd {
        return Err("foreground window changed");
    }
    if cur.pid != expected.pid {
        return Err("foreground process ID changed");
    }
    if cur.start_time != expected.start_time {
        return Err("foreground process start time changed (PID reused)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_classification_skips_cloaked_non_hud_and_keeps_hud_fail_closed() {
        use CoverageBlock::*;
        // Unverified DeskDive HUD fails closed even if DWM-cloaked.
        assert_eq!(
            classify_coverage_window(true, false, true, true, Some(false)),
            Some(UnverifiedHud)
        );
        assert_eq!(
            classify_coverage_window(true, false, false, false, None),
            Some(UnverifiedHud)
        );
        assert_eq!(
            classify_coverage_window(true, true, true, false, Some(true)),
            None
        );
        // Cloaked non-HUD protected windows render no pixels on screen.
        assert_eq!(
            classify_coverage_window(false, false, true, true, Some(true)),
            None
        );
        assert_eq!(
            classify_coverage_window(false, false, true, true, None),
            None
        );
        // Non-cloaked protected windows fail closed on overlap or missing bounds.
        assert_eq!(
            classify_coverage_window(false, false, true, false, Some(true)),
            Some(ProtectedWindowOverlap)
        );
        assert_eq!(
            classify_coverage_window(false, false, true, false, None),
            Some(ProtectedWindowOverlap)
        );
        assert_eq!(
            classify_coverage_window(false, false, true, false, Some(false)),
            None
        );
        // Unprotected normal windows pass.
        assert_eq!(
            classify_coverage_window(false, false, false, false, Some(true)),
            None
        );
        // Privacy-safe messages stay distinct and non-empty.
        assert!(ProtectedFocus.message().contains("Protected input field"));
        assert!(UnverifiedHud.message().contains("Unverified DeskDive HUD"));
        assert!(
            ProtectedWindowOverlap
                .message()
                .contains("Protected content window")
        );
        assert!(
            EnumerationFailed
                .message()
                .contains("Desktop window enumeration failed")
        );
        // Strict vs default observe fail-closed policy.
        assert!(should_fail_closed_coverage(ProtectedFocus, false));
        assert!(should_fail_closed_coverage(UnverifiedHud, false));
        assert!(!should_fail_closed_coverage(ProtectedWindowOverlap, false));
        assert!(!should_fail_closed_coverage(EnumerationFailed, false));
        assert!(should_fail_closed_coverage(ProtectedWindowOverlap, true));
        assert!(should_fail_closed_coverage(EnumerationFailed, true));
    }

    #[test]
    fn shell_covering_blocks_non_auto_hide_taskbar_unless_explicitly_targeted() {
        let primary_bar = Rect {
            x: 0,
            y: 1032,
            width: 1920,
            height: 48,
        };
        let auto_hide_bar = Rect {
            x: -1920,
            y: 1032,
            width: 1920,
            height: 48,
        };
        let empty_bar = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 48,
        };
        let bars = [(primary_bar, false), (auto_hide_bar, true), (empty_bar, false)];

        assert_eq!(
            shell_covering_decision((500, 1050), &bars, false),
            Some(primary_bar)
        );
        assert_eq!(shell_covering_decision((500, 1050), &bars, true), None);
        assert_eq!(shell_covering_decision((500, 500), &bars, false), None);
        assert_eq!(shell_covering_decision((-500, 1050), &bars, false), None);
    }

    #[test]
    fn focus_guard_detects_hwnd_pid_reuse_loss_and_password_entry() {
        let expected = FocusIdentity {
            hwnd: 0x1001,
            pid: 4200,
            start_time: 133_500_000_000,
            is_password: false,
        };
        assert_eq!(focus_matches(&expected, Some(&expected)), Ok(()));
        assert!(focus_matches(&expected, None).is_err());
        assert!(
            focus_matches(
                &expected,
                Some(&FocusIdentity {
                    hwnd: 0x1002,
                    ..expected
                })
            )
            .is_err()
        );
        assert!(
            focus_matches(
                &expected,
                Some(&FocusIdentity {
                    pid: 4201,
                    ..expected
                })
            )
            .is_err()
        );
        assert!(
            focus_matches(
                &expected,
                Some(&FocusIdentity {
                    start_time: expected.start_time + 1,
                    ..expected
                })
            )
            .is_err()
        );
        assert!(
            focus_matches(
                &expected,
                Some(&FocusIdentity {
                    is_password: true,
                    ..expected
                })
            )
            .is_err()
        );
    }
}
