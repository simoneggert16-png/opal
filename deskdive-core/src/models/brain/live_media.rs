//! Shared runtime state for Opal's Gemini-App-style Live Screen (1 FPS) and
//! Live Camera (Webcam 1 FPS) streaming toggles over Gemini Live `realtimeInput.video`.
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use serde_json::json;

const MAX_CAMERA_B64_BYTES: usize = 512 * 1024;
const LIVE_SCREEN_IDLE_STANDBY: Duration = Duration::from_secs(120);

static LIVE_SCREEN: AtomicBool = AtomicBool::new(false);
static LIVE_CAMERA: AtomicBool = AtomicBool::new(false);
static DESKTOP_TASK_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static KEEP_MOUSE_FREE: AtomicBool = AtomicBool::new(false);
static SILENT_REPLIES: AtomicBool = AtomicBool::new(false);
static AUTO_ESCALATE: AtomicBool = AtomicBool::new(true);

pub fn set_keep_mouse_free(enabled: bool) {
    let prev = KEEP_MOUSE_FREE.swap(enabled, Ordering::AcqRel);
    if prev != enabled {
        crate::session_log::record("behavior_mode", json!({ "keep_mouse_free": enabled }));
    }
}

pub fn is_keep_mouse_free() -> bool {
    KEEP_MOUSE_FREE.load(Ordering::Acquire)
}

pub fn set_silent_replies(enabled: bool) {
    let prev = SILENT_REPLIES.swap(enabled, Ordering::AcqRel);
    if prev != enabled {
        crate::session_log::record("behavior_mode", json!({ "silent_replies": enabled }));
    }
}

pub fn is_silent_replies() -> bool {
    SILENT_REPLIES.load(Ordering::Acquire)
}

pub fn set_auto_escalate(enabled: bool) {
    let prev = AUTO_ESCALATE.swap(enabled, Ordering::AcqRel);
    if prev != enabled {
        crate::session_log::record("behavior_mode", json!({ "auto_escalate": enabled }));
    }
}

pub fn is_auto_escalate() -> bool {
    AUTO_ESCALATE.load(Ordering::Acquire)
}

pub(crate) fn is_desktop_task_active() -> bool {
    DESKTOP_TASK_ACTIVE.load(Ordering::Acquire) > 0
}

/// Re-entrant RAII guard that pauses Owner's idle background vision refreshes while
/// Skydive is actively executing a `desktop_task` so passive frames never bump
/// `status.observation_id` and cause `Stale observation` NACK loops.
pub(crate) struct DesktopTaskGuard;

impl DesktopTaskGuard {
    pub(crate) fn enter() -> Self {
        DESKTOP_TASK_ACTIVE.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for DesktopTaskGuard {
    fn drop(&mut self) {
        let _ = DESKTOP_TASK_ACTIVE.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            Some(n.saturating_sub(1))
        });
    }
}

struct MediaState {
    camera_seq: u64,
    camera_frame: Option<(u64, Arc<str>, Instant)>,
    last_activity: Instant,
}

fn state() -> &'static Mutex<MediaState> {
    static STATE: OnceLock<Mutex<MediaState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(MediaState {
            camera_seq: 0,
            camera_frame: None,
            last_activity: Instant::now(),
        })
    })
}

fn is_valid_jpeg_base64(s: &str) -> bool {
    s.len() >= 4
        && s.len() <= MAX_CAMERA_B64_BYTES
        && s.starts_with("/9j/")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

pub fn set_live_screen(enabled: bool) {
    let (prev, live_camera) = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if enabled {
            guard.last_activity = Instant::now();
        }
        let prev = LIVE_SCREEN.swap(enabled, Ordering::AcqRel);
        (prev, LIVE_CAMERA.load(Ordering::Acquire))
    };
    if prev != enabled {
        crate::session_log::record(
            "live_media_mode",
            json!({
                "live_screen": enabled,
                "live_camera": live_camera,
            }),
        );
    }
}

pub fn is_live_screen() -> bool {
    LIVE_SCREEN.load(Ordering::Acquire)
}

pub fn set_live_camera(enabled: bool) {
    let (prev, live_screen) = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.camera_frame = None;
        if enabled {
            guard.last_activity = Instant::now();
        }
        let prev = LIVE_CAMERA.swap(enabled, Ordering::AcqRel);
        (prev, LIVE_SCREEN.load(Ordering::Acquire))
    };
    if prev != enabled {
        crate::session_log::record(
            "live_media_mode",
            json!({
                "live_screen": live_screen,
                "live_camera": enabled,
            }),
        );
    }
}

pub fn is_live_camera() -> bool {
    LIVE_CAMERA.load(Ordering::Acquire)
}

pub(crate) fn touch_activity() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.last_activity = Instant::now();
}

/// Auto-pause 1-FPS Live Screen and Live Camera after 120 seconds of complete user silence
/// so API credits never burn accidentally when the user walks away from the PC.
pub(crate) fn check_idle_standby() -> bool {
    if !is_live_screen() && !is_live_camera() {
        return false;
    }
    let (disabled_screen, disabled_camera) = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.last_activity.elapsed() < LIVE_SCREEN_IDLE_STANDBY {
            return false;
        }
        let ds = LIVE_SCREEN.swap(false, Ordering::AcqRel);
        let dc = LIVE_CAMERA.swap(false, Ordering::AcqRel);
        if dc {
            guard.camera_frame = None;
        }
        (ds, dc)
    };
    if disabled_screen || disabled_camera {
        crate::session_log::record(
            "live_media_standby",
            json!({
                "reason": "idle_120s",
                "live_screen": false,
                "live_camera": false,
            }),
        );
        return true;
    }
    false
}

pub fn push_camera_frame(b64: String) {
    if !is_live_camera() || !is_valid_jpeg_base64(&b64) {
        return;
    }
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if !is_live_camera() {
        return;
    }
    guard.camera_seq = guard.camera_seq.saturating_add(1);
    let seq = guard.camera_seq;
    guard.camera_frame = Some((seq, Arc::<str>::from(b64), Instant::now()));
}

pub(crate) fn take_camera_frame_if_newer(last_seq: u64) -> Option<(u64, Arc<str>)> {
    if !is_live_camera() {
        return None;
    }
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((seq, _, at)) = guard.camera_frame.as_ref() {
        if at.elapsed() > Duration::from_secs(4) {
            guard.camera_frame = None;
            return None;
        }
        if *seq <= last_seq {
            return None;
        }
    }
    guard
        .camera_frame
        .as_ref()
        .map(|(seq, b64, _)| (*seq, Arc::clone(b64)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_frame_push_and_toggle_lifecycle() {
        set_live_camera(false);
        push_camera_frame("/9j/4AAQ".into());
        assert!(take_camera_frame_if_newer(0).is_none());

        set_live_camera(true);
        // Non-JPEG or malformed base64 must be rejected
        push_camera_frame("BBBB".into());
        push_camera_frame("/9j/bad!chars".into());
        assert!(take_camera_frame_if_newer(0).is_none());

        push_camera_frame("/9j/4AAQSkZJRg==".into());
        let (seq, data) = take_camera_frame_if_newer(0).expect("camera frame");
        assert_eq!(&*data, "/9j/4AAQSkZJRg==");
        assert!(take_camera_frame_if_newer(seq).is_none());

        // Re-enabling clears any previous frame
        set_live_camera(true);
        assert!(take_camera_frame_if_newer(0).is_none());

        set_live_camera(false);
        assert!(take_camera_frame_if_newer(0).is_none());
    }

    #[test]
    fn desktop_task_guard_is_reentrant_and_clears_on_last_drop() {
        assert!(!is_desktop_task_active());
        {
            let _outer = DesktopTaskGuard::enter();
            assert!(is_desktop_task_active());
            {
                let _inner = DesktopTaskGuard::enter();
                assert!(is_desktop_task_active());
            }
            assert!(is_desktop_task_active());
        }
        assert!(!is_desktop_task_active());
    }
}
