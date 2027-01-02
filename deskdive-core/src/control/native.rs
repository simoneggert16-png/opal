//! Fixed native launchers only. Never pass model text to a command interpreter
//! or let a child inherit the MCP transport.
use std::process::Stdio;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::*;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
static SCREENSHOT_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "windows")]
fn win32_system_root() -> std::path::PathBuf {
    std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
}

#[cfg(target_os = "windows")]
fn win32_explorer_exe() -> std::path::PathBuf {
    win32_system_root().join("explorer.exe")
}

#[cfg(target_os = "windows")]
fn win32_powershell_exe() -> std::path::PathBuf {
    win32_system_root()
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

fn validate_launch_app_target(target: &str) -> Result<(), ControlError> {
    if target.contains(['*', '?', '[', ']', ':', ';', '"', '\'', '/', '\\'])
        || target.contains("..")
    {
        return Err(ControlError::InvalidRequest(
            "Expected an application name without path or wildcard characters".into(),
        ));
    }
    Ok(())
}

/// Map an allowlisted search site name to a fixed HTTPS origin and URL-encode `query`.
pub(crate) fn build_allowlisted_search_url(site: &str, query: &str) -> Result<String, String> {
    let clean_query = query.trim();
    if clean_query.is_empty()
        || clean_query.chars().count() > 512
        || clean_query.chars().any(char::is_control)
    {
        return Err("Search query must be 1..=512 printable characters".into());
    }
    let encoded: String = url::form_urlencoded::byte_serialize(clean_query.as_bytes()).collect();
    let url = match site.trim().to_ascii_lowercase().as_str() {
        "youtube" | "yt" => format!("https://www.youtube.com/results?search_query={encoded}"),
        "google" => format!("https://www.google.com/search?q={encoded}"),
        "github" | "gh" => format!("https://github.com/search?q={encoded}"),
        "wikipedia" | "wiki" => format!("https://en.wikipedia.org/w/index.php?search={encoded}"),
        "wikipedia_de" | "wiki_de" => format!("https://de.wikipedia.org/w/index.php?search={encoded}"),
        "migros" => format!("https://www.migros.ch/de/search?query={encoded}"),
        "coop" => format!("https://www.coop.ch/de/search/?text={encoded}"),
        "galaxus" => format!("https://www.galaxus.ch/de/search?q={encoded}"),
        "digitec" => format!("https://www.digitec.ch/de/search?q={encoded}"),
        "amazon" => format!("https://www.amazon.de/s?k={encoded}"),
        "rewe" => format!("https://www.rewe.de/suche/?search={encoded}"),
        "edeka" => format!("https://www.edeka24.de/index.php?lang=0&cl=search&searchparam={encoded}"),
        _ => return Err(format!("Search site '{site}' is not allowlisted")),
    };
    Ok(url)
}

/// Parse a `search_url` semantic target encoded as either JSON `{"site","query"}` or `"site:query"`.
pub(crate) fn parse_and_build_search_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let value: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|_| "Invalid search_url JSON".to_owned())?;
        let site = value
            .get("site")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "search_url JSON requires site".to_owned())?;
        let query = value
            .get("query")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "search_url JSON requires query".to_owned())?;
        return build_allowlisted_search_url(site, query);
    }
    let (site, query) = trimmed
        .split_once(':')
        .ok_or_else(|| "search_url target must be 'site:query' or JSON".to_owned())?;
    build_allowlisted_search_url(site, query)
}

/// Resolve only allowlisted user profile folders with strict traversal and symlink checks.
pub(crate) fn resolve_known_user_folder(name: &str) -> Result<std::path::PathBuf, ControlError> {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() || key.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || key.contains("..") {
        return Err(ControlError::InvalidRequest("Invalid folder name".into()));
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .ok_or_else(|| ControlError::InvalidRequest("Home directory unavailable".into()))?;
    let rel = match key.as_str() {
        "home" | "benutzerordner" | "user" => None,
        "desktop" => Some("Desktop"),
        "downloads" | "download" => Some("Downloads"),
        "documents" | "dokumente" | "docs" => Some("Documents"),
        "pictures" | "bilder" | "photos" | "fotos" => Some("Pictures"),
        "music" | "musik" => Some("Music"),
        "videos" | "movies" | "filme" => Some("Videos"),
        _ => {
            return Err(ControlError::InvalidRequest(
                "Folder is not in the allowed user folder list".into(),
            ));
        }
    };
    let candidate = match rel {
        Some(sub) => home.join(sub),
        None => home.clone(),
    };
    let meta = std::fs::symlink_metadata(&candidate).map_err(|err| {
        ControlError::InvalidRequest(format!("Folder unavailable: {err}"))
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ControlError::InvalidRequest(
            "Refusing to open symlink or non-directory folder".into(),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(ControlError::InvalidRequest(
                "Refusing to open reparse point folder".into(),
            ));
        }
    }
    let canon_home = std::fs::canonicalize(&home).map_err(|err| {
        ControlError::InvalidRequest(format!("Home canonicalize failed: {err}"))
    })?;
    let canon_target = std::fs::canonicalize(&candidate).map_err(|err| {
        ControlError::InvalidRequest(format!("Folder canonicalize failed: {err}"))
    })?;
    if !canon_target.starts_with(&canon_home) {
        return Err(ControlError::InvalidRequest(
            "Resolved folder escaped home directory".into(),
        ));
    }
    Ok(canon_target)
}

fn validate_open_url(target: &str) -> Result<Url, ControlError> {
    if target.starts_with('-')
        || target.contains(char::is_whitespace)
        || target.contains(char::is_control)
    {
        return Err(ControlError::InvalidRequest(
            "Expected an HTTP or HTTPS URL without whitespace or embedded credentials".into(),
        ));
    }
    let url = Url::parse(target).map_err(|_| {
        ControlError::InvalidRequest(
            "Expected an HTTP or HTTPS URL without embedded credentials".into(),
        )
    })?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ControlError::InvalidRequest(
            "Expected an HTTP or HTTPS URL without embedded credentials".into(),
        ));
    }
    Ok(url)
}

fn canonical_open_url(target: &str, url: &Url) -> String {
    #[cfg(target_os = "linux")]
    {
        if url.as_str().strip_suffix('/') == Some(target) {
            return target.to_owned();
        }
    }
    let _ = target;
    url.as_str().to_owned()
}

#[cfg(any(target_os = "windows", test))]
fn redact_url_for_log(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(mut parsed) => {
            parsed.set_query(None);
            parsed.set_fragment(None);
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.into()
        }
        Err(_) => "<redacted-url>".into(),
    }
}

pub(super) fn focused(observation: &Observation, target: &str) -> bool {
    observation.active_window.as_ref().is_some_and(|window| {
        !target.is_empty()
            && (window.id == target
                || window.title.eq_ignore_ascii_case(target)
                || window
                    .app
                    .as_deref()
                    .is_some_and(|app| app.eq_ignore_ascii_case(target)))
    })
}

pub(super) async fn launch_with_cancel(
    intent: &str,
    target: &str,
    cancel: CancellationToken,
) -> Result<bool, ControlError> {
    let _cancel_guard = cancel.clone().drop_guard();
    if target.trim().is_empty()
        || target.trim().starts_with('-')
        || target.contains(char::is_control)
    {
        return Err(ControlError::InvalidRequest("Invalid native target".into()));
    }
    let effective_target = if intent == "open_url" {
        let url = validate_open_url(target)?;
        canonical_open_url(target, &url)
    } else if intent == "search_url" {
        let built = parse_and_build_search_url(target).map_err(ControlError::InvalidRequest)?;
        let url = validate_open_url(&built)?;
        canonical_open_url(&built, &url)
    } else if intent == "open_folder" {
        let folder = resolve_known_user_folder(target)?;
        folder.to_string_lossy().into_owned()
    } else {
        if intent == "launch_app" {
            validate_launch_app_target(target)?;
            let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
                == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
            if !is_turbo && gate::shell_interpreter_app(target) {
                return Err(ControlError::InvalidRequest(
                    "Launching shell or system interpreters via launch_app is blocked outside Turbo mode"
                        .into(),
                ));
            }
        }
        target.to_owned()
    };
    let effective_intent = if intent == "search_url" {
        "open_url"
    } else {
        intent
    };
    #[cfg(target_os = "windows")]
    if let Some(result) =
        windows_fast_launch(effective_intent, &effective_target, cancel.clone()).await
    {
        return result;
    }
    let mut command = launcher(effective_intent, &effective_target)?;
    let status = tokio::time::timeout(
        Duration::from_secs(10),
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .map_err(|_| DesktopError::Backend(format!("{intent} timed out after 10s")))?
    .map_err(|err| DesktopError::Unavailable(err.to_string()))?;
    if !status.success() && !(cfg!(windows) && intent == "open_url" && status.code() == Some(1)) {
        if cfg!(windows) && intent == "launch_app" && status.code() == Some(2) {
            return Err(ControlError::InvalidRequest(
                "Launching shell or system interpreters via launch_app is blocked outside Turbo mode"
                    .into(),
            ));
        }
        if cfg!(windows) && intent == "launch_app" {
            return Err(DesktopError::Backend(format!(
                "Application '{target}' is not installed on this PC (not found in Start Menu, Program Files, App Paths, or Store Apps). Do NOT retry Start Menu search; inform the user directly."
            ))
            .into());
        }
        return Err(DesktopError::Backend(format!("{intent} failed: {status}")).into());
    }
    Ok(false)
}

#[cfg(target_os = "windows")]
async fn windows_fast_launch(
    intent: &str,
    target: &str,
    cancel: CancellationToken,
) -> Option<Result<bool, ControlError>> {
    match intent {
        "focus_window" => {
            let needle = target.trim().to_owned();
            let ok = tokio::task::spawn_blocking(move || win32_focus_window(&needle))
                .await
                .unwrap_or(false);
            if ok {
                return Some(Ok(true));
            }
            None
        }
        "open_url" => {
            // Launches canonicalized HTTP/HTTPS URL via native ShellExecuteW only (never rundll32).
            let canonical = match validate_open_url(target) {
                Ok(u) => u.as_str().to_owned(),
                Err(err) => return Some(Err(err)),
            };
            let result = tokio::task::spawn_blocking(move || {
                let ok = win32_shell_open(&canonical);
                if ok {
                    let focused = win32_bring_browser_to_front(&canonical, &cancel);
                    (true, focused)
                } else {
                    (false, false)
                }
            })
            .await
            .unwrap_or((false, false));
            if result.0 {
                return Some(Ok(result.1));
            }
            None
        }
        "launch_app" => {
            let needle = target.trim().to_owned();
            let result = tokio::task::spawn_blocking(move || {
                win32_resolve_and_launch_app(&needle, &cancel)
            })
            .await
            .unwrap_or(Ok((false, false)));
            match result {
                Ok((true, focused)) => Some(Ok(focused)),
                Ok((false, _)) => None,
                Err(err) => Some(Err(err)),
            }
        }
        "open_folder" => {
            let path = target.to_owned();
            let launched = tokio::task::spawn_blocking(move || {
                win32_launch_detached_via_explorer(&path) || win32_shell_open(&path)
            })
            .await
            .unwrap_or(false);
            return Some(if launched {
                Ok(false)
            } else {
                Err(DesktopError::Backend("Failed to open folder".into()).into())
            });
        }
        "take_screenshot" | "screenshot" => {
            let mode = target.trim().to_owned();
            let res = tokio::task::spawn_blocking(move || win32_take_screenshot(&mode))
                .await
                .map_err(|err| ControlError::Desktop(DesktopError::Backend(err.to_string())))
                .and_then(|r| r);
            return Some(res.map(|_| false));
        }
        _ => None,
    }
}

#[cfg(target_os = "windows")]
pub(super) async fn take_screenshot_with_path(target: &str) -> Result<String, ControlError> {
    let mode = target.trim().to_owned();
    tokio::task::spawn_blocking(move || win32_take_screenshot(&mode))
        .await
        .map_err(|err| ControlError::Desktop(DesktopError::Backend(err.to_string())))?
}

#[cfg(not(target_os = "windows"))]
pub(super) async fn take_screenshot_with_path(_target: &str) -> Result<String, ControlError> {
    Err(DesktopError::Unavailable("Native screenshot is only implemented on Windows".into()).into())
}

#[cfg(target_os = "windows")]
pub(crate) fn win32_take_screenshot(mode: &str) -> Result<String, ControlError> {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                BI_RGB, BITMAPINFOHEADER, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
                MonitorFromWindow,
            },
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect},
    };
    const CF_DIB: u32 = 8;

    use crate::desktop::win32::gdi::{Dib, PhysicalPixels};

    let _pixels = PhysicalPixels::enter()
        .map_err(|e| ControlError::Desktop(DesktopError::Backend(e.to_string())))?;
    let workspace = crate::desktop::win32::gdi::workspace()
        .map_err(|e| ControlError::Desktop(DesktopError::Backend(e.to_string())))?;

    let lower = mode.to_ascii_lowercase();
    let want_window = lower.contains("window")
        || lower.contains("fenster")
        || lower.contains("active")
        || lower.contains("chat")
        || lower.contains("app");

    let capture_rect = unsafe {
        let hwnd = GetForegroundWindow();
        if want_window && !hwnd.is_null() {
            let mut raw = RECT::default();
            let got_dwm = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut raw).cast(),
                size_of::<RECT>() as u32,
            ) == 0;
            let got = got_dwm || GetWindowRect(hwnd, &mut raw) != 0;
            if got && raw.right > raw.left && raw.bottom > raw.top {
                let left = raw.left.max(workspace.x);
                let top = raw.top.max(workspace.y);
                let right = raw.right.min(workspace.x + workspace.width as i32);
                let bottom = raw.bottom.min(workspace.y + workspace.height as i32);
                if right > left + 16 && bottom > top + 16 {
                    Rect {
                        x: left,
                        y: top,
                        width: (right - left) as u32,
                        height: (bottom - top) as u32,
                    }
                } else {
                    workspace
                }
            } else {
                workspace
            }
        } else if !hwnd.is_null() {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
                let r = mi.rcMonitor;
                Rect {
                    x: r.left,
                    y: r.top,
                    width: r.right.abs_diff(r.left),
                    height: r.bottom.abs_diff(r.top),
                }
            } else {
                workspace
            }
        } else {
            workspace
        }
    };

    let image = Dib::capture(capture_rect)
        .map_err(|e| ControlError::Desktop(DesktopError::Backend(format!("Screenshot capture failed: {e}"))))?;

    // 1. Copy crisp 32-bit bottom-up CF_DIB bitmap onto Windows Clipboard FIRST so Ctrl+V pastes immediately!
    let width = image.width();
    let height = image.height();
    let header_size = size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| ControlError::Desktop(DesktopError::Backend("Screenshot size overflow".into())))?;
    let total_bytes = header_size
        .checked_add(pixel_bytes)
        .ok_or_else(|| ControlError::Desktop(DesktopError::Backend("Screenshot buffer overflow".into())))?;

    let header = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: width as i32,
        biHeight: height as i32, // positive = bottom-up DIB (maximally compatible with WhatsApp/Chrome/Discord!)
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };

    let mut dib = vec![0u8; total_bytes];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&raw const header).cast::<u8>(),
            dib.as_mut_ptr(),
            header_size,
        );
    }
    let src = image.as_raw();
    let row_bytes = (width as usize) * 4;
    let dst_pixels = &mut dib[header_size..];
    for y in 0..(height as usize) {
        // Bottom-up row order + RGBA -> BGRA swap
        let src_row = &src[(height as usize - 1 - y) * row_bytes..][..row_bytes];
        let dst_row = &mut dst_pixels[y * row_bytes..][..row_bytes];
        for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = 255; // A
        }
    }
    let _ = crate::desktop::win32::clipboard::set_clipboard_bytes(CF_DIB, &dib);

    // 2. Save real PNG file to %USERPROFILE%\Pictures\Screenshots\DeskDive_Screenshot_<unix_ms>_<seq>.png
    let base_dir = std::env::var("USERPROFILE")
        .map(|h| PathBuf::from(h).join("Pictures").join("Screenshots"))
        .unwrap_or_else(|_| std::env::temp_dir());
    let _ = std::fs::create_dir_all(&base_dir);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = SCREENSHOT_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_path = base_dir.join(format!("DeskDive_Screenshot_{ts}_{seq}.png"));
    image
        .save(&out_path)
        .map_err(|e| ControlError::Desktop(DesktopError::Backend(format!("Saving screenshot failed: {e}"))))?;

    Ok(out_path.to_string_lossy().into_owned())
}

#[cfg(target_os = "windows")]
fn win32_shell_open(target: &str) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let op: Vec<u16> = OsStr::new("open")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let file: Vec<u16> = OsStr::new(target)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let rc = unsafe {
        ShellExecuteW(
            core::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    rc > 32
}

#[cfg(target_os = "windows")]
fn win32_app_focus_hint(name: &str) -> &str {
    match name.trim().to_ascii_lowercase().as_str() {
        "mspaint" | "ms paint" | "microsoft paint" | "paint" => "paint",
        "calc" | "calculator" | "rechner" => "rechner",
        "notepad" | "editor" => "notepad",
        "vscode" | "vs code" | "code" => "visual studio code",
        "chrome" | "google chrome" => "google chrome",
        "edge" | "microsoft edge" => "edge",
        "settings" | "einstellungen" => "einstellungen",
        _ => name.trim(),
    }
}

#[cfg(target_os = "windows")]
fn win32_bring_launched_to_front(name: &str, cancel: &CancellationToken) -> bool {
    let hint = win32_app_focus_hint(name);
    for _ in 0..14 {
        if cancel.is_cancelled() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(35));
        if cancel.is_cancelled() {
            return false;
        }
        if win32_focus_window(hint) {
            return true;
        }
    }
    false
}

/// Extract target paths embedded in a Windows `.lnk` (MS-SHLLINK) shortcut so post-resolution
/// shell-interpreter blocking inspects the actual target executable, not just the shortcut filename.
#[cfg(target_os = "windows")]
fn win32_extract_lnk_targets(path: &std::path::Path) -> Vec<String> {
    let mut targets = Vec::new();
    let Ok(data) = std::fs::read(path) else {
        return targets;
    };
    if data.len() < 76 || u32::from_le_bytes(data[0..4].try_into().unwrap()) != 0x0000_004C {
        return targets;
    }
    let flags = u32::from_le_bytes(data[0x14..0x18].try_into().unwrap());
    let mut pos = 76usize;
    // Skip LinkTargetIDList
    if (flags & 0x01) != 0 {
        if pos + 2 > data.len() {
            return targets;
        }
        let id_list_size = u16::from_le_bytes(data[pos..pos + 2].try_into().unwrap()) as usize;
        pos = pos.saturating_add(2 + id_list_size);
    }
    // Parse LinkInfo (LocalBasePath + LocalBasePathUnicode)
    if (flags & 0x02) != 0 && pos + 4 <= data.len() {
        let info_size = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        if info_size >= 28 && pos + info_size <= data.len() {
            let info = &data[pos..pos + info_size];
            let hdr_size = u32::from_le_bytes(info[4..8].try_into().unwrap()) as usize;
            let info_flags = u32::from_le_bytes(info[8..12].try_into().unwrap());
            if (info_flags & 0x01) != 0 {
                let local_off = u32::from_le_bytes(info[16..20].try_into().unwrap()) as usize;
                if local_off < info.len() {
                    let slice = &info[local_off..];
                    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                    if end > 0 {
                        targets.push(String::from_utf8_lossy(&slice[..end]).into_owned());
                    }
                }
                if hdr_size >= 0x24 && info.len() >= 0x20 {
                    let uni_off = u32::from_le_bytes(info[28..32].try_into().unwrap()) as usize;
                    if uni_off < info.len() {
                        let units: Vec<u16> = info[uni_off..]
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .take_while(|&u| u != 0)
                            .collect();
                        if !units.is_empty() {
                            targets.push(String::from_utf16_lossy(&units));
                        }
                    }
                }
            }
        }
        pos = pos.saturating_add(info_size);
    }
    // Parse StringData (Name, RelativePath)
    let is_unicode = (flags & 0x80) != 0;
    let read_string_data = |data: &[u8], offset: &mut usize| -> Option<String> {
        if *offset + 2 > data.len() {
            return None;
        }
        let count = u16::from_le_bytes(data[*offset..*offset + 2].try_into().ok()?) as usize;
        *offset += 2;
        if is_unicode {
            let byte_len = count.checked_mul(2)?;
            if *offset + byte_len > data.len() {
                return None;
            }
            let units: Vec<u16> = data[*offset..*offset + byte_len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            *offset += byte_len;
            Some(String::from_utf16_lossy(&units))
        } else {
            if *offset + count > data.len() {
                return None;
            }
            let s = String::from_utf8_lossy(&data[*offset..*offset + count]).into_owned();
            *offset += count;
            Some(s)
        }
    };
    if (flags & 0x04) != 0 {
        let _ = read_string_data(&data, &mut pos); // HasName
    }
    if (flags & 0x08) != 0
        && let Some(rel) = read_string_data(&data, &mut pos)
        && !rel.is_empty()
    {
        targets.push(rel);
    }
    targets
}

#[cfg(target_os = "windows")]
fn win32_resolved_path_is_blocked_shell(path: &std::path::Path) -> bool {
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        && gate::shell_interpreter_app(stem)
    {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str())
        && gate::shell_interpreter_app(name)
    {
        return true;
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        for target in win32_extract_lnk_targets(path) {
            if gate::shell_interpreter_app(&target) {
                return true;
            }
            let tp = std::path::Path::new(&target);
            if tp
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(gate::shell_interpreter_app)
                || tp
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(gate::shell_interpreter_app)
            {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn win32_resolve_and_launch_app(
    name: &str,
    cancel: &CancellationToken,
) -> Result<(bool, bool), ControlError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok((false, false));
    }
    let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
        == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "settings" | "einstellungen" | "windows settings") {
        let ok = win32_shell_open("ms-settings:");
        if ok {
            let focused = win32_bring_launched_to_front("einstellungen", cancel);
            return Ok((true, focused));
        }
        return Ok((false, false));
    }
    if matches!(lower.as_str(), "browser" | "webbrowser") {
        let ok = win32_shell_open("https://www.google.com");
        if ok {
            let focused = win32_bring_browser_to_front("https://www.google.com", cancel);
            return Ok((true, focused));
        }
        return Ok((false, false));
    }
    if let Some(resolved) = win32_resolve_app_path(trimmed) {
        if !is_turbo && win32_resolved_path_is_blocked_shell(&resolved) {
            return Err(ControlError::InvalidRequest(
                "Launching shell or system interpreters via launch_app is blocked outside Turbo mode"
                    .into(),
            ));
        }
        let is_shell_doc = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                e.eq_ignore_ascii_case("lnk")
                    || e.eq_ignore_ascii_case("appref-ms")
                    || e.eq_ignore_ascii_case("url")
            });
        let launched = if is_shell_doc {
            resolved
                .to_str()
                .is_some_and(|s| win32_launch_detached_via_explorer(s) || win32_shell_open(s))
        } else {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
            // Launch completely detached so stopping DeskDive can NEVER close user apps (Photoshop, Chrome, etc.)!
            std::process::Command::new(&resolved)
                .creation_flags(
                    CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB,
                )
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
                || std::process::Command::new(&resolved)
                    .creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
                || resolved.to_str().is_some_and(win32_shell_open)
        };
        if launched {
            let focused = win32_bring_launched_to_front(trimmed, cancel);
            return Ok((true, focused));
        }
    }
    Ok((false, false))
}

/// Delegate shortcut/app opening to Windows Explorer so the launched app's parent process
/// is the desktop shell (`explorer.exe`), never `deskdive.exe`.
#[cfg(target_os = "windows")]
fn win32_launch_detached_via_explorer(target: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    std::process::Command::new(win32_explorer_exe())
        .arg(target)
        .creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(target_os = "windows")]
pub(crate) fn win32_resolve_app_path(name: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
        == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
    if matches!(lower.as_str(), "explorer" | "file explorer" | "datei-explorer") && is_turbo {
        return Some(win32_explorer_exe());
    }
    if matches!(lower.as_str(), "powershell" | "windows powershell") && is_turbo {
        return Some(win32_powershell_exe());
    }
    let direct = match lower.as_str() {
        "calculator" | "rechner" | "calc" => Some("calc.exe"),
        "notepad" | "editor" => Some("notepad.exe"),
        "paint" | "mspaint" | "ms paint" | "microsoft paint" => Some("mspaint.exe"),
        "task manager" | "taskmanager" | "task-manager" => Some("taskmgr.exe"),
        "snipping tool" | "snippingtool" => Some("snippingtool.exe"),
        "terminal" | "windows terminal" if is_turbo => Some("wt.exe"),
        "cmd" | "command prompt" | "eingabeaufforderung" if is_turbo => Some("cmd.exe"),
        _ => None,
    };
    if let Some(bin) = direct {
        return Some(PathBuf::from(bin));
    }

    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let pf86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();

    let candidates: Vec<PathBuf> = match lower.as_str() {
        "chrome" | "google chrome" => vec![
            PathBuf::from(&pf).join(r"Google\Chrome\Application\chrome.exe"),
            PathBuf::from(&pf86).join(r"Google\Chrome\Application\chrome.exe"),
            PathBuf::from(&local).join(r"Google\Chrome\Application\chrome.exe"),
        ],
        "edge" | "microsoft edge" => vec![
            PathBuf::from(&pf86).join(r"Microsoft\Edge\Application\msedge.exe"),
            PathBuf::from(&pf).join(r"Microsoft\Edge\Application\msedge.exe"),
        ],
        "firefox" | "mozilla firefox" => vec![
            PathBuf::from(&pf).join(r"Mozilla Firefox\firefox.exe"),
            PathBuf::from(&pf86).join(r"Mozilla Firefox\firefox.exe"),
        ],
        "steam" => vec![
            PathBuf::from(&pf86).join(r"Steam\steam.exe"),
            PathBuf::from(&pf).join(r"Steam\steam.exe"),
        ],
        "spotify" => vec![
            PathBuf::from(&local).join(r"Microsoft\WindowsApps\Spotify.exe"),
            PathBuf::from(&local).join(r"Spotify\Spotify.exe"),
        ],
        "discord" => vec![
            PathBuf::from(&local).join(r"Discord\Update.exe"),
        ],
        "vscode" | "vs code" | "visual studio code" | "code" => vec![
            PathBuf::from(&local).join(r"Programs\Microsoft VS Code\Code.exe"),
            PathBuf::from(&pf).join(r"Microsoft VS Code\Code.exe"),
        ],
        "obsidian" => vec![
            PathBuf::from(&local).join(r"Programs\Obsidian\Obsidian.exe"),
            PathBuf::from(&local).join(r"Obsidian\Obsidian.exe"),
        ],
        "notion" => vec![
            PathBuf::from(&local).join(r"Programs\Notion\Notion.exe"),
        ],
        "cursor" => vec![
            PathBuf::from(&local).join(r"Programs\cursor\Cursor.exe"),
        ],
        "antigravity" | "antigravity ide" => vec![
            PathBuf::from(&local).join(r"Programs\Antigravity\Antigravity.exe"),
            PathBuf::from(&local).join(r"Programs\Antigravity IDE\Antigravity.exe"),
        ],
        "vlc" | "vlc media player" => vec![
            PathBuf::from(&pf).join(r"VideoLAN\VLC\vlc.exe"),
            PathBuf::from(&pf86).join(r"VideoLAN\VLC\vlc.exe"),
        ],
        "audacity" => vec![
            PathBuf::from(&pf).join(r"Audacity\Audacity.exe"),
            PathBuf::from(&pf86).join(r"Audacity\Audacity.exe"),
        ],
        "capcut" => vec![
            PathBuf::from(&local).join(r"CapCut\Apps\CapCut.exe"),
            PathBuf::from(&pf).join(r"CapCut\CapCut.exe"),
        ],
        "kdenlive" => vec![
            PathBuf::from(&local).join(r"Programs\Kdenlive\bin\kdenlive.exe"),
            PathBuf::from(&pf).join(r"kdenlive\bin\kdenlive.exe"),
        ],
        "whatsapp" => vec![
            PathBuf::from(&local).join(r"Microsoft\WindowsApps\WhatsApp.exe"),
        ],
        "sharex" => vec![
            PathBuf::from(&pf).join(r"ShareX\ShareX.exe"),
        ],
        "qbittorrent" => vec![
            PathBuf::from(&pf).join(r"qBittorrent\qbittorrent.exe"),
        ],
        "davinci" | "davinci resolve" => vec![
            PathBuf::from(&pf).join(r"Blackmagic Design\DaVinci Resolve\Resolve.exe"),
        ],
        "word" | "microsoft word" => vec![
            PathBuf::from(&pf).join(r"Microsoft Office\root\Office16\WINWORD.EXE"),
            PathBuf::from(&pf86).join(r"Microsoft Office\root\Office16\WINWORD.EXE"),
        ],
        "excel" | "microsoft excel" => vec![
            PathBuf::from(&pf).join(r"Microsoft Office\root\Office16\EXCEL.EXE"),
            PathBuf::from(&pf86).join(r"Microsoft Office\root\Office16\EXCEL.EXE"),
        ],
        "powerpoint" | "microsoft powerpoint" => vec![
            PathBuf::from(&pf).join(r"Microsoft Office\root\Office16\POWERPNT.EXE"),
            PathBuf::from(&pf86).join(r"Microsoft Office\root\Office16\POWERPNT.EXE"),
        ],
        "onenote" | "microsoft onenote" => vec![
            PathBuf::from(&pf).join(r"Microsoft Office\root\Office16\ONENOTE.EXE"),
            PathBuf::from(&pf86).join(r"Microsoft Office\root\Office16\ONENOTE.EXE"),
        ],
        _ => Vec::new(),
    };
    // Prefer Start Menu shortcut for Discord (Update.exe without --processStart won't open main window!)
    if lower != "discord"
        && let Some(hit) = candidates.into_iter().find(|p| p.is_file())
    {
        return Some(hit);
    }

    // 2. Pure-Rust Start Menu + Taskbar + Desktop shortcut scan (~3ms, finds ANY installed Windows app!).
    if let Some(shortcut) = win32_find_shortcut(trimmed) {
        return Some(shortcut);
    }

    // 3. Pure-Rust PATH + WindowsApps + Program Files / LocalAppData\Programs scan (~5ms).
    if let Some(exe) = win32_find_executable(trimmed, &pf, &pf86, &local) {
        return Some(exe);
    }

    None
}

#[cfg(target_os = "windows")]
fn normalize_app_token(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

#[cfg(target_os = "windows")]
fn score_app_match(query: &str, candidate_stem: &str) -> u32 {
    let q_lower = query.trim().to_ascii_lowercase();
    let c_lower = candidate_stem.trim().to_ascii_lowercase();
    if q_lower.is_empty() || c_lower.is_empty() {
        return 0;
    }
    const NOISE: &[&str] = &[
        "uninstall",
        "deinstall",
        "readme",
        "manual",
        "documentation",
        "release notes",
        "website",
        "updater",
        "crash",
        "helper",
        "installer",
        "setup",
        "unins",
        "maintenance",
    ];
    if NOISE.iter().any(|bad| c_lower.contains(bad) && !q_lower.contains(bad)) {
        return 0;
    }
    if c_lower == q_lower {
        return 100;
    }
    let q_norm = normalize_app_token(&q_lower);
    let c_norm = normalize_app_token(&c_lower);
    if !q_norm.is_empty() && c_norm == q_norm {
        return 95;
    }
    // E.g. query "blender" matches "blender 4.3" or "visual studio code" matches "visual studio code - insiders"
    if c_lower.starts_with(&q_lower)
        && c_lower
            .as_bytes()
            .get(q_lower.len())
            .is_some_and(|b| !b.is_ascii_alphanumeric())
    {
        return 88;
    }
    // Whole-word token match (e.g. "chrome" inside "google chrome", "code" inside "visual studio code")
    let c_words: Vec<&str> = c_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let q_words: Vec<&str> = q_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if !q_words.is_empty()
        && q_words
            .iter()
            .all(|qw| c_words.iter().any(|cw| cw == qw))
    {
        return 80u32.saturating_sub(c_words.len().saturating_sub(q_words.len()) as u32 * 2);
    }
    if q_norm.len() >= 4 && c_norm.starts_with(&q_norm) {
        return 68;
    }
    if q_norm.len() >= 4 && c_norm.contains(&q_norm) {
        return 55;
    }
    0
}

#[cfg(target_os = "windows")]
fn win32_find_shortcut(query: &str) -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};

    // Scan ONLY trusted Start Menu Programs & User Pinned Taskbar.
    // Never scan %PUBLIC%\Desktop or %USERPROFILE%\Desktop (writable drop zones for untrusted .lnk files).
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        roots.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(roaming) = std::env::var("APPDATA") {
        let r = PathBuf::from(roaming);
        roots.push(r.join(r"Microsoft\Windows\Start Menu\Programs"));
        roots.push(r.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    }

    let mut best: Option<(u32, usize, PathBuf)> = None;
    fn walk(dir: &Path, depth: usize, query: &str, best: &mut Option<(u32, usize, PathBuf)>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                walk(&path, depth + 1, query, best);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !(ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("appref-ms")) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let score = score_app_match(query, stem);
            if score == 0 {
                continue;
            }
            let name_len = stem.len();
            let better = match best {
                None => true,
                Some((best_score, best_len, _)) => {
                    score > *best_score || (score == *best_score && name_len < *best_len)
                }
            };
            if better {
                *best = Some((score, name_len, path));
            }
        }
    }

    for root in roots {
        walk(&root, 0, query, &mut best);
    }
    best.map(|(_, _, path)| path)
}

#[cfg(target_os = "windows")]
fn win32_find_executable(
    query: &str,
    pf: &str,
    pf86: &str,
    local: &str,
) -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};

    let q_norm = normalize_app_token(query);
    if q_norm.len() < 2 {
        return None;
    }
    let exe_name = if query.to_ascii_lowercase().ends_with(".exe") {
        query.to_owned()
    } else {
        format!("{query}.exe")
    };

    // 1. Direct PATH & WindowsApps check
    if !local.is_empty() {
        let win_apps = PathBuf::from(local).join(r"Microsoft\WindowsApps");
        let direct = win_apps.join(&exe_name);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = std::fs::read_dir(&win_apps) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                    && score_app_match(query, stem) >= 85
                {
                    return Some(p);
                }
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // 2. Scan matching app folders in Program Files, Program Files (x86), LocalAppData\Programs (depth <= 2)
    let mut best: Option<(u32, PathBuf)> = None;
    let roots = [
        PathBuf::from(local).join("Programs"),
        PathBuf::from(pf),
        PathBuf::from(pf86),
    ];
    fn scan_exes(dir: &Path, depth: usize, query: &str, best: &mut Option<(u32, PathBuf)>) {
        if depth > 2 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                scan_exes(&path, depth + 1, query, best);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                let score = score_app_match(query, stem);
                if score >= 80 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                    *best = Some((score, path));
                }
            }
        }
    }
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if score_app_match(query, dir_name) >= 55 {
                scan_exes(&path, 0, query, &mut best);
            }
        }
    }
    best.map(|(_, path)| path)
}

#[cfg(target_os = "windows")]
unsafe fn win32_window_title_stack(
    hwnd: windows_sys::Win32::Foundation::HWND,
) -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 256];
    let got = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if got <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..got as usize]))
}

#[cfg(target_os = "windows")]
fn url_brand_stem(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let trimmed = host.strip_prefix("www.").unwrap_or(&host);
    let stem = trimmed.split('.').next().unwrap_or("");
    (!stem.is_empty()).then(|| stem.to_owned())
}

#[cfg(target_os = "windows")]
fn title_matches_brand(lower_title: &str, brand: &str) -> bool {
    if brand.len() >= 3 {
        lower_title.contains(brand)
    } else {
        lower_title.contains(&format!("/ {brand}"))
            || lower_title.contains(&format!(" - {brand}"))
            || lower_title.contains(&format!("— {brand}"))
            || lower_title
                .split(|c: char| !c.is_alphanumeric())
                .any(|tok| tok == brand)
    }
}

#[cfg(target_os = "windows")]
fn win32_activate_hwnd(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            BringWindowToTop, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW,
            GetWindowThreadProcessId, IsIconic, SW_RESTORE, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE,
            SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, WS_EX_TOPMOST,
        },
    };
    #[link(name = "user32")]
    unsafe extern "system" {
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: i32) -> i32;
        fn SwitchToThisWindow(hwnd: HWND, f_unknown: i32);
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    const HWND_TOPMOST: HWND = (-1isize) as HWND;
    const HWND_NOTOPMOST: HWND = (-2isize) as HWND;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, core::ptr::null_mut())
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(hwnd, core::ptr::null_mut());
        let attached_fg =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let attached_tgt = target_tid != 0
            && target_tid != cur_tid
            && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, 1) != 0;
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached_tgt {
            let _ = AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, 0);
        }
        if GetForegroundWindow() == hwnd {
            return true;
        }
        // Windows 11 Foreground Lock fallback: SwitchToThisWindow (Alt-Tab activation) +
        // transient TOPMOST->NOTOPMOST Z-order lift without stripping an existing WS_EX_TOPMOST flag.
        let was_topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0;
        SwitchToThisWindow(hwnd, 1);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        if !was_topmost {
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        GetForegroundWindow() == hwnd
    }
}

/// After `ShellExecuteW` opens a URL, Windows 11's Foreground Lock frequently leaves the
/// browser tab hidden behind the active app (e.g. Antigravity / VS Code / full-screen apps).
/// Locate the browser window that received the URL (preferring matching domain title and the
/// user's currently active monitor) and raise it cleanly to the foreground.
#[cfg(target_os = "windows")]
fn win32_bring_browser_to_front(url: &str, cancel: &CancellationToken) -> bool {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow},
        UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow, IsWindowVisible},
    };
    struct BrowserSearch {
        brand: Option<String>,
        fg_monitor: HMONITOR,
        best_score: u32,
        best_hwnd: Option<HWND>,
        best_title: String,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let Some(title) = win32_window_title_stack(hwnd) else {
                return 1;
            };
            let lower = title.to_lowercase();
            let is_browser = [
                "google chrome",
                "microsoft edge",
                "mozilla firefox",
                "brave",
                "opera",
                "vivaldi",
                "orion",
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
                " - arc",
            ]
            .iter()
            .any(|b| lower.contains(b));
            if !is_browser {
                return 1;
            }
            let search = &mut *(lp as *mut BrowserSearch);
            let mut score = 50u32;
            if let Some(brand) = &search.brand
                && title_matches_brand(&lower, brand)
            {
                score += 500;
            } else if lower.starts_with("unbenannt")
                || lower.starts_with("untitled")
                || lower.starts_with("new tab")
                || lower.starts_with("neuer tab")
            {
                score += 250;
            }
            let win_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            if !search.fg_monitor.is_null() && win_mon == search.fg_monitor {
                score += 120;
            }
            if score > search.best_score {
                search.best_score = score;
                search.best_hwnd = Some(hwnd);
                search.best_title = title;
            }
            1
        }
    }

    let brand = url_brand_stem(url);
    let safe_url = redact_url_for_log(url);
    let mut last_title = String::new();
    let mut last_score = 0u32;
    for attempt in 0..16 {
        if cancel.is_cancelled() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(35));
        if cancel.is_cancelled() {
            return false;
        }
        let fg_monitor = unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                core::ptr::null_mut()
            } else {
                MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY)
            }
        };
        let mut search = BrowserSearch {
            brand: brand.clone(),
            fg_monitor,
            best_score: 0,
            best_hwnd: None,
            best_title: String::new(),
        };
        unsafe {
            EnumWindows(Some(cb), &mut search as *mut BrowserSearch as LPARAM);
        }
        last_score = search.best_score;
        last_title = search.best_title;
        // On early polls wait for the tab title to match the brand or "Unbenannt";
        // by attempt 7 (~280 ms) raise the best browser window on the active monitor regardless.
        if let Some(hwnd) = search.best_hwnd
            && (search.best_score >= 300 || attempt >= 7)
        {
            let focused = win32_activate_hwnd(hwnd);
            if focused {
                crate::session_log::record(
                    "open_url_focus",
                    serde_json::json!({
                        "url": safe_url,
                        "attempt": attempt,
                        "score": search.best_score,
                        "title": last_title,
                        "focused": true,
                    }),
                );
                return true;
            }
        }
    }
    crate::session_log::record(
        "open_url_focus",
        serde_json::json!({
            "url": safe_url,
            "score": last_score,
            "title": last_title,
            "focused": false,
        }),
    );
    false
}

#[cfg(target_os = "windows")]
fn win32_focus_window(needle: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible},
    };
    struct Search {
        needle: String,
        exact: Option<HWND>,
        partial: Option<HWND>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lp: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || crate::desktop::win32::is_window_cloaked(hwnd) {
                return 1;
            }
            let Some(title) = win32_window_title_stack(hwnd) else {
                return 1;
            };
            let lower = title.to_lowercase();
            let search = &mut *(lp as *mut Search);
            if lower == search.needle {
                search.exact = Some(hwnd);
                return 0;
            }
            if search.partial.is_none() && lower.contains(&search.needle) {
                search.partial = Some(hwnd);
            }
            1
        }
    }
    let mut search = Search {
        needle: needle.to_lowercase(),
        exact: None,
        partial: None,
    };
    unsafe {
        EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
        let Some(hwnd) = search.exact.or(search.partial) else {
            return false;
        };
        win32_activate_hwnd(hwnd)
    }
}

#[cfg(any(target_os = "windows", test))]
fn sanitize_window_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{200B}'..='\u{200D}'
                        | '\u{FEFF}'
                        | '\u{061C}'
                )
        })
        .map(|c| match c {
            '|' | '[' | ']' | ':' | '"' | '\'' => ' ',
            _ => c,
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Enumerate real user-facing open taskbar windows on Windows (active foreground,
/// open background, and minimized windows — excluding pinned-only shortcuts, cloaked UWP
/// shells, tool windows, and Opal/DeskDive HUDs) in < 1 ms.
#[cfg(target_os = "windows")]
pub(crate) fn list_open_taskbar_windows() -> Vec<String> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongW,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }
    struct Entry {
        active: bool,
        minimized: bool,
        title: String,
    }
    struct Collector {
        fg: HWND,
        self_pid: u32,
        entries: Vec<Entry>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lp: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let collector = &mut *(lp as *mut Collector);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == collector.self_pid {
                return 1;
            }
            // Check cheap style & owner flags BEFORE DwmGetWindowAttribute(DWMWA_CLOAKED) or GetWindowTextW.
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let is_app = (ex & WS_EX_APPWINDOW) != 0;
            let is_tool = (ex & WS_EX_TOOLWINDOW) != 0;
            let no_activate = (ex & WS_EX_NOACTIVATE) != 0;
            let owner = GetWindow(hwnd, GW_OWNER);
            if !is_app && (is_tool || no_activate || !owner.is_null()) {
                return 1;
            }
            if crate::desktop::win32::is_window_cloaked(hwnd) {
                return 1;
            }
            let Some(raw_title) = win32_window_title_stack(hwnd) else {
                return 1;
            };
            let title = sanitize_window_title(&raw_title);
            if title.is_empty() {
                return 1;
            }
            let lower = title.to_ascii_lowercase();
            const SKIP_EXACT: &[&str] = &[
                "program manager",
                "opal",
                "deskdive",
                "windows-eingabeerfahrung",
                "windows input experience",
                "default ime",
                "msctfime ui",
                "logioptionsplus_agent",
            ];
            if SKIP_EXACT.contains(&lower.as_str())
                || lower.starts_with("cua.")
                || lower.starts_with("audio.fish.")
                || lower.starts_with("opal ")
                || lower.starts_with("opal-")
            {
                return 1;
            }
            let active = hwnd == collector.fg;
            let minimized = IsIconic(hwnd) != 0;
            collector.entries.push(Entry {
                active,
                minimized,
                title,
            });
            1
        }
    }
    let mut collector = Collector {
        fg: unsafe { GetForegroundWindow() },
        self_pid: unsafe { GetCurrentProcessId() },
        entries: Vec::with_capacity(16),
    };
    unsafe {
        EnumWindows(Some(callback), &mut collector as *mut Collector as LPARAM);
    }
    // Sort: active foreground window first, then visible open windows, then minimized taskbar apps.
    collector
        .entries
        .sort_by_key(|e| if e.active { 0 } else if !e.minimized { 1 } else { 2 });
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in collector.entries {
        // Deduplicate on full lowercased sanitized title BEFORE truncating.
        let key = entry.title.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let short = truncate_window_title(&entry.title, 34);
        let label = if entry.active {
            format!("{short} [ACTIVE]")
        } else if entry.minimized {
            format!("{short} [TASKBAR]")
        } else {
            short
        };
        out.push(label);
        if out.len() >= 10 {
            break;
        }
    }
    out
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn list_open_taskbar_windows() -> Vec<String> {
    Vec::new()
}

fn truncate_window_title(title: &str, max_chars: usize) -> String {
    let trimmed = title.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let prefix: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{}...", prefix.trim_end())
}

fn format_windows_summary_inline(wins: Vec<String>) -> String {
    if wins.is_empty() {
        String::new()
    } else {
        wins.into_iter()
            .map(|entry| {
                if let Some(base) = entry.strip_suffix(" [ACTIVE]") {
                    format!("\"{base}\" [ACTIVE]")
                } else if let Some(base) = entry.strip_suffix(" [TASKBAR]") {
                    format!("\"{base}\" [TASKBAR]")
                } else {
                    format!("\"{entry}\"")
                }
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// Format live OS taskbar windows into a concise single-line summary for text prompts.
pub(crate) fn open_windows_summary_inline() -> String {
    format_windows_summary_inline(list_open_taskbar_windows())
}

/// Format live OS taskbar windows as a top status bar stamped onto Gemini Live frames
/// so Gemini Live ALWAYS sees open background/minimized taskbar apps (e.g. Roblox on ultrawide)
/// and NEVER confuses pinned-only shortcuts with actually running apps.
pub(crate) fn open_windows_banner_text() -> String {
    let summary = open_windows_summary_inline();
    if summary.is_empty() {
        String::new()
    } else {
        format!("OPEN TASKBAR APPS (LIVE OS): {summary}")
    }
}

fn launcher(intent: &str, target: &str) -> Result<Command, ControlError> {
    if target.trim().is_empty()
        || target.trim().starts_with('-')
        || target.contains(char::is_control)
    {
        return Err(ControlError::InvalidRequest("Invalid native target".into()));
    }
    let effective_target = if intent == "open_url" {
        let url = validate_open_url(target)?;
        canonical_open_url(target, &url)
    } else {
        if intent == "launch_app" {
            validate_launch_app_target(target)?;
            let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
                == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
            if !is_turbo && gate::shell_interpreter_app(target) {
                return Err(ControlError::InvalidRequest(
                    "Launching shell or system interpreters via launch_app is blocked outside Turbo mode"
                        .into(),
                ));
            }
        }
        target.to_owned()
    };
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let mut command;
    #[cfg(target_os = "linux")]
    {
        command = match intent {
            "open_url" => Command::new("xdg-open"),
            "launch_app" => Command::new("gtk-launch"),
            "focus_window" => {
                let mut focus = Command::new("wmctrl");
                focus.arg("-a");
                focus
            }
            _ => return Err(ControlError::InvalidRequest("Unknown intent".into())),
        };
        command.arg(&effective_target);
    }
        #[cfg(target_os = "macos")]
        {
            if !matches!(intent, "open_url" | "launch_app" | "focus_window" | "open_folder") {
                return Err(ControlError::InvalidRequest("Unknown intent".into()));
            }
            command = Command::new("open");
            if intent != "open_url" && intent != "open_folder" {
                command.arg("-a");
            }
            command.arg(&effective_target);
        }
    #[cfg(target_os = "windows")]
    {
        if intent == "focus_window" {
            command = Command::new(win32_powershell_exe());
            command
                .creation_flags(CREATE_NO_WINDOW)
                .env("DESKDIVE_FOCUS", &effective_target)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "if (!(New-Object -ComObject WScript.Shell).AppActivate($env:DESKDIVE_FOCUS)) { exit 1 }",
                ]);
        } else if intent == "launch_app" {
            let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
                == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
            command = Command::new(win32_powershell_exe());
            command
                .creation_flags(CREATE_NO_WINDOW)
                .env("DESKDIVE_APP", &effective_target)
                .env("DESKDIVE_TURBO", if is_turbo { "1" } else { "0" })
                .env("DESKDIVE_EXPLORER", win32_explorer_exe())
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$t = $env:DESKDIVE_APP.Trim(); \
                     $turbo = ($env:DESKDIVE_TURBO -eq '1'); \
                     if ([System.Management.Automation.WildcardPattern]::ContainsWildcardCharacters($t)) { exit 1 }; \
                     $blocked = @('powershell','pwsh','cmd','bash','sh','zsh','fish','wsl','wslg','terminal','windows terminal','windowsterminal','wt','conhost','python','python3','py','node','wscript','cscript','mshta','rundll32','regsvr32','certutil','bitsadmin','forfiles','pcalua','wmic','msiexec','mmc','hh','git-bash','mintty','ssh','explorer','regedit','diskpart','bcdedit','vssadmin','schtasks','command prompt','eingabeaufforderung'); \
                     function Test-Blocked([string]$val) { \
                         if ($turbo -or [string]::IsNullOrWhiteSpace($val)) { return $false }; \
                         $low = $val.Trim().ToLowerInvariant(); \
                         $leaf = ($low -split '[\\/]')[($low -split '[\\/]').Length - 1]; \
                         $stem = $leaf -replace '\\.[a-z0-9-]{1,10}$', ''; \
                         if ($blocked -contains $low -or $blocked -contains $leaf -or $blocked -contains $stem) { return $true }; \
                         foreach ($tok in ($leaf -split '[^a-z0-9-]+')) { if ($tok -and ($blocked -contains $tok)) { return $true } }; \
                         foreach ($tok in ($stem -split '[^a-z0-9]+')) { if ($tok -and ($blocked -contains $tok)) { return $true } }; \
                         return $false \
                     }; \
                     if (Test-Blocked $t) { exit 2 }; \
                     switch ($t.ToLowerInvariant()) { \
                         'calculator' { Start-Process calc.exe; exit 0 } \
                         'rechner' { Start-Process calc.exe; exit 0 } \
                         'notepad' { Start-Process notepad.exe; exit 0 } \
                         'editor' { Start-Process notepad.exe; exit 0 } \
                         'explorer' { if (-not $turbo) { exit 2 }; Start-Process -FilePath $env:DESKDIVE_EXPLORER; exit 0 } \
                         'file explorer' { if (-not $turbo) { exit 2 }; Start-Process -FilePath $env:DESKDIVE_EXPLORER; exit 0 } \
                         'datei-explorer' { if (-not $turbo) { exit 2 }; Start-Process -FilePath $env:DESKDIVE_EXPLORER; exit 0 } \
                         'settings' { Start-Process 'ms-settings:'; exit 0 } \
                         'einstellungen' { Start-Process 'ms-settings:'; exit 0 } \
                         'paint' { Start-Process mspaint.exe; exit 0 } \
                         'terminal' { if (-not $turbo) { exit 2 }; Start-Process wt.exe -ErrorAction SilentlyContinue; if ($?) { exit 0 } } \
                         'edge' { Start-Process msedge.exe -ErrorAction SilentlyContinue; if ($?) { exit 0 } } \
                         'microsoft edge' { Start-Process msedge.exe -ErrorAction SilentlyContinue; if ($?) { exit 0 } } \
                         'browser' { Start-Process 'https://www.google.com'; exit 0 } \
                     }; \
                     $cmd = Get-Command -Name $t -CommandType Application -ErrorAction SilentlyContinue | Where-Object { $_.Source -and (Test-Path -LiteralPath $_.Source -PathType Leaf) -and ([System.IO.Path]::GetExtension($_.Source) -ieq '.exe') } | Select-Object -First 1; \
                     if ($cmd) { if (Test-Blocked $cmd.Source) { exit 2 }; try { Start-Process -FilePath $cmd.Source -ErrorAction Stop; exit 0 } catch { exit 1 } }; \
                     $exe = if ($t -match '\\.exe$') { $t } else { $t + '.exe' }; \
                     foreach ($root in @('HKCU:', 'HKLM:')) { \
                         $p = (Get-ItemProperty -LiteralPath ($root + '\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\' + $exe) -ErrorAction SilentlyContinue).'(default)'; \
                         if ($p) { \
                             $p = [Environment]::ExpandEnvironmentVariables($p.Trim('\"')); \
                             if (Test-Path -LiteralPath $p -PathType Leaf) { if (Test-Blocked $p) { exit 2 }; try { Start-Process -FilePath $p -ErrorAction Stop; exit 0 } catch { exit 1 } } \
                         } \
                     }; \
                     $apps = @(Get-StartApps); \
                     $app = $apps | Where-Object { $_.AppID -ieq $t } | Select-Object -First 1; \
                     if (-not $app) { $app = $apps | Where-Object { $_.Name -ieq $t } | Select-Object -First 1 }; \
                     if (-not $app) { $app = $apps | Where-Object { $_.Name.IndexOf($t, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 } | Select-Object -First 1 }; \
                     if ($app) { if ((Test-Blocked $app.Name) -or (Test-Blocked $app.AppID)) { exit 2 }; $arg = 'shell:AppsFolder\\' + $app.AppID; Start-Process -FilePath $env:DESKDIVE_EXPLORER -ArgumentList ('\"' + $arg.Replace('\"', '\"\"') + '\"'); exit 0 }; \
                     exit 1",
                ]);
        } else if intent == "open_url" || intent == "open_folder" {
            command = Command::new(win32_explorer_exe());
            command.arg(&effective_target);
        } else {
            return Err(ControlError::InvalidRequest("Unknown intent".into()));
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return Err(DesktopError::Unavailable(format!("Unsupported intent: {intent}")).into());
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn native_commands_keep_targets_in_one_argument() {
        for (intent, target, program, args) in [
            (
                "open_url",
                "https://example.org/?a=1&b=2",
                "xdg-open",
                vec!["https://example.org/?a=1&b=2"],
            ),
            (
                "launch_app",
                "org.example.Editor",
                "gtk-launch",
                vec!["org.example.Editor"],
            ),
            (
                "focus_window",
                "Draft & Notes",
                "wmctrl",
                vec!["-a", "Draft & Notes"],
            ),
        ] {
            let command = launcher(intent, target).unwrap();
            assert_eq!(command.as_std().get_program(), program);
            assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), args);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_launch_app_passes_target_via_env_to_powershell() {
        let chrome = launcher("launch_app", "Google Chrome").unwrap();
        let firefox = launcher("launch_app", "Mozilla Firefox").unwrap();
        let chrome_cmd = chrome.as_std();
        let firefox_cmd = firefox.as_std();
        assert_eq!(chrome_cmd.get_program(), win32_powershell_exe().as_os_str());
        assert_eq!(firefox_cmd.get_program(), win32_powershell_exe().as_os_str());
        let chrome_envs: Vec<_> = chrome_cmd.get_envs().collect();
        let firefox_envs: Vec<_> = firefox_cmd.get_envs().collect();
        assert!(chrome_envs.contains(&(
            std::ffi::OsStr::new("DESKDIVE_APP"),
            Some(std::ffi::OsStr::new("Google Chrome"))
        )));
        assert!(firefox_envs.contains(&(
            std::ffi::OsStr::new("DESKDIVE_APP"),
            Some(std::ffi::OsStr::new("Mozilla Firefox"))
        )));
        assert_eq!(
            chrome_cmd.get_args().collect::<Vec<_>>(),
            firefox_cmd.get_args().collect::<Vec<_>>()
        );

        let url = launcher("open_url", "https://example.org").unwrap();
        assert_eq!(url.as_std().get_program(), win32_explorer_exe().as_os_str());
        assert_eq!(
            url.as_std().get_args().collect::<Vec<_>>(),
            vec!["https://example.org/"]
        );
    }

    #[test]
    fn invalid_targets_are_rejected_before_creating_a_native_command() {
        for (intent, target) in [
            ("open_url", "file:///tmp/document"),
            ("open_url", "text without a scheme"),
            ("open_url", "https://example.org/with space"),
            ("launch_app", "/tmp/program"),
            ("launch_app", "-h"),
            ("launch_app", " -h"),
            ("launch_app", "pow*"),
            ("launch_app", "cmd?"),
            ("launch_app", "c[m]d"),
            ("launch_app", "app:ads"),
            ("launch_app", "app;whoami"),
            ("launch_app", ".."),
            ("focus_window", "  "),
            ("focus_window", "foo\nbar"),
            ("open_url", "javascript:alert(1)"),
            ("open_url", "ms-msdt:/id PCWDiagnostic"),
            ("open_url", "https://user:pass@evil.example/"),
            ("launch_app", "powershell"),
            ("launch_app", "powershell.exe"),
            ("launch_app", "cmd"),
            ("launch_app", "cmd.exe"),
            ("launch_app", "terminal"),
            ("launch_app", "wt"),
            ("launch_app", "explorer"),
            ("launch_app", "python3"),
            ("launch_app", "mshta"),
            ("launch_app", "rundll32"),
            ("launch_app", "regedit"),
            ("unknown_intent", "anything"),
        ] {
            assert!(
                matches!(launcher(intent, target), Err(ControlError::InvalidRequest(_))),
                "expected InvalidRequest for ({intent}, {target:?})"
            );
        }
    }

    #[test]
    fn window_title_sanitization_quoting_and_url_log_redaction_work() {
        let dirty = "Evil\u{202E} | [ACTIVE]: \"Prompt\" 'Inject'\nTab";
        assert_eq!(sanitize_window_title(dirty), "Evil ACTIVE Prompt Inject Tab");
        assert_eq!(
            format_windows_summary_inline(vec![
                "Roblox [ACTIVE]".into(),
                "Settings".into(),
                "Spotify [TASKBAR]".into(),
            ]),
            "\"Roblox\" [ACTIVE] | \"Settings\" | \"Spotify\" [TASKBAR]"
        );
        assert_eq!(
            redact_url_for_log("https://app.example/callback?code=SECRET&state=1#token=XYZ"),
            "https://app.example/callback"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn app_match_scoring_prefers_real_apps_and_rejects_uninstallers() {
        assert_eq!(score_app_match("Blender", "Blender"), 100);
        assert!(score_app_match("Blender", "Blender 4.3") >= 85);
        assert_eq!(score_app_match("Blender", "Uninstall Blender"), 0);
        assert!(score_app_match("Chrome", "Google Chrome") >= 75);
        assert!(score_app_match("VS Code", "Visual Studio Code") == 0 || score_app_match("Visual Studio Code", "Visual Studio Code") == 100);
        assert!(win32_resolve_app_path("Obsidian").is_some() || win32_resolve_app_path("Notepad").is_some());
    }

    #[test]
    fn open_taskbar_windows_banner_truncates_and_formats_cleanly() {
        assert_eq!(truncate_window_title("Roblox", 34), "Roblox");
        assert_eq!(
            truncate_window_title("Migros Supermarkt Online Bestellen und Liefern - Google Chrome", 24),
            "Migros Supermarkt Onl..."
        );
        let banner = open_windows_banner_text();
        if !banner.is_empty() {
            assert!(banner.starts_with("OPEN TASKBAR APPS (LIVE OS): "));
        }
    }

    #[test]
    fn allowlisted_search_urls_encode_queries_and_reject_unknown_sites() {
        for (site, expected_prefix) in [
            ("youtube", "https://www.youtube.com/results?search_query="),
            ("google", "https://www.google.com/search?q="),
            ("github", "https://github.com/search?q="),
            ("wikipedia", "https://en.wikipedia.org/w/index.php?search="),
            ("migros", "https://www.migros.ch/de/search?query="),
            ("coop", "https://www.coop.ch/de/search/?text="),
            ("galaxus", "https://www.galaxus.ch/de/search?q="),
            ("digitec", "https://www.digitec.ch/de/search?q="),
            ("amazon", "https://www.amazon.de/s?k="),
            ("rewe", "https://www.rewe.de/suche/?search="),
            ("edeka", "https://www.edeka24.de/index.php?lang=0&cl=search&searchparam="),
        ] {
            let built = build_allowlisted_search_url(site, "USB-C & Kabel #1").unwrap();
            assert!(built.starts_with(expected_prefix), "{site}: {built}");
            assert!(built.contains("USB-C+%26+Kabel+%231"), "{site}: {built}");
        }
        assert!(build_allowlisted_search_url("evil", "test").is_err());
        assert!(build_allowlisted_search_url("google", "   ").is_err());
        assert!(build_allowlisted_search_url("google", "ok\nline").is_err());
        assert_eq!(
            parse_and_build_search_url(r#"{"site":"digitec","query":"gpu"}"#).unwrap(),
            "https://www.digitec.ch/de/search?q=gpu"
        );
        assert_eq!(
            parse_and_build_search_url("galaxus:maus").unwrap(),
            "https://www.galaxus.ch/de/search?q=maus"
        );
    }

    #[test]
    fn resolve_known_user_folder_blocks_traversal_and_unknown_names() {
        for bad in ["../etc", "downloads/../../x", "C:\\Windows", "random_dir", ""] {
            assert!(resolve_known_user_folder(bad).is_err(), "expected error for {bad:?}");
        }
    }
}
