use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, Rgb, RgbImage, RgbaImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use serde_json::{Value, json};

use crate::{
    control::ResultMsg,
    desktop::{NormPoint, Observation},
    models::ModelError,
};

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
        let image = DynamicImage::ImageRgba8(Arc::unwrap_or_clone(frame));
        let image = if image.width().max(image.height()) > limit {
            image.resize(limit, limit, FilterType::Triangle)
        } else {
            image
        };
        let mut rgb = image.into_rgb8();
        if let Some(p) = pointer
            && (0.0..=1.0).contains(&p.x)
            && (0.0..=1.0).contains(&p.y)
        {
            draw_cursor_crosshair(&mut rgb, p);
        }
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 78)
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
