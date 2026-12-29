use std::sync::Arc;

use futures::future::BoxFuture;
use image::RgbaImage;
use serde_json::{Value, json};

use super::{Check, Ctx, ModelError, Rect, Verdict, Verify, cancellable, evaluate_async, vision};
use crate::models::motor::telemetry;

const CLOUD_VERIFY_MAX_EDGE: u32 = 1600;

#[derive(Clone, Copy)]
pub(super) enum Policy {
    SystemOne,
    OsThenVlx,
    Cloud,
}

#[derive(Clone)]
pub(super) struct Visual {
    pub http: vision::Http,
    pub policy: Policy,
    pub roi: Option<Rect>,
}

impl Verify for Visual {
    fn assess(&self, ctx: Ctx, check: Check) -> BoxFuture<'static, Result<Verdict, ModelError>> {
        let visual = self.clone();
        Box::pin(async move { cancellable(&ctx, visual.assess_visual(check)).await })
    }
}

impl Visual {
    async fn assess_visual(&self, check: Check) -> Result<Verdict, ModelError> {
        if matches!(self.policy, Policy::OsThenVlx) {
            let local = evaluate_async(&check, self.roi).await;
            if !matches!(local, Verdict::Uncertain { .. }) {
                return Ok(local);
            }
        }
        telemetry::record(|trace| {
            trace.adapter = Some(if matches!(self.policy, Policy::Cloud) {
                "cloud-verify"
            } else {
                "systemone"
            });
            trace.model = self.http.model.clone();
        });
        let effect = check.expected_effect.trim();
        let stop = check
            .stop_condition
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(effect);
        if effect.is_empty() {
            return Err(ModelError::Config(
                "Expected a nonempty verification question".into(),
            ));
        }
        // Never serialize Check or forward OS metadata and clipboard digests.
        let before = check.before.frame;
        let after = check.after.frame;
        let (before, after) = if matches!(self.policy, Policy::Cloud) {
            let encode = |frame: Arc<RgbaImage>| {
                tokio::task::spawn_blocking(move || {
                    let rgb =
                        crate::models::brain::media::fast_downscale_rgb(&frame, CLOUD_VERIFY_MAX_EDGE);
                    vision::jpeg_rgb_url(&rgb, 82)
                })
            };
            let (b, a) = tokio::try_join!(encode(before), encode(after))
                .map_err(|_| ModelError::Unavailable("Image encoder stopped".into()))?;
            (b?, a?)
        } else {
            let encode = |frame: Arc<RgbaImage>| {
                tokio::task::spawn_blocking(move || vision::png_url(&frame))
            };
            let (b, a) = tokio::try_join!(encode(before), encode(after))
                .map_err(|_| ModelError::Unavailable("Image encoder stopped".into()))?;
            (b?, a?)
        };
        if matches!(self.policy, Policy::Cloud) {
            let prompt = format!(
                "Compare the before and after screenshots in that order. Expected effect: {effect:?}. \
                 Stop condition: {stop:?}. Return ONLY a JSON object with exact keys \
                 {{\"verdict\": \"confirmed\" | \"contradicted\" | \"uncertain\", \"reason\": \"<brief explanation>\"}}."
            );
            let response = self.http.structured(prompt, vec![before, after]).await?;
            return cloud(response);
        }
        let response = self
            .http
            .post(json!({
                "state": {"goal": effect},
                "before": before, "after": after,
                "questions": {"effect": {"noul": effect}, "stop": {"noul": stop}}
            }))
            .await?;
        systemone(&response)
    }
}

fn cloud(response: Value) -> Result<Verdict, ModelError> {
    let invalid = || ModelError::Protocol("Invalid cloud verification verdict".into());
    let Some(label) = response.get("verdict") else {
        return serde_json::from_value(response).map_err(|_| invalid());
    };
    let reason = response["reason"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?
        .to_owned();
    match label
        .as_str()
        .ok_or_else(invalid)?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "confirmed" => Ok(Verdict::Confirmed { reason }),
        "contradicted" => Ok(Verdict::Contradicted { reason }),
        "uncertain" => Ok(Verdict::Uncertain { reason }),
        _ => Err(invalid()),
    }
}

fn systemone(response: &Value) -> Result<Verdict, ModelError> {
    let answer = |name: &str| {
        response["answers"][name]["noul"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .ok_or_else(|| ModelError::Protocol(format!("Invalid SystemOne {name} probability")))
    };
    let effect = answer("effect")?;
    let stop = answer("stop")?;
    let latency = response["usage"]["latency_ms"]
        .as_f64()
        .filter(|value| value.is_finite() && *value >= 0.)
        .ok_or_else(|| ModelError::Protocol("Invalid SystemOne latency".into()))?;
    telemetry::record_server_latency_ms(latency);
    // An action can succeed while the larger task still needs more steps.
    let reason =
        format!("Effect probability {effect}, stop probability {stop}, latency {latency} ms");
    Ok(if effect >= 0.8 {
        Verdict::Confirmed { reason }
    } else if effect <= 0.2 {
        Verdict::Contradicted { reason }
    } else {
        Verdict::Uncertain { reason }
    })
}
