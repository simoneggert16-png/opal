//! Shared HTTP and image handling for the two visual model roles.
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    ExtendedColorType, ImageEncoder, RgbImage, RgbaImage,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
    },
};
use reqwest::{
    Client,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use serde_json::{Value, json};
use url::{Host, Url};

use crate::desktop::{Observation, Rect};
use crate::models::{ModelError, ProfileConfig};

pub(in crate::models) fn is_loopback_url(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Map inclusive source pixel endpoints into a possibly reduced capture.
pub fn frame_roi(obs: &Observation, roi: Rect) -> Option<(u32, u32, u32, u32)> {
    fn axis(origin: i32, length: u32, start: i32, size: u32, pixels: u32) -> Option<(u32, u32)> {
        let first = u32::try_from(origin.checked_sub(start)?).ok()?;
        let last = first.checked_add(length.checked_sub(1)?)?;
        if last >= size || pixels == 0 {
            return None;
        }
        let scale = f64::from(pixels - 1) / f64::from((size - 1).max(1));
        let first = (f64::from(first) * scale).round() as u32;
        let last = (f64::from(last) * scale).round() as u32;
        Some((first, last - first + 1))
    }
    let bounds = obs.bounds;
    let (x, w) = axis(roi.x, roi.width, bounds.x, bounds.width, obs.frame.width())?;
    let (y, h) = axis(
        roi.y,
        roi.height,
        bounds.y,
        bounds.height,
        obs.frame.height(),
    )?;
    Some((x, y, w, h))
}

#[derive(Clone)]
pub struct Http {
    client: Client,
    endpoint: Url,
    pub(in crate::models) model: Option<String>,
    pub(in crate::models) is_gemini: bool,
    reasoning_effort: Option<String>,
}

impl Http {
    pub(in crate::models) fn is_loopback(&self) -> bool {
        is_loopback_url(&self.endpoint)
    }

    pub fn chat(profile: &ProfileConfig, key: Option<&str>) -> Result<Self, ModelError> {
        let url = profile
            .endpoint
            .as_deref()
            .ok_or_else(|| ModelError::Config("A vision endpoint is required".into()))?;
        Self::new(url, "chat/completions", profile.model.clone(), key)
    }

    pub fn gemini(profile: &ProfileConfig, key: Option<&str>) -> Result<Self, ModelError> {
        let url = profile.endpoint_url()?;
        let model = profile
            .model
            .clone()
            .unwrap_or_else(|| "gemini-4-helium".into());
        let is_helium = model.to_ascii_lowercase().contains("helium");
        let mut http = Self::new(url, "chat/completions", Some(model), key)?;
        http.is_gemini = true;
        http.reasoning_effort = profile
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let lower = s.to_ascii_lowercase();
                if is_helium && matches!(lower.as_str(), "none" | "minimal") {
                    "none".to_owned()
                } else if matches!(lower.as_str(), "none" | "minimal") {
                    "low".to_owned()
                } else {
                    s.to_owned()
                }
            })
            .or_else(|| Some(if is_helium { "none" } else { "low" }.into()));
        Ok(http)
    }

    pub fn new(
        url: &str,
        resource: &str,
        model: Option<String>,
        key: Option<&str>,
    ) -> Result<Self, ModelError> {
        let mut endpoint = Url::parse(url)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
            .ok_or_else(|| ModelError::Config("Invalid HTTP vision endpoint".into()))?;
        if key.is_some() && endpoint.scheme() == "http" && !is_loopback_url(&endpoint) {
            return Err(ModelError::Config(
                "Refusing to send vision credentials over unencrypted non-loopback HTTP endpoint. Use https://."
                    .into(),
            ));
        }
        let path = endpoint.path().trim_end_matches('/');
        let path = if path.is_empty() {
            format!("/v1/{resource}")
        } else if path.ends_with("/v1") || path.ends_with("/openai") {
            format!("{path}/{resource}")
        } else {
            path.to_owned()
        };
        endpoint.set_path(&path);
        let mut headers = HeaderMap::new();
        if let Some(key) = key {
            let mut auth = HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| ModelError::Config("Invalid vision credential".into()))?;
            auth.set_sensitive(true);
            headers.insert(AUTHORIZATION, auth);
        }
        let client = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .map_err(transport)?;
        Ok(Self {
            client,
            endpoint,
            model,
            is_gemini: false,
            reasoning_effort: None,
        })
    }

    pub async fn post(&self, body: Value) -> Result<Value, ModelError> {
        const BACKOFFS: [Duration; 2] = [Duration::from_millis(250), Duration::from_millis(700)];
        let mut attempt = 0usize;
        let mut last_http_error: Option<ModelError> = None;
        let response = loop {
            match self
                .client
                .post(self.endpoint.clone())
                .json(&body)
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => break response,
                Ok(response) => {
                    let status = response.status();
                    let code = status.as_u16();
                    let err = ModelError::Transport(format!("Vision HTTP {status}"));
                    if matches!(code, 429 | 500 | 502 | 503 | 504) && attempt < BACKOFFS.len() {
                        last_http_error = Some(err);
                        tokio::time::sleep(BACKOFFS[attempt]).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(err);
                }
                Err(err) => {
                    if err.is_connect() && self.is_loopback()
                        && let Some(prev) = last_http_error.take()
                    {
                        return Err(prev);
                    }
                    let retryable =
                        err.is_connect() || err.is_timeout() || err.is_request() || err.is_body();
                    if retryable && attempt < BACKOFFS.len() {
                        tokio::time::sleep(BACKOFFS[attempt]).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(last_http_error.take().unwrap_or_else(|| transport(err)));
                }
            }
        };
        response.json().await.map_err(|err| {
            if err.is_decode() {
                ModelError::Protocol("Invalid vision JSON".into())
            } else {
                transport(err)
            }
        })
    }

    pub async fn structured(
        &self,
        prompt: String,
        images: Vec<String>,
    ) -> Result<Value, ModelError> {
        let mut content = vec![json!({"type": "text", "text": prompt})];
        content.extend(
            images
                .into_iter()
                .map(|url| json!({"type":"image_url", "image_url":{"url":url}})),
        );
        let mut body = json!({
            "messages": [{"role":"user","content":content}],
            "response_format": {"type":"json_object"},
            "stream": false,
        });
        if !self.is_gemini {
            body["temperature"] = json!(0);
        }
        if let Some(effort) = &self.reasoning_effort {
            body["reasoning_effort"] = json!(effort);
        }
        if let Some(model) = &self.model {
            body["model"] = json!(model);
        }
        let mut response = self.post(body).await?;
        if let Some(ms) = response
            .pointer("/usage/latency_ms")
            .and_then(Value::as_f64)
            && ms.is_finite()
            && ms >= 0.
        {
            super::telemetry::record_server_latency_ms(ms);
        }
        if response.get("choices").is_none() {
            // Some local endpoints return the requested JSON object directly.
            return Ok(response);
        }
        let content = response
            .pointer_mut("/choices/0/message/content")
            .map(Value::take)
            .ok_or_else(|| ModelError::Protocol("Missing vision answer".into()))?;
        match content {
            Value::String(text) => parse_structured_text(&text),
            Value::Object(_) => Ok(content),
            Value::Array(parts) => {
                let is_content_parts = !parts.is_empty()
                    && parts
                        .iter()
                        .all(|p| p.is_object() && p.get("type").and_then(Value::as_str).is_some());
                if is_content_parts {
                    let joined: String = parts
                        .iter()
                        .filter(|p| {
                            matches!(p.get("type").and_then(Value::as_str), Some("text" | "output_text"))
                        })
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect();
                    if joined.trim().is_empty() {
                        return Err(ModelError::Protocol("Missing vision answer".into()));
                    }
                    parse_structured_text(&joined)
                } else {
                    Ok(Value::Array(parts))
                }
            }
            _ => Err(ModelError::Protocol("Missing vision answer".into())),
        }
    }
}

fn parse_structured_text(raw: &str) -> Result<Value, ModelError> {
    let text = raw.trim();
    let text = text
        .strip_prefix("<think>")
        .and_then(|body| body.split_once("</think>"))
        .map_or(text, |(_, answer)| answer.trim_start());
    let text = strip_markdown_fence(text);
    serde_json::from_str(text)
        .map_err(|_| ModelError::Protocol("Expected a JSON vision answer".into()))
}

fn strip_markdown_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(inner) = rest.strip_suffix("```") else {
        return trimmed;
    };
    let body = match inner.find('\n') {
        Some(nl) => {
            let lang = inner[..nl].trim();
            if lang.is_empty() || lang.eq_ignore_ascii_case("json") {
                &inner[nl + 1..]
            } else {
                inner
            }
        }
        None => {
            let trimmed_inner = inner.trim_start();
            if trimmed_inner.len() >= 4
                && trimmed_inner[..4].eq_ignore_ascii_case("json")
                && trimmed_inner[4..].starts_with(|c: char| c.is_whitespace() || c == '{' || c == '[')
            {
                &trimmed_inner[4..]
            } else {
                inner
            }
        }
    };
    body.trim()
}

fn transport(err: reqwest::Error) -> ModelError {
    ModelError::Transport(err.without_url().to_string())
}

pub fn png_url(frame: &RgbaImage) -> Result<String, ModelError> {
    if frame.width() == 0 || frame.height() == 0 {
        return Err(ModelError::Protocol("Cannot encode empty observation as PNG".into()));
    }
    let mut encoded = Vec::with_capacity(64 * 1024);
    PngEncoder::new_with_quality(&mut encoded, CompressionType::Fast, FilterType::Sub)
        .write_image(
            frame,
            frame.width(),
            frame.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|_| ModelError::Protocol("Cannot encode observation as PNG".into()))?;
    let mut data = String::from("data:image/png;base64,");
    STANDARD.encode_string(encoded, &mut data);
    Ok(data)
}

pub fn png_rgb_url(rgb: &RgbImage) -> Result<String, ModelError> {
    if rgb.width() == 0 || rgb.height() == 0 {
        return Err(ModelError::Protocol("Cannot encode empty observation as PNG".into()));
    }
    let mut encoded = Vec::with_capacity(64 * 1024);
    PngEncoder::new_with_quality(&mut encoded, CompressionType::Fast, FilterType::Sub)
        .write_image(rgb, rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
        .map_err(|_| ModelError::Protocol("Cannot encode observation as PNG".into()))?;
    let mut data = String::from("data:image/png;base64,");
    STANDARD.encode_string(encoded, &mut data);
    Ok(data)
}

pub fn jpeg_url(frame: &RgbaImage, quality: u8) -> Result<String, ModelError> {
    let (w, h) = frame.dimensions();
    if w == 0 || h == 0 {
        return Err(ModelError::Protocol("Cannot encode empty observation as JPEG".into()));
    }
    let src = frame.as_raw();
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in src.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut encoded = Vec::with_capacity(64 * 1024);
    JpegEncoder::new_with_quality(&mut encoded, quality)
        .encode(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|_| ModelError::Protocol("Cannot encode observation as JPEG".into()))?;
    let mut data = String::from("data:image/jpeg;base64,");
    STANDARD.encode_string(encoded, &mut data);
    Ok(data)
}

pub fn jpeg_rgb_url(rgb: &RgbImage, quality: u8) -> Result<String, ModelError> {
    if rgb.width() == 0 || rgb.height() == 0 {
        return Err(ModelError::Protocol("Cannot encode empty observation as JPEG".into()));
    }
    let mut encoded = Vec::with_capacity(64 * 1024);
    JpegEncoder::new_with_quality(&mut encoded, quality)
        .encode_image(rgb)
        .map_err(|_| ModelError::Protocol("Cannot encode observation as JPEG".into()))?;
    let mut data = String::from("data:image/jpeg;base64,");
    STANDARD.encode_string(encoded, &mut data);
    Ok(data)
}
