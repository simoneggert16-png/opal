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
        None => roi.map_or_else(unknown, |roi| pixel_change(check, roi)),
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

    #[test]
    fn local_modes_build_offline_and_a_cloud_verifier_needs_a_destination() {
        for adapter in ["os", "os_then_vlx", "systemone"] {
            let profile = toml::from_str(&format!("adapter='{adapter}'")).unwrap();
            assert!(build(&profile, None).is_ok());
        }
        let profile = toml::from_str("adapter='cloud-verify'").unwrap();
        assert!(matches!(build(&profile, None), Err(ModelError::Config(_))));
    }
}
