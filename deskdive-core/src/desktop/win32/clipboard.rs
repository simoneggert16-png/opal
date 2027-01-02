//! Direct Win32 clipboard writer for `CF_UNICODETEXT` and `CF_HDROP` with retry
//! handling and strict file-path validation before touching the clipboard.

use std::{
    ffi::c_void,
    io,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
};

use crate::desktop::DesktopError;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const CLIPBOARD_OPEN_RETRIES: usize = 8;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(10);

pub(crate) const MAX_TEXT_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_DROP_FILES: usize = 32;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, DesktopError> {
        let mut last_err = io::Error::other("OpenClipboard failed");
        for attempt in 0..CLIPBOARD_OPEN_RETRIES {
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Ok(Self);
            }
            last_err = io::Error::last_os_error();
            if attempt + 1 < CLIPBOARD_OPEN_RETRIES {
                std::thread::sleep(CLIPBOARD_RETRY_DELAY);
            }
        }
        Err(DesktopError::Backend(format!(
            "OpenClipboard failed after {CLIPBOARD_OPEN_RETRIES} retries: {last_err}"
        )))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// Strips a Windows `\\?\` extended-length prefix (leaving `\\?\UNC\` intact)
/// so Explorer and Chromium `CF_HDROP` consumers recognize local drive paths.
pub(crate) fn strip_verbatim_prefix(path: &str) -> &str {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with(r"UNC\") => rest,
        _ => path,
    }
}

/// Encodes UTF-8 text as NUL-terminated UTF-16LE bytes capped at 1 MiB.
pub(crate) fn encode_utf16_nul(text: &str) -> Result<Vec<u8>, DesktopError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(DesktopError::InvalidInput(format!(
            "clipboard text exceeds {MAX_TEXT_BYTES} byte limit"
        )));
    }
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// Encodes local file paths into a Win32 `DROPFILES` + double-NUL UTF-16LE payload.
pub(crate) fn encode_dropfiles_utf16(paths: &[String]) -> Result<Vec<u8>, DesktopError> {
    if paths.is_empty() {
        return Err(DesktopError::InvalidInput(
            "clipboard file list must not be empty".into(),
        ));
    }
    if paths.len() > MAX_DROP_FILES {
        return Err(DesktopError::InvalidInput(format!(
            "clipboard file list exceeds {MAX_DROP_FILES} file limit"
        )));
    }
    // DROPFILES header: pFiles=20, pt=(0,0), fNC=0, fWide=1 (20 bytes total).
    let mut out = Vec::with_capacity(20 + paths.len() * 64 + 2);
    out.extend_from_slice(&20u32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    for raw in paths {
        let clean = strip_verbatim_prefix(raw);
        if clean.is_empty() || clean.contains('\0') {
            return Err(DesktopError::InvalidInput("invalid clipboard file path".into()));
        }
        for unit in clean.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// Blocks copying secrets, credentials, key stores, browser auth databases, or
/// DeskDive configuration directories onto the clipboard.
pub(crate) fn is_sensitive_path(path: &Path) -> bool {
    let lower_full = path.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
    if lower_full.contains("/config/deskdive") || lower_full.contains("/.config/deskdive") {
        return true;
    }
    let components: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(os) => Some(os.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    for pair in components.windows(2) {
        if (pair[0] == "config" || pair[0] == ".config") && pair[1] == "deskdive" {
            return true;
        }
    }
    for comp in &components {
        if matches!(comp.as_str(), ".ssh" | ".gnupg" | ".env" | "id_rsa" | "id_ed25519")
            || comp.starts_with(".env.")
        {
            return true;
        }
    }
    if let Some(name) = components.last() {
        if matches!(name.as_str(), "token.json" | "login data" | "cookies")
            || name.contains("credentials")
            || name.ends_with(".pem")
            || name.ends_with(".pfx")
        {
            return true;
        }
    }
    false
}

/// Validates every requested `CF_HDROP` path before opening the clipboard.
pub(crate) fn validate_drop_paths(paths: &[String]) -> Result<Vec<PathBuf>, DesktopError> {
    if paths.is_empty() {
        return Err(DesktopError::InvalidInput(
            "clipboard file list must not be empty".into(),
        ));
    }
    if paths.len() > MAX_DROP_FILES {
        return Err(DesktopError::InvalidInput(format!(
            "clipboard file list exceeds {MAX_DROP_FILES} file limit"
        )));
    }
    let mut validated = Vec::with_capacity(paths.len());
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(DesktopError::InvalidInput("invalid clipboard file path".into()));
        }
        let path = PathBuf::from(trimmed);
        if is_sensitive_path(&path) {
            return Err(DesktopError::ProtectedContent(
                "refusing to copy sensitive file path to clipboard".into(),
            ));
        }
        let meta = std::fs::symlink_metadata(&path).map_err(|e| {
            DesktopError::InvalidInput(format!("clipboard file unavailable: {e}"))
        })?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || meta.file_type().is_symlink()
        {
            return Err(DesktopError::InvalidInput(
                "refusing to copy symlink or reparse point to clipboard".into(),
            ));
        }
        if !meta.is_file() {
            return Err(DesktopError::InvalidInput(
                "clipboard file copy only allows regular files".into(),
            ));
        }
        let canon = std::fs::canonicalize(&path).map_err(|e| {
            DesktopError::InvalidInput(format!("clipboard file canonicalize failed: {e}"))
        })?;
        if is_sensitive_path(&canon) {
            return Err(DesktopError::ProtectedContent(
                "refusing to copy sensitive file path to clipboard".into(),
            ));
        }
        validated.push(canon);
    }
    Ok(validated)
}

pub(crate) fn set_clipboard_bytes(format: u32, payload: &[u8]) -> Result<(), DesktopError> {
    if payload.is_empty() {
        return Err(DesktopError::InvalidInput("empty clipboard payload".into()));
    }
    let _guard = ClipboardGuard::open()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err(DesktopError::Backend(format!(
            "EmptyClipboard: {}",
            io::Error::last_os_error()
        )));
    }
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, payload.len()) };
    if hmem.is_null() {
        return Err(DesktopError::Backend(format!(
            "GlobalAlloc: {}",
            io::Error::last_os_error()
        )));
    }
    let locked = unsafe { GlobalLock(hmem) };
    if locked.is_null() {
        let err = io::Error::last_os_error();
        unsafe { GlobalFree(hmem) };
        return Err(DesktopError::Backend(format!("GlobalLock: {err}")));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(payload.as_ptr(), locked.cast::<u8>(), payload.len());
        GlobalUnlock(hmem);
    }
    let result = unsafe { SetClipboardData(format, hmem as *mut c_void) };
    if result.is_null() {
        let err = io::Error::last_os_error();
        // Ownership transfers to Windows only on success.
        unsafe { GlobalFree(hmem) };
        return Err(DesktopError::Backend(format!("SetClipboardData: {err}")));
    }
    Ok(())
}

pub(crate) fn write_unicode_text(text: &str) -> Result<(), DesktopError> {
    let payload = encode_utf16_nul(text)?;
    set_clipboard_bytes(CF_UNICODETEXT, &payload)
}

pub(crate) fn write_drop_files(paths: &[String]) -> Result<(), DesktopError> {
    let validated = validate_drop_paths(paths)?;
    let normalized: Vec<String> = validated
        .iter()
        .map(|p| strip_verbatim_prefix(&p.to_string_lossy()).to_owned())
        .collect();
    let payload = encode_dropfiles_utf16(&normalized)?;
    set_clipboard_bytes(CF_HDROP, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_utf16_nul_encodes_surrogates_and_caps_size() {
        let bytes = encode_utf16_nul("A🌊").unwrap();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        assert_eq!(units, vec![b'A' as u16, 0xD83C, 0xDF0A, 0]);
        let too_big = "a".repeat(MAX_TEXT_BYTES + 1);
        assert!(encode_utf16_nul(&too_big).is_err());
    }

    #[test]
    fn encode_dropfiles_writes_header_strips_verbatim_and_double_terminates() {
        let paths = vec![
            r"\\?\C:\Users\Alice\a.txt".to_owned(),
            r"C:\Temp\b.png".to_owned(),
        ];
        let payload = encode_dropfiles_utf16(&paths).unwrap();
        assert_eq!(u32::from_le_bytes(payload[0..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(payload[16..20].try_into().unwrap()), 1);
        let units: Vec<u16> = payload[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let expected: Vec<u16> = "C:\\Users\\Alice\\a.txt\0C:\\Temp\\b.png\0\0"
            .encode_utf16()
            .collect();
        assert_eq!(units, expected);

        assert!(encode_dropfiles_utf16(&[]).is_err());
        let too_many = vec![r"C:\a.txt".to_owned(); MAX_DROP_FILES + 1];
        assert!(encode_dropfiles_utf16(&too_many).is_err());
        assert!(encode_dropfiles_utf16(&["bad\0path".to_owned()]).is_err());
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\server\share\file"),
            r"\\?\UNC\server\share\file"
        );
    }

    #[test]
    fn sensitive_path_blocker_rejects_secrets_and_allows_normal_files() {
        for blocked in [
            r"C:\repo\.env",
            r"C:\repo\.env.local",
            r"C:\Users\Simon\.ssh\id_rsa",
            r"C:\Users\Simon\.ssh\id_ed25519",
            r"C:\Users\Simon\.gnupg\secring.gpg",
            r"C:\certs\client.pem",
            r"C:\certs\cert.pfx",
            r"C:\Users\Simon\my_credentials.txt",
            r"C:\Users\Simon\token.json",
            r"C:\Users\Simon\AppData\Local\Google\Chrome\User Data\Default\Login Data",
            r"C:\Users\Simon\AppData\Local\Google\Chrome\User Data\Default\Network\Cookies",
            r"C:\Users\Simon\.config\deskdive\env",
            r"C:\Users\Simon\config\deskdive\routing.toml",
        ] {
            assert!(is_sensitive_path(Path::new(blocked)), "expected blocked: {blocked}");
        }
        for allowed in [
            r"C:\Users\Simon\Downloads\photo.png",
            r"C:\Users\Simon\Documents\report.pdf",
            r"C:\repo\src\main.rs",
        ] {
            assert!(!is_sensitive_path(Path::new(allowed)), "expected allowed: {allowed}");
        }
    }

    #[test]
    fn validate_drop_paths_rejects_missing_dir_and_sensitive_files() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("hello.txt");
        std::fs::write(&good, b"hi").unwrap();
        let res = validate_drop_paths(&[good.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(res.len(), 1);

        let env_file = dir.path().join(".env");
        std::fs::write(&env_file, b"KEY=1").unwrap();
        assert!(matches!(
            validate_drop_paths(&[env_file.to_string_lossy().into_owned()]),
            Err(DesktopError::ProtectedContent(_))
        ));

        let missing = dir.path().join("nope.txt");
        assert!(validate_drop_paths(&[missing.to_string_lossy().into_owned()]).is_err());
        assert!(validate_drop_paths(&[dir.path().to_string_lossy().into_owned()]).is_err());
    }
}
