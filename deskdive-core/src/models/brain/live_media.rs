//! Shared runtime state for Opal's Gemini-App-style Live Screen (1 FPS) and
//! Live Camera (Webcam 1 FPS) streaming toggles over Gemini Live `realtimeInput.video`.
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use serde_json::json;

const MAX_CAMERA_B64_BYTES: usize = 512 * 1024;
const LIVE_SCREEN_IDLE_STANDBY: Duration = Duration::from_secs(120);

static LIVE_SCREEN: AtomicBool = AtomicBool::new(false);
static LIVE_CAMERA: AtomicBool = AtomicBool::new(false);
static DESKTOP_TASK_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_desktop_task_active() -> bool {
    DESKTOP_TASK_ACTIVE.load(Ordering::Acquire)
}

/// RAII guard that pauses Owner's idle background vision refreshes while Skydive
/// is actively executing a `desktop_task` so passive frames never bump
/// `status.observation_id` and cause `Stale observation` NACK loops.
pub(crate) struct DesktopTaskGuard;

impl DesktopTaskGuard {
    pub(crate) fn enter() -> Self {
        DESKTOP_TASK_ACTIVE.store(true, Ordering::Release);
        Self
    }
}

impl Drop for DesktopTaskGuard {
    fn drop(&mut self) {
        DESKTOP_TASK_ACTIVE.store(false, Ordering::Release);
    }
}

struct MediaState {
    camera_seq: u64,
    camera_frame: Option<(u64, String, Instant)>,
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

pub fn set_live_screen(enabled: bool) {
    let prev = LIVE_SCREEN.swap(enabled, Ordering::AcqRel);
    if enabled {
        touch_activity();
    }
    if prev != enabled {
        crate::session_log::record(
            "live_media_mode",
            json!({
                "live_screen": enabled,
                "live_camera": is_live_camera(),
            }),
        );
    }
}

pub fn is_live_screen() -> bool {
    LIVE_SCREEN.load(Ordering::Acquire)
}

pub fn set_live_camera(enabled: bool) {
    let prev = LIVE_CAMERA.swap(enabled, Ordering::AcqRel);
    if let Ok(mut guard) = state().lock() {
        if enabled {
            guard.last_activity = Instant::now();
        } else {
            guard.camera_frame = None;
        }
    }
    if prev != enabled {
        crate::session_log::record(
            "live_media_mode",
            json!({
                "live_screen": is_live_screen(),
                "live_camera": enabled,
            }),
        );
    }
}

pub fn is_live_camera() -> bool {
    LIVE_CAMERA.load(Ordering::Acquire)
}

pub(crate) fn touch_activity() {
    if let Ok(mut guard) = state().lock() {
        guard.last_activity = Instant::now();
    }
}

/// Auto-pause 1-FPS Live Screen after 120 seconds of complete user silence so API credits
/// never burn accidentally when the user walks away from the PC.
pub(crate) fn check_idle_standby() -> bool {
    if !is_live_screen() {
        return false;
    }
    let expired = state()
        .lock()
        .is_ok_and(|g| g.last_activity.elapsed() >= LIVE_SCREEN_IDLE_STANDBY);
    if expired {
        LIVE_SCREEN.store(false, Ordering::Release);
        crate::session_log::record(
            "live_media_standby",
            json!({ "reason": "idle_120s", "live_screen": false }),
        );
        return true;
    }
    false
}

pub fn push_camera_frame(b64: String) {
    if b64.is_empty() || b64.len() > MAX_CAMERA_B64_BYTES {
        return;
    }
    if let Ok(mut guard) = state().lock() {
        guard.camera_seq = guard.camera_seq.saturating_add(1);
        let seq = guard.camera_seq;
        guard.camera_frame = Some((seq, b64, Instant::now()));
    }
}

pub(crate) fn take_camera_frame_if_newer(last_seq: u64) -> Option<(u64, String)> {
    if !is_live_camera() {
        return None;
    }
    let guard = state().lock().ok()?;
    let (seq, b64, at) = guard.camera_frame.as_ref()?;
    if *seq > last_seq && at.elapsed() <= Duration::from_secs(4) {
        Some((*seq, b64.clone()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_frame_push_and_toggle_lifecycle() {
        set_live_camera(false);
        push_camera_frame("AAAA".into());
        assert!(take_camera_frame_if_newer(0).is_none());

        set_live_camera(true);
        push_camera_frame("BBBB".into());
        let (seq, data) = take_camera_frame_if_newer(0).expect("camera frame");
        assert_eq!(data, "BBBB");
        assert!(take_camera_frame_if_newer(seq).is_none());

        set_live_camera(false);
        assert!(take_camera_frame_if_newer(0).is_none());
    }

    #[test]
    fn desktop_task_guard_toggles_and_clears_on_drop() {
        assert!(!is_desktop_task_active());
        {
            let _guard = DesktopTaskGuard::enter();
            assert!(is_desktop_task_active());
        }
        assert!(!is_desktop_task_active());
    }
}
