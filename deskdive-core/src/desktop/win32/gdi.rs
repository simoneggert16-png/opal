//! Win32 resources used by both screen capture and layered windows.

use std::io;
use std::ptr::null_mut;
use std::sync::Mutex;

use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

use super::{Rect, RgbaImage};

static CAPTURE_DIB: Mutex<Option<Dib>> = Mutex::new(None);

// Tokio workers can be reused for unrelated code. Never change the process
// DPI policy or leave a different awareness context on the calling thread.
pub(crate) struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    pub(crate) fn enter() -> io::Result<Self> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(previous))
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

pub(super) fn workspace_current_dpi() -> io::Result<Rect> {
    unsafe {
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if width <= 0 || height <= 0 {
            return Err(io::Error::other(
                "GetSystemMetrics(SM_CXVIRTUALSCREEN/SM_CYVIRTUALSCREEN)",
            ));
        }
        Ok(Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: width as u32,
            height: height as u32,
        })
    }
}

pub(crate) fn workspace() -> io::Result<Rect> {
    let _pixels = PhysicalPixels::enter()?;
    workspace_current_dpi()
}

/// The primary display, whose top-left corner is the virtual-desktop
/// origin. The Pill docks here rather than in the virtual-desktop union.
pub(crate) fn primary() -> io::Result<Rect> {
    let _pixels = PhysicalPixels::enter()?;
    unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0 || height <= 0 {
            return Err(io::Error::other(
                "GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)",
            ));
        }
        Ok(Rect {
            x: 0,
            y: 0,
            width: width as u32,
            height: height as u32,
        })
    }
}

struct ScreenDc(HDC);

impl ScreenDc {
    fn acquire() -> io::Result<Self> {
        let dc = unsafe { GetDC(null_mut()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(dc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        unsafe { ReleaseDC(null_mut(), self.0) };
    }
}

// A 32-bit top-down DIB has one tightly packed row per scanline.
pub(crate) struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
    len: usize,
}

// SAFETY: A memory DC (`CreateCompatibleDC(NULL)`) and DIB section are
// process-owned GDI objects (unlike window DCs from `GetDC` which are
// thread-affine). Cached access is serialized via `CAPTURE_DIB`.
unsafe impl Send for Dib {}

impl Dib {
    pub(crate) fn new(width: u32, height: u32) -> io::Result<Self> {
        let len = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|&len| len > 0 && len <= i32::MAX as u32)
            .ok_or_else(|| io::Error::other("Invalid DIB size"))?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut dib = Self {
                dc: null_mut(),
                bitmap: null_mut(),
                previous: null_mut(),
                bits: null_mut(),
                width,
                height,
                len: len as usize,
            };
            dib.dc = CreateCompatibleDC(null_mut());
            if dib.dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut bits = null_mut();
            dib.bitmap =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dib.bitmap.is_null() || bits.is_null() {
                return Err(io::Error::last_os_error());
            }
            dib.bits = bits.cast();
            let previous = SelectObject(dib.dc, dib.bitmap);
            if previous.is_null() || previous == (-1isize as HGDIOBJ) {
                return Err(io::Error::last_os_error());
            }
            dib.previous = previous;
            Ok(dib)
        }
    }

    /// Copy tiny-skia's premultiplied RGBA into GDI's premultiplied BGRA.
    pub(crate) fn upload(&mut self, rgba: &[u8]) -> io::Result<HDC> {
        if rgba.len() != self.len {
            return Err(io::Error::other("DIB dimensions do not match the surface"));
        }
        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, self.len);
            for (s, d) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
        }
        Ok(self.dc)
    }

    pub(crate) fn capture(bounds: Rect) -> io::Result<RgbaImage> {
        let _pixels = PhysicalPixels::enter()?;
        let screen = ScreenDc::acquire()?;
        let mut cache = CAPTURE_DIB.lock().unwrap_or_else(|e| e.into_inner());
        let needs_new = match cache.as_ref() {
            Some(dib) => dib.width != bounds.width || dib.height != bounds.height,
            None => true,
        };
        if needs_new {
            *cache = None;
            *cache = Some(Self::new(bounds.width, bounds.height)?);
        }
        let dib = cache.as_ref().expect("capture DIB initialized");
        let data = unsafe {
            if BitBlt(
                dib.dc,
                0,
                0,
                bounds.width as i32,
                bounds.height as i32,
                screen.0,
                bounds.x,
                bounds.y,
                SRCCOPY | CAPTUREBLT,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if GdiFlush() == 0 {
                return Err(io::Error::other("GdiFlush failed"));
            }
            // GdiFlush guarantees the blit is complete before CPU access.
            // Fuse BGRA -> RGBA swizzle with opaque alpha in a single pass.
            let src = std::slice::from_raw_parts(dib.bits, dib.len);
            let mut data: Vec<u8> = Vec::with_capacity(dib.len);
            let dst = data.spare_capacity_mut();
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                d[0].write(s[2]);
                d[1].write(s[1]);
                d[2].write(s[0]);
                d[3].write(255);
            }
            data.set_len(dib.len);
            data
        };
        drop(cache);
        RgbaImage::from_raw(bounds.width, bounds.height, data)
            .ok_or_else(|| io::Error::other("Invalid DIB dimensions"))
    }
}

/// Computes `xxh3` tile digests straight over packed BGRA pixels with zero RGBA swizzle
/// or full-frame copy.
pub(crate) fn tile_hashes_from_bgra(width: u32, height: u32, bgra: &[u8], tile_px: u32) -> Vec<u64> {
    let tile = tile_px.clamp(8, 512) as usize;
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || bgra.len() < w.saturating_mul(h).saturating_mul(4) {
        return Vec::new();
    }
    let stride = w * 4;
    let tiles_x = w.div_ceil(tile);
    let tiles_y = h.div_ceil(tile);
    let mut hashes = Vec::with_capacity(tiles_x * tiles_y);
    for ty in 0..tiles_y {
        let y0 = ty * tile;
        let y1 = (y0 + tile).min(h);
        for tx in 0..tiles_x {
            let x0 = tx * tile;
            let x1 = (x0 + tile).min(w);
            let row_start = x0 * 4;
            let row_end = x1 * 4;
            let mut hasher = xxhash_rust::xxh3::Xxh3::new();
            for y in y0..y1 {
                let base = y * stride;
                hasher.update(&bgra[base + row_start..base + row_end]);
            }
            hashes.push(hasher.digest());
        }
    }
    hashes
}

/// Fraction of tiles whose digest changed between two snapshots.
#[allow(dead_code)]
pub(crate) fn tile_change_fraction(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    if a.len() != b.len() {
        return 1.0;
    }
    let changed = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
    changed as f64 / a.len() as f64
}

/// Captures `bounds` (optionally intersected with `roi`) and hashes BGRA tiles in place.
pub(crate) fn capture_tile_hashes(
    bounds: Rect,
    roi: Option<Rect>,
    tile_px: u32,
) -> io::Result<Vec<u64>> {
    let region = match roi {
        Some(r) => bounds
            .intersection(r)
            .ok_or_else(|| io::Error::other("tile hash ROI does not intersect bounds"))?,
        None => bounds,
    };
    let _pixels = PhysicalPixels::enter()?;
    let screen = ScreenDc::acquire()?;
    let mut cache = CAPTURE_DIB.lock().unwrap_or_else(|e| e.into_inner());
    let needs_new = match cache.as_ref() {
        Some(dib) => dib.width != region.width || dib.height != region.height,
        None => true,
    };
    if needs_new {
        *cache = None;
        *cache = Some(Dib::new(region.width, region.height)?);
    }
    let dib = cache.as_ref().expect("capture DIB initialized");
    unsafe {
        if BitBlt(
            dib.dc,
            0,
            0,
            region.width as i32,
            region.height as i32,
            screen.0,
            region.x,
            region.y,
            SRCCOPY | CAPTUREBLT,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if GdiFlush() == 0 {
            return Err(io::Error::other("GdiFlush failed"));
        }
        let src = std::slice::from_raw_parts(dib.bits, dib.len);
        Ok(tile_hashes_from_bgra(region.width, region.height, src, tile_px))
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_hashes_detect_single_tile_change_over_bgra() {
        let (w, h) = (32u32, 32u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let base = tile_hashes_from_bgra(w, h, &buf, 16);
        assert_eq!(base.len(), 4);
        assert_eq!(tile_change_fraction(&base, &base), 0.0);

        // Mutate one pixel in the bottom-right tile (tile index 3).
        let idx = ((20 * w + 20) * 4) as usize;
        buf[idx] = 255;
        let next = tile_hashes_from_bgra(w, h, &buf, 16);
        assert_eq!(next.len(), 4);
        assert_eq!(base[0], next[0]);
        assert_eq!(base[1], next[1]);
        assert_eq!(base[2], next[2]);
        assert_ne!(base[3], next[3]);
        assert!((tile_change_fraction(&base, &next) - 0.25).abs() < f64::EPSILON);
        assert_eq!(tile_change_fraction(&base, &next[..2]), 1.0);
    }
}
