//! Win32 foreground identity, process metadata, DWM cloak checks, and taskbar bounds.

use std::ptr::{null, null_mut};

use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, POINT, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::{
            Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage},
            WindowsAndMessaging::{
                FindWindowExW, FindWindowW, GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor,
                GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
                GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, WindowFromPoint,
            },
        },
    },
    core::w,
};

use super::{gdi::PhysicalPixels, rect, uia};
use crate::desktop::{FocusIdentity, Rect};

const ES_PASSWORD_STYLE: u32 = 0x0020;

pub(crate) fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

pub(crate) fn outer_bounds(hwnd: HWND) -> Option<Rect> {
    let mut raw = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut raw).cast(),
            size_of::<RECT>() as u32,
        ) >= 0
            || GetWindowRect(hwnd, &mut raw) != 0
    };
    ok.then(|| rect(raw))
}

pub(crate) fn window_class(hwnd: HWND) -> Option<String> {
    let mut class = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    let len = (len.max(0) as usize).min(class.len());
    (len > 0).then(|| String::from_utf16_lossy(&class[..len]))
}

pub(crate) fn window_pid(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

pub(crate) fn process_start_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let ok = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub(crate) fn process_basename(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    let base = full
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(full.as_str())
        .trim();
    (!base.is_empty()).then(|| base.to_owned())
}

fn is_classic_password_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let Some(cls) = window_class(hwnd) else {
        return false;
    };
    let lower = cls.to_ascii_lowercase();
    if !lower.contains("edit") {
        return false;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    style & ES_PASSWORD_STYLE != 0
}

fn focused_child_hwnd(fg: HWND) -> HWND {
    let tid = unsafe { GetWindowThreadProcessId(fg, null_mut()) };
    if tid == 0 {
        return null_mut();
    }
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut info) } == 0 {
        return null_mut();
    }
    info.hwndFocus
}

/// Fast foreground identity probe without UIA COM overhead (suitable for per-keystroke checks).
/// Returns `(FocusIdentity, focused_child_hwnd)`.
pub(crate) fn foreground_basic_identity() -> Option<(FocusIdentity, HWND)> {
    let _pixels = PhysicalPixels::enter().ok();
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let start_time = process_start_time(pid).unwrap_or(0);
    let focus_hwnd = focused_child_hwnd(hwnd);
    let is_password = is_classic_password_hwnd(focus_hwnd) || is_classic_password_hwnd(hwnd);
    Some((
        FocusIdentity {
            hwnd: hwnd as isize,
            pid,
            start_time,
            is_password,
        },
        focus_hwnd,
    ))
}

/// Full foreground identity including a bounded UIA password-field check for modern apps/browsers.
pub(crate) fn foreground_identity() -> Option<FocusIdentity> {
    let (mut id, _) = foreground_basic_identity()?;
    if !id.is_password && uia::is_focused_element_password() {
        id.is_password = true;
    }
    Some(id)
}

fn is_taskbar_class(hwnd: HWND) -> bool {
    let Some(cls) = window_class(hwnd) else {
        return false;
    };
    cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd"
}

/// Collects visible, uncloaked taskbar rectangles paired with whether taskbar auto-hide is enabled.
pub(crate) fn taskbar_rects() -> Vec<(Rect, bool)> {
    let _pixels = match PhysicalPixels::enter() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let auto_hide = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32 & ABS_AUTOHIDE != 0;

    let mut out = Vec::new();
    let primary = unsafe { FindWindowW(w!("Shell_TrayWnd"), null()) };
    if !primary.is_null()
        && unsafe { IsWindowVisible(primary) } != 0
        && !is_window_cloaked(primary)
        && let Some(r) = outer_bounds(primary)
    {
        out.push((r, auto_hide));
    }
    let mut prev = null_mut();
    loop {
        let next = unsafe { FindWindowExW(null_mut(), prev, w!("Shell_SecondaryTrayWnd"), null()) };
        if next.is_null() {
            break;
        }
        if unsafe { IsWindowVisible(next) } != 0
            && !is_window_cloaked(next)
            && let Some(r) = outer_bounds(next)
        {
            out.push((r, auto_hide));
        }
        prev = next;
    }
    out
}

/// Checks whether the physical screen point directly hits a taskbar window.
pub(crate) fn point_targets_taskbar(x: i32, y: i32) -> bool {
    let _pixels = match PhysicalPixels::enter() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if hwnd.is_null() {
        return false;
    }
    if is_taskbar_class(hwnd) {
        return true;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    !root.is_null() && root != hwnd && is_taskbar_class(root)
}
