//! Physical-pixel Win32 desktop. No window handles cross thread boundaries.

pub(crate) mod clipboard;
mod focus;
pub(crate) mod gdi;
mod input;
pub(crate) mod plan;
mod uia;

use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use super::*;
pub(crate) use focus::is_window_cloaked;
use gdi::{Dib, PhysicalPixels};
pub(crate) use input::is_own_input;

pub(crate) const PILL_PROPERTY: PCWSTR = w!("DeskDive.Pill");
pub(crate) const HUD_PROVEN_PROPERTY: PCWSTR = w!("DeskDive.HudProven");
// Back-to-back VK_PACKET bursts drop or repeat characters in Win11 Notepad; 5 ms still fails, 10 ms holds, 15 ms adds margin.
const TEXT_CHAR_GAP: std::time::Duration = std::time::Duration::from_millis(10);
const UIA_REPROBE_INTERVAL: usize = 10;

#[derive(Clone)]
pub struct Win32Desktop {
    core: Arc<DesktopCore>,
    caps: Capabilities,
}

fn backend(error: io::Error) -> DesktopError {
    DesktopError::Backend(error.to_string())
}

impl Win32Desktop {
    pub fn new() -> Result<Self, DesktopError> {
        let mut desktop = Self {
            core: Arc::default(),
            caps: Capabilities::default(),
        };
        desktop.monitors()?;
        // Probe the actual input desktop. A service may have display metrics
        // but no permission to read pixels from the interactive session.
        Dib::capture(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        })
        .map_err(|error| DesktopError::Unavailable(error.to_string()))?;
        desktop.caps = Capabilities {
            capture: true,
            capture_exclusion: probe_exclusion(),
            input_injection: true,
            physical_input_monitoring: input::Hooks::install().is_ok(),
        };
        Ok(desktop)
    }
}

pub(crate) fn rect(raw: RECT) -> Rect {
    Rect {
        x: raw.left,
        y: raw.top,
        width: u32::try_from(raw.right.saturating_sub(raw.left)).unwrap_or(0),
        height: u32::try_from(raw.bottom.saturating_sub(raw.top)).unwrap_or(0),
    }
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> i32 {
    // EnumDisplayMonitors invokes the callback synchronously.
    unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(monitor);
    1
}

fn monitor_info(monitor: HMONITOR) -> Result<MonitorInfo, DesktopError> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } == 0 {
        return Err(backend(io::Error::last_os_error()));
    }
    let (mut dpi, mut vertical) = (0, 0);
    let result = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) };
    if result < 0 || dpi == 0 {
        return Err(DesktopError::Backend(format!(
            "GetDpiForMonitor: {result:#x}"
        )));
    }
    let device = info
        .szDevice
        .split(|&ch| ch == 0)
        .next()
        .unwrap_or_default();
    Ok(MonitorInfo {
        id: String::from_utf16_lossy(device),
        bounds: rect(info.monitorInfo.rcMonitor),
        scale_factor: f64::from(dpi) / 96.0,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

pub(crate) fn exclude_from_capture(hwnd: HWND) -> bool {
    let mut actual = WDA_NONE;
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
            && GetWindowDisplayAffinity(hwnd, &mut actual) != 0
            && actual == WDA_EXCLUDEFROMCAPTURE
    }
}

fn probe_exclusion() -> bool {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return false;
        }
        let excluded = exclude_from_capture(hwnd);
        DestroyWindow(hwnd);
        excluded
    }
}

struct Coverage {
    bounds: Rect,
}

impl Coverage {
    fn check(&self) -> Result<(), DesktopError> {
        struct Probe<'a> {
            coverage: &'a Coverage,
            block: Option<plan::CoverageBlock>,
        }

        unsafe extern "system" fn inspect(hwnd: HWND, data: LPARAM) -> i32 {
            // SAFETY: EnumWindows invokes this callback synchronously on the
            // calling thread while `probe` remains exclusively owned on the
            // stack in `Coverage::check`.
            let probe = unsafe { &mut *(data as *mut Probe<'_>) };
            if unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 } {
                return 1;
            }
            let mut affinity = WDA_NONE;
            let known = unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 };
            let is_hud_layer = focus::window_class(hwnd).as_deref() == Some("DeskDive.Layer");
            let has_protected_affinity = known && affinity != WDA_NONE;
            let hud_proven = is_hud_layer
                && known
                && affinity == WDA_EXCLUDEFROMCAPTURE
                && unsafe { !GetPropW(hwnd, HUD_PROVEN_PROPERTY).is_null() };
            let cloaked =
                !is_hud_layer && has_protected_affinity && focus::is_window_cloaked(hwnd);
            let overlaps_source = if !is_hud_layer && has_protected_affinity && !cloaked {
                focus::outer_bounds(hwnd).map(|r| r.intersects(probe.coverage.bounds))
            } else {
                None
            };
            if let Some(reason) = plan::classify_coverage_window(
                is_hud_layer,
                hud_proven,
                has_protected_affinity,
                cloaked,
                overlaps_source,
            ) {
                probe.block = Some(reason);
                return 0;
            }
            1
        }

        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        if focus::foreground_identity().is_some_and(|id| id.is_password) {
            return Err(DesktopError::ProtectedContent(
                plan::CoverageBlock::ProtectedFocus.message().into(),
            ));
        }
        let mut probe = Probe {
            coverage: self,
            block: None,
        };
        if unsafe { EnumWindows(Some(inspect), std::ptr::from_mut(&mut probe) as LPARAM) } == 0 {
            let reason = probe.block.unwrap_or(plan::CoverageBlock::EnumerationFailed);
            let msg = reason.message().to_owned();
            return Err(match reason {
                plan::CoverageBlock::ProtectedFocus
                | plan::CoverageBlock::ProtectedWindowOverlap => DesktopError::ProtectedContent(msg),
                plan::CoverageBlock::UnverifiedHud | plan::CoverageBlock::EnumerationFailed => {
                    DesktopError::Unavailable(msg)
                }
            });
        }
        Ok(())
    }
}

impl Driver for Win32Desktop {
    fn core(&self) -> &DesktopCore {
        &self.core
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        let mut handles: Vec<HMONITOR> = Vec::new();
        let ok = unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect_monitor),
                (&raw mut handles) as LPARAM,
            )
        };
        if ok == 0 || handles.is_empty() {
            return Err(DesktopError::Unavailable(format!(
                "EnumDisplayMonitors: {}",
                io::Error::last_os_error()
            )));
        }
        let mut monitors = handles
            .into_iter()
            .map(monitor_info)
            .collect::<Result<Vec<_>, _>>()?;
        // A change in enumeration order alone does not invalidate a frame.
        monitors.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(monitors)
    }

    fn capture(&self, bounds: Rect) -> Result<RgbaImage, DesktopError> {
        Dib::capture(bounds).map_err(backend)
    }

    fn active_window(&self) -> Result<Option<WindowInfo>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return Ok(None);
            }
            let title_cap = GetWindowTextLengthW(hwnd).max(0).saturating_add(1) as usize;
            let mut title = vec![0u16; title_cap];
            let length = (GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32).max(0)
                as usize)
                .min(title.len());
            let app = focus::window_class(hwnd);
            let bounds = focus::outer_bounds(hwnd);
            let raw_pid = focus::window_pid(hwnd);
            let pid = (raw_pid != 0).then_some(raw_pid);
            let process_start_time = pid.and_then(focus::process_start_time);
            let process_name = pid.and_then(focus::process_basename);
            Ok(Some(WindowInfo {
                id: format!("{hwnd:p}"),
                title: String::from_utf16_lossy(&title[..length]),
                app,
                bounds,
                pid,
                process_start_time,
                process_name,
            }))
        }
    }

    fn pointer(&self) -> Result<Option<(i32, i32, bool, bool)>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        let mut point = POINT::default();
        unsafe {
            if GetPhysicalCursorPos(&mut point) == 0 {
                return Err(backend(io::Error::last_os_error()));
            }
            Ok(Some((
                point.x,
                point.y,
                GetAsyncKeyState(VK_LBUTTON.into()) < 0,
                GetAsyncKeyState(VK_RBUTTON.into()) < 0,
            )))
        }
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), DesktopError> {
        input::move_to(x, y)
    }

    fn button(&self, button: MouseButton, pressed: bool) -> Result<(), DesktopError> {
        input::button(button, pressed)
    }

    fn wheel(&self, delta: i32) -> Result<(), DesktopError> {
        input::wheel(delta)
    }

    fn key(&self, key: &str, pressed: bool) -> Result<(), DesktopError> {
        input::key(key, pressed)
    }

    fn validate_key(&self, key: &str) -> Result<(), DesktopError> {
        input::validate_key(key)
    }

    async fn type_text(&self, text: &str) -> Result<(), DesktopError> {
        let (expected, mut last_focus_hwnd) = match focus::foreground_basic_identity() {
            Some((id, h)) => (Some(id), h as isize),
            None => (None, 0),
        };
        if let Some(exp) = expected.as_ref() {
            if exp.is_password || uia::is_focused_element_password() {
                return Err(DesktopError::FocusChanged(
                    "refusing to type into a password or protected field".into(),
                ));
            }
        }
        let mut chars = text.chars().peekable();
        let mut index = 0usize;
        while let Some(ch) = chars.next() {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if index > 0 {
                tokio::time::sleep(TEXT_CHAR_GAP).await;
                if let Some(exp) = expected.as_ref() {
                    let current = focus::foreground_basic_identity();
                    let cur_focus_hwnd =
                        current.as_ref().map(|(_, h)| *h as isize).unwrap_or(0);
                    let mut cur_id = current.as_ref().map(|(id, _)| *id);
                    if let Some(id) = cur_id.as_mut()
                        && !id.is_password
                        && (cur_focus_hwnd != last_focus_hwnd || index % UIA_REPROBE_INTERVAL == 0)
                    {
                        last_focus_hwnd = cur_focus_hwnd;
                        if uia::is_focused_element_password() {
                            id.is_password = true;
                        }
                    }
                    if let Err(reason) = plan::focus_matches(exp, cur_id.as_ref()) {
                        return Err(DesktopError::FocusChanged(format!(
                            "typing aborted after {index} chars: {reason}"
                        )));
                    }
                }
            }
            index += 1;
            match ch {
                '\n' | '\r' => {
                    input::key("enter", true)?;
                    input::key("enter", false)?;
                }
                '\t' => {
                    input::key("tab", true)?;
                    input::key("tab", false)?;
                }
                _ => input::type_char(ch)?,
            }
        }
        Ok(())
    }

    fn input_events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>> {
        input::events()
    }

    fn caps(&self) -> Capabilities {
        self.caps
    }

    fn auto_scope_multi_monitor(&self) -> bool {
        true
    }

    fn focus_identity(&self) -> Option<FocusIdentity> {
        focus::foreground_identity()
    }

    fn shell_covering(&self, x: i32, y: i32) -> Option<Rect> {
        let bars = focus::taskbar_rects();
        if bars.is_empty() {
            return None;
        }
        let target_is_taskbar = focus::point_targets_taskbar(x, y);
        plan::shell_covering_decision((x, y), &bars, target_is_taskbar)
    }

    fn coverage_check(&self, bounds: Rect) -> Result<(), DesktopError> {
        Coverage { bounds }.check()
    }

    fn observe_semantics(&self) -> Result<Vec<SemanticNode>, DesktopError> {
        uia::observe_foreground_semantics()
    }

    fn act_semantic(
        &self,
        node_id: u64,
        op: SemanticOp,
        keep_mouse_free: bool,
    ) -> Result<Option<String>, DesktopError> {
        uia::act_semantic(node_id, op, keep_mouse_free)
    }

    fn clipboard_write_text(&self, text: &str) -> Result<(), DesktopError> {
        clipboard::write_unicode_text(text)
    }

    fn clipboard_write_files(&self, paths: &[String]) -> Result<(), DesktopError> {
        clipboard::write_drop_files(paths)
    }

    fn tile_hashes(
        &self,
        bounds: Rect,
        roi: Option<Rect>,
        tile_px: u32,
    ) -> Result<Vec<u64>, DesktopError> {
        gdi::capture_tile_hashes(bounds, roi, tile_px).map_err(backend)
    }
}
