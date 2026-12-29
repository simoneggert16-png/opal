use std::time::Instant;

use image::imageops;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ModelError, NormPoint, Observation, Rect, center, valid_point, vision};

const MAX_EDGE: u32 = 1280;
const GEMINI_STAGE1_EDGE: u32 = 1920;
type Location = (NormPoint, Option<Rect>);

#[derive(Clone, Copy)]
enum Space {
    Normalized,
    Pixel,
    Norm1000,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedQuery {
    query: String,
    roi: Rect,
}

fn parse_scoped_query(query: &str) -> Result<Option<ScopedQuery>, ModelError> {
    let trimmed = query.trim_start();
    if !trimmed.starts_with('{') {
        return Ok(None);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return Ok(None);
    };
    let Some(obj) = val.as_object() else {
        return Ok(None);
    };
    if !obj.contains_key("roi") {
        return Ok(None);
    }
    serde_json::from_value::<ScopedQuery>(val)
        .map(Some)
        .map_err(|_| ModelError::Config("Invalid scoped query".into()))
}

pub(super) async fn locate(
    client: &vision::Http,
    obs: &Observation,
    query: &str,
) -> Result<Option<Location>, ModelError> {
    if client.is_gemini {
        return locate_gemini(client, obs, query).await;
    }
    let scoped = parse_scoped_query(query)?;
    let (query, roi) = scoped
        .as_ref()
        .map_or((query, obs.bounds), |q| (q.query.as_str(), q.roi));
    let (x, y, w, h) = vision::frame_roi(obs, roi)
        .ok_or_else(|| ModelError::Config("Invalid grounding region".into()))?;
    if query.trim().is_empty() {
        return Err(ModelError::Config("Empty grounding query".into()));
    }
    let frame = obs.frame.clone();
    let (url, size) = tokio::task::spawn_blocking(move || {
        let cropped;
        let frame = if (w, h) == frame.dimensions() {
            &*frame
        } else {
            cropped = imageops::crop_imm(&*frame, x, y, w, h).to_image();
            &cropped
        };
        let edge = frame.width().max(frame.height());
        if edge > MAX_EDGE {
            let rgb = crate::models::brain::media::fast_downscale_rgb(frame, MAX_EDGE);
            let dims = rgb.dimensions();
            vision::png_rgb_url(&rgb).map(|url| (url, dims))
        } else {
            vision::png_url(frame).map(|url| (url, frame.dimensions()))
        }
    })
    .await
    .map_err(|_| ModelError::Unavailable("Image encoder stopped".into()))??;
    let prompt = format!(
        "Localize the UI element {query:?}.\n\
         Image size: {}x{}.\n\
         Only when no matching element is visible, set found to false and omit coordinates.\n\
         Return only JSON. For a visible match, choose a point inside the control and return \
         {{\"x\":<int 0-1000>,\"y\":<int 0-1000>,\"space\":\"norm1000\"}}.\n\
         Coordinates are relative to this image, from top left to bottom right.",
        size.0, size.1
    );
    let result = client.structured(prompt, vec![url]).await?;
    let Some((mut point, bounds)) = parse(&result, size, roi)? else {
        return Ok(None);
    };
    if roi != obs.bounds {
        point.x = (f64::from(roi.x - obs.bounds.x) + point.x * f64::from(roi.width.saturating_sub(1)))
            / f64::from(obs.bounds.width.saturating_sub(1).max(1));
        point.y = (f64::from(roi.y - obs.bounds.y) + point.y * f64::from(roi.height.saturating_sub(1)))
            / f64::from(obs.bounds.height.saturating_sub(1).max(1));
    }
    Ok(Some((point, bounds)))
}

fn invalid() -> ModelError {
    ModelError::Protocol("Invalid grounding coordinates".into())
}

fn parse(reply: &Value, size: (u32, u32), screen: Rect) -> Result<Option<Location>, ModelError> {
    if reply.get("found") == Some(&Value::Bool(false)) {
        return Ok(None);
    }
    let point = reply
        .get("point")
        .or_else(|| (reply.is_array() || reply.get("x").is_some()).then_some(reply))
        .filter(|v| !v.is_null())
        .map(|p| {
            if p.is_object() {
                Ok([
                    p["x"].as_f64().ok_or_else(invalid)?,
                    p["y"].as_f64().ok_or_else(invalid)?,
                ])
            } else {
                serde_json::from_value::<[f64; 2]>(p.clone()).map_err(|_| invalid())
            }
        })
        .transpose()?;
    let raw_bounds = reply
        .get("bounds")
        .or_else(|| reply.get("bbox"))
        .filter(|v| !v.is_null());
    let bounds = raw_bounds
        .map(|v| {
            if v.is_object() {
                Ok([
                    v["x"].as_f64().ok_or_else(invalid)?,
                    v["y"].as_f64().ok_or_else(invalid)?,
                    v["width"].as_f64().ok_or_else(invalid)?,
                    v["height"].as_f64().ok_or_else(invalid)?,
                ])
            } else {
                serde_json::from_value::<[f64; 4]>(v.clone()).map_err(|_| invalid())
            }
        })
        .transpose()?;
    let space = match reply.get("space").or_else(|| reply.get("coordinate_space")) {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "pixel" | "pixels" => Space::Pixel,
            "normalized" => Space::Normalized,
            "norm1000" | "thousand" | "0-1000" => Space::Norm1000,
            _ => return Err(invalid()),
        },
        None => match reply.get("normalized") {
            Some(Value::Bool(true)) => Space::Normalized,
            Some(Value::Bool(false)) => Space::Pixel,
            None if point
                .iter()
                .flatten()
                .chain(bounds.iter().flatten())
                .any(|&n| n > 1.) =>
            {
                Space::Pixel
            }
            None => Space::Normalized,
            _ => return Err(invalid()),
        },
        _ => return Err(invalid()),
    };
    let normalize = |x: f64, y: f64| {
        let point = match space {
            Space::Pixel => {
                if size.0 == 0 || size.1 == 0 {
                    return Err(invalid());
                }
                if x > f64::from(size.0 - 1) || y > f64::from(size.1 - 1) {
                    return Err(invalid());
                }
                NormPoint {
                    x: x / f64::from((size.0 - 1).max(1)),
                    y: y / f64::from((size.1 - 1).max(1)),
                }
            }
            Space::Norm1000 => {
                if ![x, y]
                    .into_iter()
                    .all(|n| n.is_finite() && (0.0..=1000.0).contains(&n))
                {
                    return Err(invalid());
                }
                NormPoint {
                    x: x / 1000.,
                    y: y / 1000.,
                }
            }
            Space::Normalized => NormPoint { x, y },
        };
        valid_point(point).then_some(point).ok_or_else(invalid)
    };
    let rect = bounds
        .map(|[x0, y0, mut x1, mut y1]| {
            if screen.width == 0 || screen.height == 0 {
                return Err(invalid());
            }
            if raw_bounds.is_some_and(Value::is_object) {
                // A pixel Rect uses a count, while corner coordinates are inclusive.
                let adjustment = if matches!(space, Space::Pixel) {
                    1.
                } else {
                    0.
                };
                if x1 <= 0. || y1 <= 0. {
                    return Err(invalid());
                }
                x1 += x0 - adjustment;
                y1 += y0 - adjustment;
            }
            if x0 > x1 || y0 > y1 {
                return Err(invalid());
            }
            let a = normalize(x0, y0)?;
            let b = normalize(x1, y1)?;
            let axis = |start: f64, end: f64, origin: i32, length: u32| {
                let scale = f64::from(length.saturating_sub(1));
                let start = (start * scale).round() as u32;
                let end = (end * scale).round() as u32;
                Ok((
                    origin.checked_add_unsigned(start).ok_or_else(invalid)?,
                    end.saturating_sub(start).saturating_add(1),
                ))
            };
            let (x, width) = axis(a.x, b.x, screen.x, screen.width)?;
            let (y, height) = axis(a.y, b.y, screen.y, screen.height)?;
            Ok(Rect {
                x,
                y,
                width,
                height,
            })
        })
        .transpose()?;
    let point = match point {
        Some([x, y]) => normalize(x, y)?,
        None => center(rect.ok_or_else(invalid)?, screen)?,
    };
    Ok(Some((point, rect)))
}

/// Extract normalized `[xmin, ymin, xmax, ymax]` in `[0.0, 1.0]` from Gemini's native
/// `box_2d: [ymin, xmin, ymax, xmax]` (0..1000) or fallback `bounds` / `point`.
fn parse_gemini_box(reply: &Value) -> Result<Option<[f64; 4]>, ModelError> {
    if reply.get("found") == Some(&Value::Bool(false)) {
        return Ok(None);
    }
    let target = if let Some(arr) = reply.as_array() {
        let Some(first) = arr.first() else {
            return Ok(None);
        };
        first
    } else {
        reply
    };
    if target.get("found") == Some(&Value::Bool(false)) {
        return Ok(None);
    }
    if let Some(box_2d) = target.get("box_2d").and_then(Value::as_array)
        && box_2d.len() == 4
    {
        let vals: Option<Vec<f64>> = box_2d.iter().map(Value::as_f64).collect();
        if let Some(v) = vals {
            let [ymin, xmin, ymax, xmax] = [v[0], v[1], v[2], v[3]];
            if [ymin, xmin, ymax, xmax]
                .into_iter()
                .all(|n| n.is_finite() && (-10.0..=1010.0).contains(&n))
            {
                if ymin == 0.0 && xmin == 0.0 && ymax == 0.0 && xmax == 0.0 {
                    return Err(invalid());
                }
                let all_unit = [ymin, xmin, ymax, xmax]
                    .into_iter()
                    .all(|n| (0.0..=1.0).contains(&n));
                let has_fraction = [ymin, xmin, ymax, xmax]
                    .into_iter()
                    .any(|n| n.fract() != 0.0);
                let scale = if all_unit && has_fraction {
                    1.0
                } else {
                    1000.0
                };
                let (x0, x1) = (
                    (xmin / scale).clamp(0.0, 1.0),
                    (xmax / scale).clamp(0.0, 1.0),
                );
                let (y0, y1) = (
                    (ymin / scale).clamp(0.0, 1.0),
                    (ymax / scale).clamp(0.0, 1.0),
                );
                let (x0, x1) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
                let (y0, y1) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
                return Ok(Some([x0, y0, x1, y1]));
            }
        }
    }
    // Fallback to standard parse for point/bounds JSON replies (0..=1000 accepted).
    let unit_rect = Rect {
        x: 0,
        y: 0,
        width: 1001,
        height: 1001,
    };
    match parse(target, (1001, 1001), unit_rect) {
        Ok(None) => Ok(None),
        Ok(Some((pt, bounds))) => {
            if let Some(r) = bounds {
                return Ok(Some([
                    (f64::from(r.x) / 1000.0).clamp(0.0, 1.0),
                    (f64::from(r.y) / 1000.0).clamp(0.0, 1.0),
                    (f64::from(r.x.saturating_add(r.width.saturating_sub(1) as i32)) / 1000.0)
                        .clamp(0.0, 1.0),
                    (f64::from(r.y.saturating_add(r.height.saturating_sub(1) as i32)) / 1000.0)
                        .clamp(0.0, 1.0),
                ]));
            }
            Ok(Some([pt.x, pt.y, pt.x, pt.y]))
        }
        Err(_) => Err(invalid()),
    }
}

fn box_to_screen_rect(box_norm: [f64; 4], obs_bounds: Rect) -> (NormPoint, Rect) {
    let [x0, y0, x1, y1] = box_norm;
    let cx = ((x0 + x1) * 0.5).clamp(0.0, 1.0);
    let cy = ((y0 + y1) * 0.5).clamp(0.0, 1.0);
    let w_scale = f64::from(obs_bounds.width.saturating_sub(1));
    let h_scale = f64::from(obs_bounds.height.saturating_sub(1));
    let px0 = (x0.clamp(0.0, 1.0) * w_scale).round() as u32;
    let px1 = (x1.clamp(0.0, 1.0) * w_scale).round() as u32;
    let py0 = (y0.clamp(0.0, 1.0) * h_scale).round() as u32;
    let py1 = (y1.clamp(0.0, 1.0) * h_scale).round() as u32;
    let rect = Rect {
        x: obs_bounds.x.checked_add_unsigned(px0).unwrap_or(i32::MAX),
        y: obs_bounds.y.checked_add_unsigned(py0).unwrap_or(i32::MAX),
        width: px1.saturating_sub(px0).saturating_add(1),
        height: py1.saturating_sub(py0).saturating_add(1),
    };
    (NormPoint { x: cx, y: cy }, rect)
}

/// 2-Stage Coarse-to-Fine Gemini visual grounding using native `box_2d` `[ymin, xmin, ymax, xmax]`
/// plus 1:1 native-resolution zoom-crop refinement for pixel-accurate hits on large/ultrawide screens.
async fn locate_gemini(
    client: &vision::Http,
    obs: &Observation,
    query: &str,
) -> Result<Option<Location>, ModelError> {
    let started = Instant::now();
    let scoped = parse_scoped_query(query)?;
    let (query, roi) = scoped
        .as_ref()
        .map_or((query, obs.bounds), |q| (q.query.as_str(), q.roi));
    let (rx, ry, rw, rh) = vision::frame_roi(obs, roi)
        .ok_or_else(|| ModelError::Config("Invalid grounding region".into()))?;
    if query.trim().is_empty() {
        return Err(ModelError::Config("Empty grounding query".into()));
    }
    let fw = obs.frame.width().max(1);
    let fh = obs.frame.height().max(1);

    let active_ctx = obs
        .active_window
        .as_ref()
        .map(|w| match &w.app {
            Some(app) => format!("Active focused window: {:?} (app: {:?})", w.title, app),
            None => format!("Active focused window: {:?}", w.title),
        })
        .unwrap_or_else(|| "Active focused window: unknown".into());

    // Stage 1: Full-ROI JPEG at up to 1920px wide via fast box downscaler (~10x faster than Triangle).
    let frame_s1 = obs.frame.clone();
    let (url_s1, sent_dims) = tokio::task::spawn_blocking(move || {
        let cropped;
        let view = if (rw, rh) == frame_s1.dimensions() {
            &*frame_s1
        } else {
            cropped = imageops::crop_imm(&*frame_s1, rx, ry, rw, rh).to_image();
            &cropped
        };
        let rgb = crate::models::brain::media::fast_downscale_rgb(view, GEMINI_STAGE1_EDGE);
        let dims = rgb.dimensions();
        vision::jpeg_rgb_url(&rgb, 88).map(|url| (url, dims))
    })
    .await
    .map_err(|_| ModelError::Unavailable("Image encoder stopped".into()))??;

    let prompt_s1 = format!(
        "Locate the exact clickable UI element matching: {query:?}.\n\
         {active_ctx}. Sent image resolution: {}x{} (source region: {rw}x{rh}).\n\
         Return ONLY valid JSON:\n\
         - If visible: {{\"found\": true, \"box_2d\": [ymin, xmin, ymax, xmax]}} where ymin, xmin, ymax, xmax are integers in 0..1000 relative to this image (0=top/left, 1000=bottom/right).\n\
         - If NOT visible anywhere in this screenshot: {{\"found\": false}}.\n\
         Rules: tightly bound ONLY the exact target control itself (e.g., the text input box interior, button, tab, link, or list row), NOT a neighboring button, NOT a whole toolbar, and NOT the Windows taskbar unless explicitly asked for the taskbar.",
        sent_dims.0, sent_dims.1
    );
    let reply_s1 = client.structured(prompt_s1, vec![url_s1]).await?;
    let Some(s1_box) = parse_gemini_box(&reply_s1)? else {
        crate::session_log::record(
            "grounder_locate",
            json!({
                "query": query,
                "found": false,
                "stage": 1,
                "elapsed_ms": started.elapsed().as_millis(),
            }),
        );
        return Ok(None);
    };

    // Convert Stage 1 box into ROI pixel coordinates.
    let roi_w_f = f64::from(rw.saturating_sub(1));
    let roi_h_f = f64::from(rh.saturating_sub(1));
    let bx0 = s1_box[0] * roi_w_f;
    let by0 = s1_box[1] * roi_h_f;
    let bx1 = s1_box[2] * roi_w_f;
    let by1 = s1_box[3] * roi_h_f;
    let cx = (bx0 + bx1) * 0.5;
    let cy = (by0 + by1) * 0.5;
    let bw = (bx1 - bx0).max(1.0);
    let bh = (by1 - by0).max(1.0);

    let mut final_roi_box = [bx0, by0, bx1, by1];
    let mut stage2_used = false;
    let mut stage2_status: &'static str = "skipped";
    let mut stage2_box_log: Option<[f64; 4]> = None;

    // Stage 2: 1:1 native zoom-crop refinement — auto-enabled on high-res screens for small
    // controls, loopback tests, or DESKDIVE_GROUNDER_STAGE2=1 (disable via =0).
    let stage2_env = std::env::var("DESKDIVE_GROUNDER_STAGE2").ok();
    let stage2_disabled = stage2_env
        .as_deref()
        .is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false"));
    let stage2_forced = stage2_env
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let small_control_hires = (rw > 1920 || rh > 1200) && (bw < 110.0 || bh < 56.0);
    let should_refine = !stage2_disabled
        && ((stage2_forced && (rw > 1280 || rh > 900))
            || client.is_loopback()
            || small_control_hires)
        && bw < f64::from(rw) * 0.55
        && bh < f64::from(rh) * 0.55;
    if should_refine {
        let crop_w = (bw * 4.0).clamp(760.0, 1152.0).round() as u32;
        let crop_h = (bh * 5.0).clamp(500.0, 768.0).round() as u32;
        let crop_w = crop_w.min(rw).max(1);
        let crop_h = crop_h.min(rh).max(1);
        let max_cx = rw.saturating_sub(crop_w);
        let max_cy = rh.saturating_sub(crop_h);
        let crop_x0 = (cx - f64::from(crop_w) * 0.5)
            .round()
            .clamp(0.0, f64::from(max_cx)) as u32;
        let crop_y0 = (cy - f64::from(crop_h) * 0.5)
            .round()
            .clamp(0.0, f64::from(max_cy)) as u32;

        let frame_s2 = obs.frame.clone();
        let url_s2 = tokio::task::spawn_blocking(move || {
            let crop = imageops::crop_imm(
                &*frame_s2,
                rx + crop_x0,
                ry + crop_y0,
                crop_w,
                crop_h,
            )
            .to_image();
            vision::jpeg_url(&crop, 92)
        })
        .await
        .map_err(|_| ModelError::Unavailable("Image encoder stopped".into()))??;

        let prompt_s2 = format!(
            "This image is a crisp 1:1 native-pixel zoom crop ({crop_w}x{crop_h}) from the screen.\n\
             Locate the exact clickable UI element: {query:?}.\n\
             Return ONLY valid JSON:\n\
             - If visible in this crop: {{\"found\": true, \"box_2d\": [ymin, xmin, ymax, xmax]}} where coordinates are integers in 0..1000 relative to THIS zoomed crop image.\n\
             - If NOT visible in this crop: {{\"found\": false}}.\n\
             Tightly bound ONLY the exact target control interior (e.g., the text field where text is typed, or the exact button/tab label), excluding neighboring icons or buttons."
        );
        match client.structured(prompt_s2, vec![url_s2]).await {
            Ok(reply_s2) => match parse_gemini_box(&reply_s2) {
                Ok(Some(s2_box)) => {
                    stage2_used = true;
                    stage2_status = "refined";
                    stage2_box_log = Some(s2_box);
                    let cw_f = f64::from(crop_w.saturating_sub(1));
                    let ch_f = f64::from(crop_h.saturating_sub(1));
                    final_roi_box = [
                        f64::from(crop_x0) + s2_box[0] * cw_f,
                        f64::from(crop_y0) + s2_box[1] * ch_f,
                        f64::from(crop_x0) + s2_box[2] * cw_f,
                        f64::from(crop_y0) + s2_box[3] * ch_f,
                    ];
                }
                Ok(None) => stage2_status = "not_found_fallback",
                Err(_) => stage2_status = "parse_error_fallback",
            },
            Err(_) => stage2_status = "request_error_fallback",
        }
    }

    // Map back to full-observation normalized [0, 1] coordinates.
    let full_w_f = f64::from(fw.saturating_sub(1).max(1));
    let full_h_f = f64::from(fh.saturating_sub(1).max(1));
    let full_norm = [
        ((f64::from(rx) + final_roi_box[0]) / full_w_f).clamp(0.0, 1.0),
        ((f64::from(ry) + final_roi_box[1]) / full_h_f).clamp(0.0, 1.0),
        ((f64::from(rx) + final_roi_box[2]) / full_w_f).clamp(0.0, 1.0),
        ((f64::from(ry) + final_roi_box[3]) / full_h_f).clamp(0.0, 1.0),
    ];
    let (point, rect) = box_to_screen_rect(full_norm, obs.bounds);
    let px = obs
        .bounds
        .x
        .checked_add_unsigned(
            (point.x * f64::from(obs.bounds.width.saturating_sub(1))).round() as u32,
        )
        .unwrap_or(i32::MAX);
    let py = obs
        .bounds
        .y
        .checked_add_unsigned(
            (point.y * f64::from(obs.bounds.height.saturating_sub(1))).round() as u32,
        )
        .unwrap_or(i32::MAX);
    crate::session_log::record(
        "grounder_locate",
        json!({
            "query": query,
            "found": true,
            "stage1_box_norm": s1_box,
            "stage2_used": stage2_used,
            "stage2_status": stage2_status,
            "stage2_box_crop": stage2_box_log,
            "final_norm": [point.x, point.y],
            "pixel_x": px,
            "pixel_y": py,
            "final_px": [px, py],
            "elapsed_ms": started.elapsed().as_millis(),
        }),
    );
    Ok(Some((point, Some(rect))))
}
