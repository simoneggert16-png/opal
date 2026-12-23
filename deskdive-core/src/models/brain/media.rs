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
fn fast_downscale_rgb(frame: &RgbaImage, limit: u32) -> RgbImage {
    let sw = frame.width();
    let sh = frame.height();
    let max_dim = sw.max(sh);
    let (dw, dh) = if max_dim > limit {
        let scale = f64::from(limit) / f64::from(max_dim);
        (
            (f64::from(sw) * scale).round().max(1.0) as u32,
            (f64::from(sh) * scale).round().max(1.0) as u32,
        )
    } else {
        (sw, sh)
    };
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

    for y in 0..dh_us {
        let sy_c = y * step_y + (step_y >> 1);
        let y0 = (sy_c.saturating_sub(half_y) >> 16).min(sh_us - 1);
        let y1 = ((sy_c + half_y) >> 16).min(sh_us - 1);
        let row0 = y0 * sw_us * 4;
        let row1 = y1 * sw_us * 4;
        let dst_row = y * dw_us * 3;
        for x in 0..dw_us {
            let sx_c = x * step_x + (step_x >> 1);
            let x0 = ((sx_c.saturating_sub(half_x) >> 16).min(sw_us - 1)) * 4;
            let x1 = (((sx_c + half_x) >> 16).min(sw_us - 1)) * 4;
            let i00 = row0 + x0;
            let i01 = row0 + x1;
            let i10 = row1 + x0;
            let i11 = row1 + x1;
            let di = dst_row + x * 3;
            dst[di] = ((u16::from(src[i00])
                + u16::from(src[i01])
                + u16::from(src[i10])
                + u16::from(src[i11])
                + 2)
                >> 2) as u8;
            dst[di + 1] = ((u16::from(src[i00 + 1])
                + u16::from(src[i01 + 1])
                + u16::from(src[i10 + 1])
                + u16::from(src[i11 + 1])
                + 2)
                >> 2) as u8;
            dst[di + 2] = ((u16::from(src[i00 + 2])
                + u16::from(src[i01 + 2])
                + u16::from(src[i10 + 2])
                + u16::from(src[i11 + 2])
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

/// Concise desktop metadata injected alongside each Gemini screenshot so the agent
/// always knows which window currently has keyboard focus and where the mouse sits.
pub fn screen_context(obs: &Observation, step: Option<(usize, usize)>) -> String {
    let window = obs
        .active_window
        .as_ref()
        .map(|w| match &w.app {
            Some(app) if !app.is_empty() => format!("{:?} (app: {})", w.title, app),
            _ => format!("{:?}", w.title),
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
    format!(
        "[Desktop state] Monitor: {}x{} | Active focused window: {window} | Cursor: {cursor}{step_note}",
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
