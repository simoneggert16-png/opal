//! Verification only submits visual evidence when the selected policy requires it.

use std::sync::Arc;

use futures::future::BoxFuture;
use xxhash_rust::xxh3::Xxh3;

use super::{
    Check, Ctx, ModelError, OsPredicate, ProfileConfig, Verdict, Verify,
    motor::{cancellable, vision},
};
use crate::desktop::Rect;

mod visual;
use visual::{Policy, Visual};

/// Use `os_then_vlx` to ask SystemOne only when local evidence is inconclusive.
/// The `systemone` profile sends every check to the worker.
pub fn build(
    profile: &ProfileConfig,
    api_key: Option<&str>,
) -> Result<Arc<dyn Verify>, ModelError> {
    policy(profile, api_key, None)
}

/// When no typed predicate is supplied, test for a change inside this
/// rectangle in virtual desktop pixels. Unrelated pixel changes are ignored.
pub fn build_with_roi(
    profile: &ProfileConfig,
    api_key: Option<&str>,
    roi: Rect,
) -> Result<Arc<dyn Verify>, ModelError> {
    policy(profile, api_key, Some(roi))
}

fn policy(
    profile: &ProfileConfig,
    api_key: Option<&str>,
    roi: Option<Rect>,
) -> Result<Arc<dyn Verify>, ModelError> {
    match profile.adapter.as_str() {
        "os" => Ok(Arc::new(Os(roi))),
        "systemone" | "os_then_vlx" => {
            let endpoint = profile.endpoint_url()?;
            Ok(Arc::new(Visual {
                http: vision::Http::new(endpoint, "systemone", profile.model.clone(), api_key)?,
                policy: if profile.adapter == "os_then_vlx" {
                    Policy::OsThenVlx
                } else {
                    Policy::SystemOne
                },
                roi,
            }))
        }
        "cloud-verify" => {
            let is_gemini = profile.endpoint.as_deref().is_some_and(|ep| {
                url::Url::parse(ep).is_ok_and(|u| {
                    u.host_str() == Some("generativelanguage.googleapis.com")
                        || u.path().contains("/openai")
                })
            }) || profile
                .model
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("gemini"));
            let http = if is_gemini {
                vision::Http::gemini(profile, api_key)?
            } else {
                vision::Http::chat(profile, api_key)?
            };
            Ok(Arc::new(Visual {
                http,
                policy: Policy::Cloud,
                roi,
            }))
        }
        other => Err(ModelError::Config(format!(
            "Unknown verifier adapter: {other}"
        ))),
    }
}

pub(crate) struct Os(pub Option<Rect>);

impl Verify for Os {
    fn assess(&self, ctx: Ctx, check: Check) -> BoxFuture<'static, Result<Verdict, ModelError>> {
        let roi = self.0;
        Box::pin(async move { cancellable(&ctx, async { Ok(evaluate_async(&check, roi).await) }).await })
    }
}

fn verdict(matches: bool, yes: &str, no: &str) -> Verdict {
    if matches {
        Verdict::Confirmed { reason: yes.into() }
    } else {
        Verdict::Contradicted { reason: no.into() }
    }
}

fn unknown() -> Verdict {
    Verdict::Uncertain {
        reason: "Insufficient local evidence".into(),
    }
}

async fn evaluate_async(check: &Check, roi: Option<Rect>) -> Verdict {
    if check.predicate.is_none()
        && let Some(roi) = roi
    {
        return pixel_change_async(check, roi).await;
    }
    evaluate(check, roi)
}

fn evaluate(check: &Check, roi: Option<Rect>) -> Verdict {
    match &check.predicate {
        Some(OsPredicate::WindowTitleContains(needle)) => {
            let Some(window) = &check.after.active_window else {
                return unknown();
            };
            let needle = needle.trim();
            if window.title.is_empty() || needle.is_empty() {
                return unknown();
            }
            verdict(
                window.title.to_lowercase().contains(&needle.to_lowercase()),
                "Window title matches",
                "Window title does not match",
            )
        }
        Some(OsPredicate::FocusChanged) => {
            let (Some(before), Some(after)) =
                (&check.before.active_window, &check.after.active_window)
            else {
                return unknown();
            };
            let before_id = before.id.trim();
            let after_id = after.id.trim();
            let window =
                (!before_id.is_empty() && !after_id.is_empty()).then(|| before_id != after_id);
            let before_app = before.app.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let after_app = after.app.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let app = before_app.zip(after_app).map(|(a, b)| a != b);
            if window.is_none() && app.is_none() {
                return unknown();
            }
            verdict(
                window == Some(true) || app == Some(true),
                "Focus changed",
                "Focus did not change",
            )
        }
        Some(OsPredicate::ClipboardMatches {
            expected_digest,
            actual_digest,
        }) => verdict(
            expected_digest == actual_digest,
            "Clipboard matches",
            "Clipboard does not match",
        ),
        Some(OsPredicate::UiaTextContains {
            needle, observed, ..
        }) => {
            let Some(observed) = observed.as_deref() else {
                return unknown();
            };
            let needle = needle.trim();
            if needle.is_empty() {
                return unknown();
            }
            verdict(
                observed.to_lowercase().contains(&needle.to_lowercase()),
                "UIA text contains expected value",
                "UIA text does not contain expected value",
            )
        }
        Some(OsPredicate::UiaValueEquals {
            expected, observed, ..
        }) => {
            let Some(observed) = observed.as_deref() else {
                return unknown();
            };
            verdict(
                observed == expected,
                "UIA value matches",
                "UIA value does not match",
            )
        }
        Some(OsPredicate::UiaToggleState {
            expected, observed, ..
        }) => {
            let Some(observed) = observed else {
                return unknown();
            };
            verdict(
                observed == expected,
                "UIA toggle state matches",
                "UIA toggle state does not match",
            )
        }
        None => roi.map_or_else(unknown, |roi| pixel_change(check, roi)),
    }
}

const GRID_COLS: usize = 8;
const GRID_ROWS: usize = 6;
const TOTAL_TILES: usize = GRID_COLS * GRID_ROWS;
const TASKBAR_IGNORE_PX: u32 = 48;
const TILE_L1_THRESHOLD: u32 = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScreenDelta {
    pub changed_tiles: usize,
    pub total_tiles: usize,
    pub changed_ratio: f32,
}

fn tile_changed(
    before: &image::RgbaImage,
    after: &image::RgbaImage,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> bool {
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    if w == 0 || h == 0 {
        return false;
    }
    if hash_roi(before, x0, y0, w, h) == hash_roi(after, x0, y0, w, h) {
        return false;
    }
    // Require sampled mean RGB L1 diff > 12 so sub-pixel jitter or a blinking caret
    // never triggers a false mutation.
    let step_x = (w / 16).max(1) as usize;
    let step_y = (h / 12).max(1) as usize;
    let stride = before.width() as usize * 4;
    let b_raw = before.as_raw();
    let a_raw = after.as_raw();
    let mut diff_sum: u64 = 0;
    let mut samples: u64 = 0;
    let mut y = y0 as usize;
    while y < y1 as usize {
        let row_off = y * stride;
        let mut x = x0 as usize;
        while x < x1 as usize {
            let off = row_off + x * 4;
            let dr = u64::from(b_raw[off].abs_diff(a_raw[off]));
            let dg = u64::from(b_raw[off + 1].abs_diff(a_raw[off + 1]));
            let db = u64::from(b_raw[off + 2].abs_diff(a_raw[off + 2]));
            diff_sum += dr + dg + db;
            samples += 1;
            x += step_x;
        }
        y += step_y;
    }
    samples > 0 && diff_sum > u64::from(TILE_L1_THRESHOLD) * samples
}

/// Fast 48-tile (8x6) XXH3 screen delta ignoring the bottom 48px taskbar strip.
pub(crate) fn screen_delta(before: &image::RgbaImage, after: &image::RgbaImage) -> ScreenDelta {
    let (w, h) = before.dimensions();
    if (w, h) != after.dimensions() || w == 0 || h == 0 {
        return ScreenDelta {
            changed_tiles: TOTAL_TILES,
            total_tiles: TOTAL_TILES,
            changed_ratio: 1.0,
        };
    }
    let eff_h = if h > TASKBAR_IGNORE_PX * 2 {
        h - TASKBAR_IGNORE_PX
    } else {
        h
    };
    let mut changed_tiles = 0usize;
    for row in 0..GRID_ROWS {
        let y0 = (row as u32 * eff_h) / GRID_ROWS as u32;
        let y1 = ((row + 1) as u32 * eff_h) / GRID_ROWS as u32;
        for col in 0..GRID_COLS {
            let x0 = (col as u32 * w) / GRID_COLS as u32;
            let x1 = ((col + 1) as u32 * w) / GRID_COLS as u32;
            if tile_changed(before, after, x0, y0, x1, y1) {
                changed_tiles += 1;
            }
        }
    }
    ScreenDelta {
        changed_tiles,
        total_tiles: TOTAL_TILES,
        changed_ratio: changed_tiles as f32 / TOTAL_TILES as f32,
    }
}

fn hash_roi(frame: &image::RgbaImage, x: u32, y: u32, w: u32, h: u32) -> u64 {
    let mut hash = Xxh3::new();
    let stride = frame.width() as usize * 4;
    let raw = frame.as_raw();
    for row in y..y + h {
        let offset = row as usize * stride + x as usize * 4;
        hash.update(&raw[offset..offset + w as usize * 4]);
    }
    hash.digest()
}

fn pixel_change(check: &Check, roi: Rect) -> Verdict {
    let (before, after) = (&check.before, &check.after);
    if before.bounds != after.bounds || before.frame.dimensions() != after.frame.dimensions() {
        return unknown();
    }
    let Some((x, y, w, h)) = vision::frame_roi(before, roi) else {
        return unknown();
    };
    verdict(
        hash_roi(&before.frame, x, y, w, h) != hash_roi(&after.frame, x, y, w, h),
        "Region changed",
        "Region did not change",
    )
}

async fn pixel_change_async(check: &Check, roi: Rect) -> Verdict {
    const OFFLOAD_PIXELS: u64 = 65_536;
    let (before, after) = (&check.before, &check.after);
    if before.bounds != after.bounds || before.frame.dimensions() != after.frame.dimensions() {
        return unknown();
    }
    let Some((x, y, w, h)) = vision::frame_roi(before, roi) else {
        return unknown();
    };
    if u64::from(w) * u64::from(h) < OFFLOAD_PIXELS {
        return verdict(
            hash_roi(&before.frame, x, y, w, h) != hash_roi(&after.frame, x, y, w, h),
            "Region changed",
            "Region did not change",
        );
    }
    let before_frame = before.frame.clone();
    let after_frame = after.frame.clone();
    match tokio::task::spawn_blocking(move || {
        hash_roi(&before_frame, x, y, w, h) != hash_roi(&after_frame, x, y, w, h)
    })
    .await
    {
        Ok(changed) => verdict(changed, "Region changed", "Region did not change"),
        Err(_) => unknown(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn local_modes_build_offline_and_a_cloud_verifier_needs_a_destination() {
        for adapter in ["os", "os_then_vlx", "systemone"] {
            let profile = toml::from_str(&format!("adapter='{adapter}'")).unwrap();
            assert!(build(&profile, None).is_ok());
        }
        let profile = toml::from_str("adapter='cloud-verify'").unwrap();
        assert!(matches!(build(&profile, None), Err(ModelError::Config(_))));
    }

    #[test]
    fn screen_delta_identical_and_taskbar_clock_ignored() {
        let before = RgbaImage::from_pixel(640, 360, Rgba([20, 30, 40, 255]));
        assert_eq!(screen_delta(&before, &before).changed_tiles, 0);

        let mut after_clock = before.clone();
        for y in (360 - 40)..360 {
            for x in 560..635 {
                after_clock.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let clock_delta = screen_delta(&before, &after_clock);
        assert_eq!(clock_delta.total_tiles, 48);
        assert_eq!(clock_delta.changed_tiles, 0);
        assert_eq!(clock_delta.changed_ratio, 0.0);
    }

    #[test]
    fn screen_delta_filters_jitter_and_caret_but_detects_modal() {
        let before = RgbaImage::from_pixel(640, 360, Rgba([100, 100, 100, 255]));

        // Sub-pixel jitter of +2 per channel (L1 = 6 <= 12) stays silent.
        let jitter = RgbaImage::from_pixel(640, 360, Rgba([102, 102, 102, 255]));
        assert_eq!(screen_delta(&before, &jitter).changed_tiles, 0);

        // Single-pixel-wide blinking caret inside one tile stays below mean L1 threshold.
        let mut caret = before.clone();
        for y in 20..36 {
            caret.put_pixel(20, y, Rgba([255, 255, 255, 255]));
        }
        assert_eq!(screen_delta(&before, &caret).changed_tiles, 0);

        // Real modal/stroke inside central tiles triggers delta.
        let mut modal = before.clone();
        for y in 120..220 {
            for x in 200..440 {
                modal.put_pixel(x, y, Rgba([240, 240, 240, 255]));
            }
        }
        let delta = screen_delta(&before, &modal);
        assert!(delta.changed_tiles >= 4, "expected modal delta, got {delta:?}");
        assert!(delta.changed_ratio > 0.0);
    }

    fn dummy_check(predicate: OsPredicate) -> Check {
        let frame = Arc::new(RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 255])));
        let make_obs = |id| crate::desktop::Observation {
            observation_id: id,
            captured_at: tokio::time::Instant::now(),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
            frame: frame.clone(),
            monitors: Vec::new(),
            active_window: None,
            pointer: None,
        };
        Check {
            before: make_obs(1),
            after: make_obs(2),
            expected_effect: "check".into(),
            stop_condition: None,
            predicate: Some(predicate),
        }
    }

    #[test]
    fn uia_predicates_evaluate_confirmed_contradicted_and_uncertain() {
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaTextContains {
                    node_id: Some(7),
                    needle: "hello".into(),
                    observed: Some("Say HELLO world".into()),
                }),
                None
            ),
            Verdict::Confirmed { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaTextContains {
                    node_id: Some(7),
                    needle: "hello".into(),
                    observed: Some("goodbye".into()),
                }),
                None
            ),
            Verdict::Contradicted { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaTextContains {
                    node_id: Some(7),
                    needle: "hello".into(),
                    observed: None,
                }),
                None
            ),
            Verdict::Uncertain { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaValueEquals {
                    node_id: Some(3),
                    expected: "42".into(),
                    observed: Some("42".into()),
                }),
                None
            ),
            Verdict::Confirmed { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaValueEquals {
                    node_id: Some(3),
                    expected: "42".into(),
                    observed: Some("43".into()),
                }),
                None
            ),
            Verdict::Contradicted { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaValueEquals {
                    node_id: Some(3),
                    expected: "42".into(),
                    observed: None,
                }),
                None
            ),
            Verdict::Uncertain { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaToggleState {
                    node_id: 9,
                    expected: true,
                    observed: Some(true),
                }),
                None
            ),
            Verdict::Confirmed { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaToggleState {
                    node_id: 9,
                    expected: true,
                    observed: Some(false),
                }),
                None
            ),
            Verdict::Contradicted { .. }
        ));
        assert!(matches!(
            evaluate(
                &dummy_check(OsPredicate::UiaToggleState {
                    node_id: 9,
                    expected: true,
                    observed: None,
                }),
                None
            ),
            Verdict::Uncertain { .. }
        ));
    }
}
