//! Resolve only active profiles. The parsed configuration never owns an API key.
use std::{
    collections::BTreeMap,
    env, fmt, fs,
    io::Read,
    path::Path,
    sync::{Arc, OnceLock},
};

use futures::{FutureExt, future::BoxFuture};
use serde::Deserialize;
use url::Url;
use zeroize::Zeroize;

use super::{
    Check, Ctx, ModelBundle, ModelCapabilities, ModelError, Verdict, Verify, aggregate, brain,
    motor, speech, verify,
};
pub use super::{ProfileConfig, Routes, RoutingConfig};
use crate::desktop::Rect;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct EscalationConfig {
    #[serde(default)]
    pub escalation: Option<String>,
    #[serde(default)]
    pub escalation_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoutes {
    speech: String,
    brain: String,
    motor: String,
    verify: String,
    #[serde(default)]
    escalation: Option<String>,
    #[serde(default)]
    escalation_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoutingConfig {
    routing: RawRoutes,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileConfig>,
    verify_roi: Option<Rect>,
}

fn resolve_escalation_with_env(
    primary_model: &str,
    _primary_effort: Option<&str>,
    auto_escalate: Option<&str>,
    env_model: Option<&str>,
    env_effort: Option<&str>,
) -> Option<(String, Option<String>)> {
    if auto_escalate.is_some_and(|v| {
        let lower = v.trim().to_ascii_lowercase();
        matches!(lower.as_str(), "0" | "false")
    }) {
        return None;
    }
    let primary = primary_model.trim();
    let primary_lower = primary.to_ascii_lowercase();
    let (target_model, default_effort) = if let Some(override_model) = env_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (override_model.to_owned(), None)
    } else if primary_lower == "gemini-4-helium"
        || primary_lower.contains("helium")
        || primary_lower.contains("flash-lite")
        || primary_lower.contains("mini")
    {
        ("gemini-4-hydrogen".to_owned(), Some("low".to_owned()))
    } else {
        return None;
    };
    if target_model.eq_ignore_ascii_case(primary) {
        return None;
    }
    let target_effort = env_effort
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or(default_effort);
    Some((target_model, target_effort))
}

/// Resolve an optional escalation model/effort target for stalled or failed steps.
/// Honors `DESKDIVE_AUTO_ESCALATE`, `DESKDIVE_ESCALATION_MODEL`, and
/// `DESKDIVE_ESCALATION_EFFORT`.
pub fn resolve_escalation_target(
    primary_model: &str,
    primary_effort: Option<&str>,
) -> Option<(String, Option<String>)> {
    let auto = env::var("DESKDIVE_AUTO_ESCALATE").ok();
    let model = env::var("DESKDIVE_ESCALATION_MODEL").ok();
    let effort = env::var("DESKDIVE_ESCALATION_EFFORT").ok();
    resolve_escalation_with_env(
        primary_model,
        primary_effort,
        auto.as_deref(),
        model.as_deref(),
        effort.as_deref(),
    )
}

const MAX_ENV_FILE_BYTES: u64 = 64 * 1024;

#[cfg(unix)]
const O_NOFOLLOW: i32 = {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        0x0100
    }
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    {
        0o100000
    }
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "x86", target_arch = "riscv64")
    ))]
    {
        0o400000
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        all(
            target_os = "linux",
            any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64"
            )
        )
    )))]
    {
        0
    }
};

static VOICE_NAME_OVERRIDE: OnceLock<String> = OnceLock::new();

pub fn set_voice_name_override(name: String) {
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        let _ = VOICE_NAME_OVERRIDE.set(trimmed.to_owned());
    }
}

pub fn voice_name_override() -> Option<&'static str> {
    VOICE_NAME_OVERRIDE.get().map(String::as_str)
}

/// Local observations, direct coordinates and OS checks work without credentials.
impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            routing: Routes {
                speech: "disabled".into(),
                brain: "disabled".into(),
                motor: "direct".into(),
                verify: "os".into(),
            },
            profiles: BTreeMap::new(),
            verify_roi: None,
        }
    }
}

impl RoutingConfig {
    /// Prefer duplex speech for voice sessions and fast chat for typed commands.
    pub fn interactive(text_only: bool) -> Self {
        let mut config = Self::default();
        for (name, adapter) in [
            ("fast", "deepseek-chat"),
            ("hydrogen", "gemini"),
            ("live", "gemini-live"),
            ("grounder", "gemini-grounding"),
        ] {
            let profile = ProfileConfig::new(adapter);
            if profile.credential_env().is_some_and(credential_present) {
                config.profiles.insert(name.into(), profile);
            }
        }
        if config.profiles.contains_key("grounder") {
            config.routing.motor = "grounder".into();
        }
        if config.profiles.contains_key("live") && !text_only {
            config.routing.brain = "live".into();
            config.routing.speech = "passthrough".into();
        } else if config.profiles.contains_key("hydrogen") {
            config.routing.brain = "hydrogen".into();
        } else if config.profiles.contains_key("fast") {
            config.routing.brain = "fast".into();
        } else if config.profiles.contains_key("live") {
            config.routing.brain = "live".into();
        }
        config
    }

    pub fn default_user_config() -> Option<std::path::PathBuf> {
        let path = env::home_dir()?.join(".config/deskdive/config.toml");
        path.is_file().then_some(path)
    }

    /// Parse routing TOML plus optional `[routing].escalation` / `escalation_effort`
    /// without mutating `Routes` (100% backward-compatible with existing configs).
    pub fn from_toml_with_escalation(source: &str) -> Result<(Self, EscalationConfig), ModelError> {
        // toml::de::Error includes the offending line, which may contain a literal key.
        let raw: RawRoutingConfig = toml::from_str(source).map_err(|error: toml::de::Error| {
            let line = error
                .span()
                .map_or(1, |s| source[..s.start].matches('\n').count() + 1);
            ModelError::Config(format!("Routing TOML error near line {line}"))
        })?;
        let escalation = EscalationConfig {
            escalation: raw
                .routing
                .escalation
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            escalation_effort: raw
                .routing
                .escalation_effort
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
        };
        let config = Self {
            routing: Routes {
                speech: raw.routing.speech,
                brain: raw.routing.brain,
                motor: raw.routing.motor,
                verify: raw.routing.verify,
            },
            profiles: raw.profiles,
            verify_roi: raw.verify_roi,
        };
        for profile in config.profiles.values() {
            validate(profile)?;
        }
        if config
            .verify_roi
            .is_some_and(|r| r.width == 0 || r.height == 0)
        {
            return Err(ModelError::Config(
                "Verification region must have positive dimensions".into(),
            ));
        }
        Ok((config, escalation))
    }

    pub fn from_toml_str(source: &str) -> Result<Self, ModelError> {
        Self::from_toml_with_escalation(source).map(|(cfg, _)| cfg)
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ModelError> {
        let source = fs::read_to_string(path)
            .map_err(|e| ModelError::Config(format!("Cannot read routing file ({})", e.kind())))?;
        Self::from_toml_str(&source)
    }

    fn profile(&self, name: &str) -> Result<ProfileConfig, ModelError> {
        match name {
            "disabled" | "passthrough" | "direct" | "os" => Ok(ProfileConfig::new(name)),
            _ => self
                .profiles
                .get(name)
                .cloned()
                .ok_or_else(|| ModelError::Config(format!("Unknown model profile '{name}'"))),
        }
    }
}

fn validate(profile: &ProfileConfig) -> Result<(), ModelError> {
    if let Some(name) = &profile.api_key_env
        && (name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()))
    {
        return Err(ModelError::Config(
            "Expected an environment variable name".into(),
        ));
    }
    if let Some(endpoint) = &profile.endpoint {
        brain::transport::parse_endpoint(endpoint)?;
    }
    Ok(())
}

struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

fn trim_bom_ws(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn parse_dotenv_value(raw: &str) -> Option<&str> {
    let value = trim_bom_ws(raw);
    if value.is_empty() {
        return Some("");
    }
    if let Some(rest) = value.strip_prefix('\'') {
        let end = rest.find('\'')?;
        let trailing = trim_bom_ws(&rest[end + 1..]);
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        return Some(&rest[..end]);
    }
    if let Some(rest) = value.strip_prefix('"') {
        let mut escaped = false;
        let mut end = None;
        for (idx, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                end = Some(idx);
                break;
            }
        }
        let end = end?;
        let trailing = trim_bom_ws(&rest[end + 1..]);
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        return Some(&rest[..end]);
    }
    let without_comment = match value.find('#') {
        Some(pos) => &value[..pos],
        None => value,
    };
    Some(trim_bom_ws(without_comment))
}

fn file_value(source: &str, variable: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for raw_line in source.lines() {
        let line = trim_bom_ws(raw_line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = if let Some(rest) = line.strip_prefix("export")
            && rest.chars().next().is_some_and(|c| c.is_ascii_whitespace())
        {
            trim_bom_ws(rest)
        } else {
            line
        };
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        if trim_bom_ws(key) != variable {
            continue;
        }
        let Some(parsed) = parse_dotenv_value(raw_value) else {
            continue;
        };
        let trimmed = trim_bom_ws(parsed);
        if let Some(mut prev) = found.take() {
            prev.zeroize();
        }
        if !trimmed.is_empty() {
            found = Some(trimmed.to_owned());
        }
    }
    found
}

impl ProfileConfig {
    fn new(adapter: &str) -> Self {
        Self {
            adapter: adapter.into(),
            model: None,
            endpoint: None,
            api_key_env: None,
            thinking: None,
            reasoning_effort: None,
        }
    }

    /// The same source name is used by the client and by diagnostics.
    pub fn credential_env(&self) -> Option<&str> {
        if let Some(variable) = self.api_key_env.as_deref() {
            return Some(variable);
        }
        let official_host = |expected: &str| {
            self.endpoint.as_deref().is_none_or(|url| {
                Url::parse(url).is_ok_and(|u| {
                    matches!(u.scheme(), "https" | "wss")
                        && u.host_str()
                            .is_some_and(|host| host.eq_ignore_ascii_case(expected))
                })
            })
        };
        Some(match self.adapter.as_str() {
            // Never send default provider keys to a custom third-party host;
            // custom endpoints must opt in via an explicit api_key_env.
            "deepseek-chat" if official_host("api.deepseek.com") => "DEEPSEEK_API_KEY",
            "gemini" | "gemini-chat" | "gemini-live" | "gemini-grounding"
                if official_host("generativelanguage.googleapis.com") =>
            {
                "GEMINI_API_KEY"
            }
            "anthropic" if official_host("api.anthropic.com") => "ANTHROPIC_API_KEY",
            "cerebras" if official_host("api.cerebras.ai") => "CEREBRAS_API_KEY",
            "aggregate" => "DESKDIVE_ROUTER_KEY",
            // Compatible local servers commonly run without authentication.
            // Never send the default OpenAI key to a custom compatible host.
            "openai-compat"
            | "openai-responses"
            | "openai-transcription"
            | "openai-transcribe"
            | "openai-stt"
                if official_host("api.openai.com") =>
            {
                "OPENAI_API_KEY"
            }
            _ => return None,
        })
    }

    pub fn endpoint_url(&self) -> Result<&str, ModelError> {
        self.endpoint
            .as_deref()
            .or(match self.adapter.as_str() {
                "deepseek-chat" => Some("https://api.deepseek.com"),
                "gemini" | "gemini-chat" | "gemini-grounding" => {
                    Some("https://generativelanguage.googleapis.com/v1beta/openai")
                }
                "gemini-live" => Some("wss://generativelanguage.googleapis.com"),
                "openai-compat"
                | "openai-responses"
                | "openai-transcription"
                | "openai-transcribe"
                | "openai-stt" => Some("https://api.openai.com/v1"),
                "anthropic" => Some("https://api.anthropic.com/v1"),
                "cerebras" => Some("https://api.cerebras.ai/v1"),
                "ollama" => Some("http://127.0.0.1:11434"),
                "vla-msgpack" => Some("ws://127.0.0.1:8765/ws"),
                "systemone" | "os_then_vlx" => Some("http://127.0.0.1:8000/v1/systemone"),
                _ => None,
            })
            .ok_or_else(|| ModelError::Config("A model endpoint is required".into()))
    }
}

fn is_regular_non_reparse_file(meta: &fs::Metadata) -> bool {
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

fn read_env_file(path: &Path, variable: &str) -> Option<String> {
    let link_meta = fs::symlink_metadata(path).ok()?;
    if !is_regular_non_reparse_file(&link_meta) || link_meta.len() > MAX_ENV_FILE_BYTES {
        tracing::warn!(
            "Skipping ~/.config/deskdive/env: must be a regular file <= 64 KiB"
        );
        return None;
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if O_NOFOLLOW != 0 {
            opts.custom_flags(O_NOFOLLOW);
        }
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !is_regular_non_reparse_file(&meta) || meta.len() > MAX_ENV_FILE_BYTES {
        tracing::warn!(
            "Skipping ~/.config/deskdive/env: must be a regular file <= 64 KiB"
        );
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            tracing::warn!(
                "Skipping ~/.config/deskdive/env: permissions are too permissive (expected 0600)"
            );
            return None;
        }
    }
    let mut buf = Vec::new();
    if file
        .take(MAX_ENV_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() as u64 > MAX_ENV_FILE_BYTES
    {
        buf.zeroize();
        return None;
    }
    let mut source = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) => {
            let mut bytes = err.into_bytes();
            bytes.zeroize();
            return None;
        }
    };
    let value = file_value(&source, variable);
    source.zeroize();
    value
}

fn secret(variable: &str) -> Option<Secret> {
    if let Ok(mut value) = env::var(variable) {
        if !value.trim().is_empty() {
            return Some(Secret(value));
        }
        value.zeroize();
    }
    let home = env::home_dir()?;
    let path = home.join(".config/deskdive/env");
    read_env_file(&path, variable).map(Secret)
}

pub fn credential_present(variable: &str) -> bool {
    secret(variable).is_some()
}

/// Test the same network path as the WebSocket transport without sending a request.
pub async fn endpoint_reachable(url: &Url) -> bool {
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            brain::transport::connect_tcp(url)
        )
        .await,
        Ok(Ok(_))
    )
}

fn resolve_key(name: &str, profile: &ProfileConfig) -> Result<Option<Secret>, ModelError> {
    let Some(variable) = profile.credential_env() else {
        return Ok(None);
    };
    secret(variable)
        .map(Some)
        .ok_or_else(|| ModelError::MissingEnv {
            variable: variable.into(),
            profile: name.into(),
        })
}

struct DisabledVerify;

impl Verify for DisabledVerify {
    fn assess(&self, _ctx: Ctx, _check: Check) -> BoxFuture<'static, Result<Verdict, ModelError>> {
        async {
            Ok(Verdict::Uncertain {
                reason: "Verification disabled".into(),
            })
        }
        .boxed()
    }
}

struct Selected {
    profile: ProfileConfig,
    key: Option<Secret>,
    gateway: Option<ModelBundle>,
}

impl Selected {
    fn key(&self) -> Option<&str> {
        self.key.as_ref().map(|key| key.0.as_str())
    }
}

/// Resolve credentials and construct each selected gateway once. A caller
/// can build a replacement bundle before dropping the currently active one.
pub fn build_models(config: &RoutingConfig) -> Result<ModelBundle, ModelError> {
    let routes = &config.routing;
    let mut active = BTreeMap::new();
    for name in [&routes.speech, &routes.brain, &routes.motor, &routes.verify] {
        if active.contains_key(name) {
            continue;
        }
        let profile = config.profile(name)?;
        validate(&profile)?;
        let key = resolve_key(name, &profile)?;
        let gateway = if profile.adapter == "aggregate" {
            Some(aggregate::build(
                &profile,
                key.as_ref().map(|k| k.0.as_str()),
            )?)
        } else {
            None
        };
        active.insert(
            name,
            Selected {
                profile,
                key,
                gateway,
            },
        );
    }
    let speech_route = &active[&routes.speech];
    let brain_route = &active[&routes.brain];
    let motor_route = &active[&routes.motor];
    let verify_route = &active[&routes.verify];
    if config.verify_roi.is_some()
        && matches!(
            verify_route.profile.adapter.as_str(),
            "aggregate" | "disabled"
        )
    {
        return Err(ModelError::Config(
            "A verification region requires a local verification policy".into(),
        ));
    }

    let motor_mode = match motor_route.profile.adapter.as_str() {
        "direct" => brain::MotorMode::Direct,
        "openai-grounding" | "gemini-grounding" | "vla-msgpack" => brain::MotorMode::Grounded,
        _ => brain::MotorMode::Unspecified,
    };
    let live = matches!(
        brain_route.profile.adapter.as_str(),
        "gemini-live" | "aggregate"
    );
    Ok(ModelBundle {
        speech: match &speech_route.gateway {
            Some(g) => g.speech.clone(),
            // One duplex Live session must receive the actual microphone PCM.
            // A second Live socket would feed its spoken replies into the first.
            None if routes.speech == routes.brain
                && brain_route.profile.adapter == "gemini-live" =>
            {
                Arc::new(speech::Passthrough)
            }
            None => speech::build(&speech_route.profile, speech_route.key())?,
        },
        brain: match &brain_route.gateway {
            Some(g) => g.brain.clone(),
            None => brain::build_with_motor(&brain_route.profile, brain_route.key(), motor_mode)?,
        },
        motor: match &motor_route.gateway {
            Some(g) => g.motor.clone(),
            None => motor::build(&motor_route.profile, motor_route.key())?,
        },
        verify: match &verify_route.gateway {
            Some(g) => g.verify.clone(),
            None if verify_route.profile.adapter == "disabled" => Arc::new(DisabledVerify),
            None => {
                if let Some(roi) = config.verify_roi {
                    verify::build_with_roi(&verify_route.profile, verify_route.key(), roi)?
                } else {
                    verify::build(&verify_route.profile, verify_route.key())?
                }
            }
        },
        capabilities: ModelCapabilities {
            speech_input: speech_route.profile.adapter != "disabled",
            brain_audio_input: live,
            brain_audio_output: live,
            brain_video: live,
            continuous_motor: matches!(
                motor_route.profile.adapter.as_str(),
                "vla-msgpack" | "aggregate"
            ),
            visual_verification: !matches!(
                verify_route.profile.adapter.as_str(),
                "disabled" | "os"
            ),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_credentials_are_redacted() {
        assert_eq!(format!("{:?}", Secret("hidden".into())), "[REDACTED]");
    }

    #[test]
    fn file_value_handles_windows_utf8_bom() {
        let with_bom = "\u{feff}GEMINI_API_KEY=test_value\r\n";
        assert_eq!(
            file_value(with_bom, "GEMINI_API_KEY").as_deref(),
            Some("test_value")
        );
    }

    #[test]
    fn file_value_supports_dotenv_overrides_exports_quotes_and_inline_comments() {
        let env_src = "\
# GEMINI_API_KEY=commented_out\n\
GEMINI_API_KEY=first_value # trailing comment\n\
export\tGEMINI_API_KEY=\"second#value\" # comment after quote\n\
SINGLE='single#val' # comment\n\
UNQUOTED=plain_val   # inline comment\n\
OVERRIDE=old\n\
OVERRIDE=new\n";
        assert_eq!(
            file_value(env_src, "GEMINI_API_KEY").as_deref(),
            Some("second#value")
        );
        assert_eq!(file_value(env_src, "SINGLE").as_deref(), Some("single#val"));
        assert_eq!(
            file_value(env_src, "UNQUOTED").as_deref(),
            Some("plain_val")
        );
        assert_eq!(file_value(env_src, "OVERRIDE").as_deref(), Some("new"));
    }

    #[test]
    fn toml_backward_compatibility_and_escalation_fields() {
        let legacy = "\
[routing]\n\
speech = \"disabled\"\n\
brain = \"disabled\"\n\
motor = \"direct\"\n\
verify = \"os\"\n";
        let (cfg, esc) = RoutingConfig::from_toml_with_escalation(legacy).unwrap();
        assert_eq!(cfg.routing.brain, "disabled");
        assert_eq!(esc, EscalationConfig::default());

        let with_esc = "\
[routing]\n\
speech = \"disabled\"\n\
brain = \"helium\"\n\
motor = \"direct\"\n\
verify = \"os\"\n\
escalation = \"hydrogen\"\n\
escalation_effort = \"low\"\n\
[profiles.helium]\n\
adapter = \"gemini\"\n\
model = \"gemini-4-helium\"\n";
        let (cfg2, esc2) = RoutingConfig::from_toml_with_escalation(with_esc).unwrap();
        assert_eq!(cfg2.routing.brain, "helium");
        assert_eq!(esc2.escalation.as_deref(), Some("hydrogen"));
        assert_eq!(esc2.escalation_effort.as_deref(), Some("low"));
        assert!(RoutingConfig::from_toml_str(with_esc).is_ok());

        let unknown = format!("{legacy}bogus_field = true\n");
        assert!(RoutingConfig::from_toml_str(&unknown).is_err());
    }

    #[test]
    fn resolve_escalation_target_defaults_and_overrides() {
        assert_eq!(
            resolve_escalation_with_env("gemini-4-helium", Some("none"), None, None, None),
            Some(("gemini-4-hydrogen".into(), Some("low".into())))
        );
        assert_eq!(
            resolve_escalation_with_env("gemini-2.5-flash-lite", None, None, None, None),
            Some(("gemini-4-hydrogen".into(), Some("low".into())))
        );
        assert_eq!(
            resolve_escalation_with_env("gpt-4o-mini", None, None, None, None),
            Some(("gemini-4-hydrogen".into(), Some("low".into())))
        );
        assert_eq!(
            resolve_escalation_with_env("gemini-4-hydrogen", Some("low"), None, None, None),
            None
        );
        assert_eq!(
            resolve_escalation_with_env("gemini-4-helium", None, Some("0"), None, None),
            None
        );
        assert_eq!(
            resolve_escalation_with_env("gemini-4-helium", None, Some("false"), None, None),
            None
        );
        assert_eq!(
            resolve_escalation_with_env(
                "claude-sonnet-4-5",
                None,
                None,
                Some("claude-opus-4"),
                Some("medium"),
            ),
            Some(("claude-opus-4".into(), Some("medium".into())))
        );
        // Same target as primary returns None.
        assert_eq!(
            resolve_escalation_with_env(
                "gemini-4-hydrogen",
                None,
                None,
                Some("gemini-4-hydrogen"),
                None,
            ),
            None
        );
    }
}
