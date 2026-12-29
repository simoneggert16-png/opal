use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgb, RgbImage, RgbaImage, codecs::jpeg::JpegEncoder};
use serde_json::{Value, json};

use crate::{
    control::ResultMsg,
    desktop::{NormPoint, Observation},
    models::ModelError,
};

/// Fast zero-clone single-pass RGBA->RGB bilinear downscaler (~6-10 ms on 3440x1440 vs ~140 ms
/// for `Arc::unwrap_or_clone` + `DynamicImage::resize(Triangle)`).
pub(in crate::models) fn fast_downscale_rgb(frame: &RgbaImage, limit: u32) -> RgbImage {
    let sw = frame.width();
    let sh = frame.height();
    if sw == 0 || sh == 0 {
        return RgbImage::new(0, 0);
    }
    let (dw, dh) = scaled_dimensions(sw, sh, limit);
    let src = frame.as_raw();
    let mut dst = vec![0u8; (dw as usize) * (dh as usize) * 3];
    if dw == sw && dh == sh {
        for (px, out) in src.chunks_exact(4).zip(dst.chunks_exact_mut(3)) {
            out[0] = px[0];
            out[1] = px[1];
            out[2] = px[2];
        }
        return RgbImage::from_raw(dw, dh, dst).expect("matching rgb buffer");
    }
    let sw_us = sw as usize;
    let sh_us = sh as usize;
    let dw_us = dw as usize;
    let dh_us = dh as usize;
    // Fixed-point 16.16 sampling with 2x2 tap averaging for crisp text legibility at ~10x speed.
    let step_x = ((sw_us << 16) / dw_us).max(1);
    let step_y = ((sh_us << 16) / dh_us).max(1);
    let half_x = (step_x >> 2).min(1 << 16);
    let half_y = (step_y >> 2).min(1 << 16);

    let xs: Vec<(usize, usize)> = (0..dw_us)
        .map(|x| {
            let sx_c = x * step_x + (step_x >> 1);
            let x0 = ((sx_c.saturating_sub(half_x) >> 16).min(sw_us - 1)) * 4;
            let x1 = (((sx_c + half_x) >> 16).min(sw_us - 1)) * 4;
            (x0, x1)
        })
        .collect();

    let src_stride = sw_us * 4;
    let dst_stride = dw_us * 3;
    for (y, dst_row) in dst.chunks_exact_mut(dst_stride).enumerate() {
        let sy_c = y * step_y + (step_y >> 1);
        let y0 = (sy_c.saturating_sub(half_y) >> 16).min(sh_us - 1);
        let y1 = ((sy_c + half_y) >> 16).min(sh_us - 1);
        let row0 = &src[y0 * src_stride..(y0 + 1) * src_stride];
        let row1 = &src[y1 * src_stride..(y1 + 1) * src_stride];
        for (&(x0, x1), out) in xs.iter().zip(dst_row.chunks_exact_mut(3)) {
            out[0] = ((u16::from(row0[x0])
                + u16::from(row0[x1])
                + u16::from(row1[x0])
                + u16::from(row1[x1])
                + 2)
                >> 2) as u8;
            out[1] = ((u16::from(row0[x0 + 1])
                + u16::from(row0[x1 + 1])
                + u16::from(row1[x0 + 1])
                + u16::from(row1[x1 + 1])
                + 2)
                >> 2) as u8;
            out[2] = ((u16::from(row0[x0 + 2])
                + u16::from(row0[x1 + 2])
                + u16::from(row1[x0 + 2])
                + u16::from(row1[x1 + 2])
                + 2)
                >> 2) as u8;
        }
    }
    RgbImage::from_raw(dw, dh, dst).expect("matching rgb buffer")
}

/// Encode off the async executor, preserving aspect ratio without upscaling.
pub async fn jpeg(frame: Arc<RgbaImage>, limit: u32) -> Result<String, ModelError> {
    jpeg_with_cursor(frame, limit, None).await
}

/// Encode a crisp JPEG specifically for Gemini Live voice vision, optionally prepending a
/// solid dark OS status bar ABOVE the scaled screenshot (zero overlap with screen pixels!)
/// listing live open Windows taskbar apps so tiny ultrawide taskbar icons (e.g. Roblox)
/// are ALWAYS 100% legible without confusing pinned-only shortcuts for running apps.
pub async fn jpeg_for_live(
    frame: Arc<RgbaImage>,
    limit: u32,
    os_banner: Option<String>,
) -> Result<String, ModelError> {
    tokio::task::spawn_blocking(move || {
        if frame.width() == 0 || frame.height() == 0 {
            return Err(ModelError::Protocol("Empty screen capture".into()));
        }
        let rgb = fast_downscale_rgb(&frame, limit);
        let composed = match os_banner.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(banner) => prepend_os_banner(&rgb, banner),
            None => rgb,
        };
        let mut bytes = Vec::with_capacity(96 * 1024);
        JpegEncoder::new_with_quality(&mut bytes, 82)
            .encode_image(&composed)
            .map_err(|_| ModelError::Protocol("Cannot encode screen capture".into()))?;
        Ok(STANDARD.encode(bytes))
    })
    .await
    .map_err(|_| ModelError::Unavailable("Image encoder".into()))?
}

fn sanitize_banner_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            'ä' | 'Ä' => out.push_str("AE"),
            'ö' | 'Ö' => out.push_str("OE"),
            'ü' | 'Ü' => out.push_str("UE"),
            'ß' => out.push_str("SS"),
            '–' | '—' | '•' | '·' => out.push('-'),
            // Neutralize structural delimiters in untrusted window titles.
            '|' | '[' | ']' => out.push(' '),
            c if c.is_ascii_graphic() || c == ' ' => out.push(c.to_ascii_uppercase()),
            // Strip non-printable control characters and non-ASCII symbols.
            c if c.is_control() => {}
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sanitize_banner_ascii(text: &str) -> String {
    const PREFIX: &str = "OPEN TASKBAR APPS (LIVE OS):";
    let (header, body) = if let Some(rest) = text.strip_prefix(PREFIX) {
        (Some(PREFIX), rest)
    } else {
        (None, text)
    };
    let mut out = String::with_capacity(text.len() + 8);
    if let Some(h) = header {
        out.push_str(h);
        out.push(' ');
    }
    let mut first_item = true;
    for raw_item in body.split(" | ") {
        let trimmed = raw_item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (title_part, tag) = if let Some(t) = trimmed.strip_suffix("[ACTIVE]") {
            (t.trim(), Some("[ACTIVE]"))
        } else if let Some(t) = trimmed.strip_suffix("[TASKBAR]") {
            (t.trim(), Some("[TASKBAR]"))
        } else {
            (trimmed, None)
        };
        let clean_title = sanitize_banner_segment(title_part);
        if clean_title.is_empty() && tag.is_none() {
            continue;
        }
        if !first_item {
            out.push_str(" | ");
        }
        first_item = false;
        out.push_str(&clean_title);
        if let Some(tag) = tag {
            if !clean_title.is_empty() {
                out.push(' ');
            }
            out.push_str(tag);
        }
    }
    out
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '|' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        '/' => [0b00001, 0b00010, 0b00100, 0b00100, 0b01000, 0b10000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '\'' => [0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000],
        '"' => [0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}

/// Computes the exact downscaled dimensions matching `fast_downscale_rgb`.
fn scaled_dimensions(sw: u32, sh: u32, limit: u32) -> (u32, u32) {
    let max_dim = sw.max(sh);
    if max_dim > limit && limit > 0 {
        let scale = f64::from(limit) / f64::from(max_dim);
        (
            (f64::from(sw) * scale).round().max(1.0) as u32,
            (f64::from(sh) * scale).round().max(1.0) as u32,
        )
    } else {
        (sw, sh)
    }
}

/// Computes exact `(scaled_screen_h, prepended_banner_h)` of the image encoded by `jpeg_for_live`,
/// allowing `highlight_on_screen` to unmap Gemini Live's `[0..1000]` Y coordinates back to exact
/// physical monitor pixels with 0.0 px vertical banner-offset drift.
pub fn live_banner_metrics(
    frame_w: u32,
    frame_h: u32,
    limit: u32,
    os_banner: Option<&str>,
) -> (u32, u32) {
    if frame_w == 0 || frame_h == 0 {
        return (1, 0);
    }
    let (dw, dh) = scaled_dimensions(frame_w, frame_h, limit);
    let Some(banner) = os_banner.map(str::trim).filter(|s| !s.is_empty()) else {
        return (dh, 0);
    };
    let (lines, scale) = wrap_banner_lines(dw, banner);
    if lines.is_empty() {
        return (dh, 0);
    }
    let bar_h = compute_banner_bar_height(lines.len() as u32, scale);
    (dh, bar_h)
}

fn wrap_banner_lines(w: u32, banner: &str) -> (Vec<String>, u32) {
    let scale: u32 = if w >= 900 { 2 } else { 1 };
    let char_step = 6 * scale;
    let pad_x = 12 * scale / 2;
    let max_chars = ((w.saturating_sub(pad_x * 2)) / char_step.max(1)).max(16) as usize;
    let clean = sanitize_banner_ascii(banner);
    let mut lines: Vec<String> = Vec::with_capacity(2);
    let mut current = String::new();
    for word in clean.split_whitespace() {
        let sep = if current.is_empty() { 0 } else { 1 };
        if current.len() + sep + word.len() <= max_chars {
            if sep == 1 {
                current.push(' ');
            }
            current.push_str(word);
        } else {
            if !current.is_empty() {
                lines.push(current);
                if lines.len() >= 2 {
                    current = String::new();
                    break;
                }
                current = String::new();
            }
            if word.len() > max_chars {
                current.push_str(&word[..max_chars]);
            } else {
                current.push_str(word);
            }
        }
    }
    if !current.is_empty() && lines.len() < 2 {
        lines.push(current);
    }
    (lines, scale)
}

fn compute_banner_bar_height(line_count: u32, scale: u32) -> u32 {
    let line_h = 7 * scale;
    let line_gap = 4 * scale;
    let pad_y = 6 * scale;
    pad_y * 2 + line_count * line_h + line_count.saturating_sub(1) * line_gap + 2
}

fn prepend_os_banner(rgb: &RgbImage, banner: &str) -> RgbImage {
    let w = rgb.width();
    let h = rgb.height();
    let (lines, scale) = wrap_banner_lines(w, banner);
    if lines.is_empty() {
        return rgb.clone();
    }
    let char_step = 6 * scale;
    let pad_x = 12 * scale / 2;
    let line_h = 7 * scale;
    let line_gap = 4 * scale;
    let pad_y = 6 * scale;
    let bar_h = compute_banner_bar_height(lines.len() as u32, scale);

    let mut dst = vec![0u8; (w as usize) * ((h + bar_h) as usize) * 3];
    // Fill banner background dark slate (#0D1117) and 2px cyan bottom separator (#38BDF8)
    for y in 0..bar_h {
        let is_sep = y >= bar_h - 2;
        let (r, g, b) = if is_sep { (56u8, 189u8, 248u8) } else { (13u8, 17u8, 23u8) };
        let row_start = (y as usize) * (w as usize) * 3;
        for x in 0..(w as usize) {
            let i = row_start + x * 3;
            dst[i] = r;
            dst[i + 1] = g;
            dst[i + 2] = b;
        }
    }
    // Blit original downscaled screen right below the banner
    let screen_offset = (bar_h as usize) * (w as usize) * 3;
    dst[screen_offset..].copy_from_slice(rgb.as_raw());

    let mut out = RgbImage::from_raw(w, h + bar_h, dst).expect("matching composed buffer");
    let fg = Rgb([248, 250, 252]);
    let accent = Rgb([125, 211, 252]);
    for (li, line) in lines.iter().enumerate() {
        let base_y = pad_y + (li as u32) * (line_h + line_gap);
        let colon_pos = if li == 0 { line.find(':') } else { None };
        for (ci, ch) in line.chars().enumerate() {
            let x0 = pad_x + (ci as u32) * char_step;
            if x0 + 5 * scale >= w {
                break;
            }
            let color = if colon_pos.is_some_and(|cp| ci <= cp) { accent } else { fg };
            let glyph = glyph_5x7(ch);
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..5u32 {
                    if (bits >> (4 - col)) & 1 != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = x0 + col * scale + sx;
                                let py = base_y + (row as u32) * scale + sy;
                                if px < w && py < bar_h.saturating_sub(2) {
                                    out.put_pixel(px, py, color);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Encode a screenshot JPEG, optionally drawing a crisp high-contrast cursor crosshair
/// on the encoded copy so the vision brain can visually verify exact cursor placement.
pub async fn jpeg_with_cursor(
    frame: Arc<RgbaImage>,
    limit: u32,
    pointer: Option<NormPoint>,
) -> Result<String, ModelError> {
    tokio::task::spawn_blocking(move || {
        if frame.width() == 0 || frame.height() == 0 {
            return Err(ModelError::Protocol("Empty screen capture".into()));
        }
        let mut rgb = fast_downscale_rgb(&frame, limit);
        if let Some(p) = pointer
            && (0.0..=1.0).contains(&p.x)
            && (0.0..=1.0).contains(&p.y)
        {
            draw_cursor_crosshair(&mut rgb, p);
        }
        let mut bytes = Vec::with_capacity(64 * 1024);
        JpegEncoder::new_with_quality(&mut bytes, 68)
            .encode_image(&rgb)
            .map_err(|_| ModelError::Protocol("Cannot encode screen capture".into()))?;
        Ok(STANDARD.encode(bytes))
    })
    .await
    .map_err(|_| ModelError::Unavailable("Image encoder".into()))?
}

fn draw_cursor_crosshair(img: &mut RgbImage, point: NormPoint) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w < 16 || h < 16 {
        return;
    }
    let cx = (point.x * f64::from(w - 1)).round() as i32;
    let cy = (point.y * f64::from(h - 1)).round() as i32;
    let put = |img: &mut RgbImage, x: i32, y: i32, color: Rgb<u8>| {
        if x >= 0 && x < w && y >= 0 && y < h {
            img.put_pixel(x as u32, y as u32, color);
        }
    };
    let white = Rgb([255, 255, 255]);
    let red = Rgb([255, 32, 32]);
    // Outer white halo + red ring (radius ~11 px) and crosshair ticks so it pops on both dark & light UIs.
    for dy in -14..=14 {
        for dx in -14..=14 {
            let d2 = dx * dx + dy * dy;
            if (100..=169).contains(&d2) {
                let color = if (110..=144).contains(&d2) { red } else { white };
                put(img, cx + dx, cy + dy, color);
            }
        }
    }
    for offset in -18_i32..=18 {
        if offset.abs() >= 5 {
            put(img, cx + offset, cy - 1, white);
            put(img, cx + offset, cy + 1, white);
            put(img, cx + offset, cy, red);
            put(img, cx - 1, cy + offset, white);
            put(img, cx + 1, cy + offset, white);
            put(img, cx, cy + offset, red);
        }
    }
    for dy in -1..=1 {
        for dx in -1..=1 {
            put(img, cx + dx, cy + dy, red);
        }
    }
}

fn sanitize_inline_text(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars));
    let mut count = 0usize;
    let mut prev_space = false;
    for ch in text.chars() {
        let mapped = if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') {
                Some(' ')
            } else {
                None
            }
        } else {
            Some(ch)
        };
        let Some(c) = mapped else {
            continue;
        };
        if c == ' ' {
            if prev_space || count == 0 {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if count >= max_chars {
            break;
        }
        out.push(c);
        count += 1;
    }
    out.trim_end().to_owned()
}

/// Concise desktop metadata injected alongside each Gemini screenshot so the agent
/// always knows which window currently has keyboard focus and where the mouse sits.
pub fn screen_context(obs: &Observation, step: Option<(usize, usize)>) -> String {
    let window = obs
        .active_window
        .as_ref()
        .map(|w| {
            let title = sanitize_inline_text(&w.title, 120);
            match &w.app {
                Some(app) if !app.trim().is_empty() => {
                    let app_clean = sanitize_inline_text(app, 64);
                    format!("{title:?} (app: {app_clean})")
                }
                _ => format!("{title:?}"),
            }
        })
        .unwrap_or_else(|| "unknown".into());
    let cursor = obs
        .pointer
        .map(|p| {
            format!(
                "({:.3}, {:.3}) [marked by red crosshair]",
                p.point.x, p.point.y
            )
        })
        .unwrap_or_else(|| "outside monitor".into());
    let step_note = match step {
        Some((cur, max)) if cur >= max => format!(
            " | Step {cur}/{max} (STEP LIMIT REACHED: do not call more tools, summarize what is on screen)"
        ),
        Some((cur, max)) => format!(" | Step {cur}/{max}"),
        None => String::new(),
    };
    let open_apps = sanitize_inline_text(&crate::control::native::open_windows_summary_inline(), 320);
    let apps_note = if open_apps.is_empty() {
        String::new()
    } else {
        format!(" | Open taskbar apps: {open_apps}")
    };
    format!(
        "[Desktop state] Monitor: {}x{} | Active focused window: {window}{apps_note} | Cursor: {cursor}{step_note}",
        obs.bounds.width, obs.bounds.height
    )
}

pub fn tool_result(result: ResultMsg) -> Value {
    match result {
        ResultMsg::Executed { receipt, timings } => json!({
            "status":"executed", "observation_id":receipt.observation_id,
            "queued_ms":timings.queued.as_millis(), "grounding_ms":timings.grounding.map(|t| t.as_millis()),
            "execution_ms":timings.execution.as_millis()
        }),
        ResultMsg::Verified(evidence) => json!({
            "status":"verified", "observation_id":evidence.observation_id,
            "verdict":evidence.verdict, "elapsed_ms":evidence.elapsed.as_millis()
        }),
        ResultMsg::Failed(reason) => json!({"status":"failed", "reason":reason}),
        ResultMsg::Nack {
            reason,
            current_generation,
            current_revision,
        } => json!({
            "status":"nack", "reason":reason, "current_generation":current_generation,
            "current_revision":current_revision
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn jpeg_for_live_prepends_crisp_os_banner_above_frame() {
        let frame = Arc::new(RgbaImage::from_pixel(1600, 670, image::Rgba([20, 20, 20, 255])));
        let b64 = jpeg_for_live(
            frame,
            1600,
            Some("OPEN TASKBAR APPS (LIVE OS): Roblox [ACTIVE] | Antigravity".into()),
        )
        .await
        .expect("jpeg_for_live should succeed");
        let raw = STANDARD.decode(&b64).expect("valid base64");
        let decoded = image::load_from_memory(&raw).expect("valid jpeg").to_rgb8();
        assert_eq!(decoded.width(), 1600);
        assert!(decoded.height() > 670, "banner must sit above frame without obscuring it");
        // Verify bright glyph pixels exist in the header bar
        let bright_px = decoded
            .enumerate_pixels()
            .filter(|&(_, y, p)| y < (decoded.height() - 670) && p[0] > 200 && p[1] > 200)
            .count();
        assert!(bright_px > 200, "expected crisp rendered banner glyphs, got {bright_px}");
        let (sh, bh) = live_banner_metrics(
            1600,
            670,
            1600,
            Some("OPEN TASKBAR APPS (LIVE OS): Roblox [ACTIVE] | Antigravity"),
        );
        assert_eq!(sh + bh, decoded.height(), "live_banner_metrics must match composed JPEG height exactly");
    }
}
