//! Append-only local session diagnostics (~/.config/deskdive/logs/session.jsonl).
//! Never records API keys, headers, raw audio samples, or raw image bytes.
//! Automatically rotates at 2 MB and scrubs accidental credential patterns before writing.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

static LOG_FILE: OnceLock<Option<Mutex<(PathBuf, fs::File)>>> = OnceLock::new();

pub fn log_path() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".config/deskdive/logs/session.jsonl"))
}

fn open_append(path: &PathBuf) -> Option<fs::File> {
    fs::create_dir_all(path.parent()?).ok()?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

fn writer() -> Option<&'static Mutex<(PathBuf, fs::File)>> {
    LOG_FILE
        .get_or_init(|| {
            let path = log_path()?;
            let file = open_append(&path)?;
            Some(Mutex::new((path, file)))
        })
        .as_ref()
}

/// Scrub accidental API keys, tokens, or bearer headers from log strings before persisting.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    const PREFIXES: &[&str] = &[
        "AIza",
        "sk-",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "Bearer ",
        "bearer ",
    ];
    while !rest.is_empty() {
        let mut earliest: Option<(usize, &str)> = None;
        for &p in PREFIXES {
            if let Some(pos) = rest.find(p) {
                if earliest.is_none_or(|(best, _)| pos < best) {
                    earliest = Some((pos, p));
                }
            }
        }
        let Some((pos, prefix)) = earliest else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let after_prefix = &rest[pos + prefix.len()..];
        let token_len = after_prefix
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            .count();
        if token_len >= 12 {
            out.push_str("[REDACTED_SECRET]");
            rest = &after_prefix[token_len..];
        } else {
            out.push_str(prefix);
            rest = after_prefix;
        }
    }
    out
}

fn redact_value(value: Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_secrets(&s)),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, redact_value(v)))
                .collect(),
        ),
        other => other,
    }
}

pub fn record(event: &str, details: Value) {
    let Some(lock) = writer() else {
        return;
    };
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let entry = json!({
        "ts_ms": ts_ms,
        "event": event,
        "details": redact_value(details),
    });
    if let Ok(line) = serde_json::to_string(&entry)
        && let Ok(mut guard) = lock.lock()
    {
        if guard.1.metadata().is_ok_and(|m| m.len() >= MAX_LOG_BYTES) {
            let rotated = guard.0.with_extension("jsonl.1");
            let _ = fs::rename(&guard.0, &rotated);
            if let Some(fresh) = open_append(&guard.0) {
                guard.1 = fresh;
            }
        }
        let _ = writeln!(guard.1, "{line}");
        let _ = guard.1.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pentest_redacts_api_keys_and_bearer_tokens_in_logs() {
        let raw = "Key AIzaSyTestKey1234567890ABCDEF and sk-proj-1234567890abcdef and ghp_1234567890abcdef1234 and Bearer eyJhbGciOiJIUzI1NiJ9.payload";
        let scrubbed = redact_secrets(raw);
        assert!(!scrubbed.contains("AIzaSyTestKey"));
        assert!(!scrubbed.contains("sk-proj-123456"));
        assert!(!scrubbed.contains("ghp_123456"));
        assert!(!scrubbed.contains("eyJhbGciOi"));
        assert!(scrubbed.contains("[REDACTED_SECRET]"));
    }
}
