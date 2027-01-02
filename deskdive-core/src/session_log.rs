//! Append-only local session diagnostics (~/.config/deskdive/logs/session.jsonl).
//! Never records API keys, headers, raw audio samples, or raw image bytes.
//! Automatically rotates at 2 MB and scrubs accidental credential patterns before writing.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024;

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

static LOG_FILE: OnceLock<Option<Mutex<(PathBuf, Option<fs::File>)>>> = OnceLock::new();

pub fn log_path() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".config/deskdive/logs/session.jsonl"))
}

fn is_not_reparse_point(_meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return _meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn is_safe_regular_or_missing(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_file() && is_not_reparse_point(&meta),
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

fn ensure_log_dir(dir: &Path) -> Option<()> {
    fs::create_dir_all(dir).ok()?;
    let meta = fs::symlink_metadata(dir).ok()?;
    if !meta.file_type().is_dir() || !is_not_reparse_point(&meta) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Some(())
}

fn open_log(path: &Path, truncate: bool) -> Option<fs::File> {
    ensure_log_dir(path.parent()?)?;
    if !is_safe_regular_or_missing(path) {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.create(true);
    if truncate {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        if O_NOFOLLOW != 0 {
            opts.custom_flags(O_NOFOLLOW);
        }
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_file() || !is_not_reparse_point(&meta) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Some(file)
}

fn writer() -> Option<&'static Mutex<(PathBuf, Option<fs::File>)>> {
    LOG_FILE
        .get_or_init(|| {
            let path = log_path()?;
            let file = open_log(&path, false)?;
            Some(Mutex::new((path, Some(file))))
        })
        .as_ref()
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
}

fn is_query_value_byte(b: u8) -> bool {
    !b.is_ascii_whitespace()
        && !matches!(
            b,
            b'&' | b'#' | b'"' | b'\'' | b')' | b'>' | b']' | b'}' | b';'
        )
}

fn scrub_pem_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..start]);
        let after_begin = &rest[start + "-----BEGIN ".len()..];
        if let Some(end_marker) = after_begin.find("-----END ") {
            let tail = &after_begin[end_marker + "-----END ".len()..];
            if let Some(close) = tail.find("-----") {
                out.push_str("[REDACTED_PEM]");
                rest = &tail[close + "-----".len()..];
                continue;
            }
        }
        // Truncated PEM header without matching END block: redact through header/body tail.
        out.push_str("[REDACTED_PEM]");
        if let Some(nl) = after_begin.find('\n') {
            rest = &after_begin[nl..];
        } else {
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

fn trim_key_quotes(mut s: &str) -> &str {
    loop {
        if let Some(rest) = s.strip_prefix("\\\"").or_else(|| s.strip_prefix("\\'")) {
            s = rest;
        } else if let Some(rest) = s.strip_prefix(['"', '\'']) {
            s = rest;
        } else {
            return s;
        }
    }
}

fn skip_quoted(s: &str, quote: u8, escaped_delim: bool) -> &str {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == quote {
            let mut bs = 0;
            while bs < i && bytes[i - 1 - bs] == b'\\' {
                bs += 1;
            }
            if escaped_delim {
                if bs % 2 == 0 {
                    // Unescaped outer delimiter (e.g. closing Rust Debug quote).
                    return &s[i..];
                }
                if bs % 4 == 1 {
                    return &s[i + 1..];
                }
            } else if bs % 2 == 0 {
                return &s[i + 1..];
            }
        }
        i += 1;
    }
    ""
}

fn skip_value(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("\\\"") {
        return skip_quoted(rest, b'"', true);
    }
    if let Some(rest) = s.strip_prefix("\\'") {
        return skip_quoted(rest, b'\'', true);
    }
    if let Some(quote @ ('"' | '\'' | '`')) = s.chars().next() {
        return skip_quoted(&s[1..], quote as u8, false);
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["bearer ", "basic "] {
        if lower.starts_with(scheme) {
            let mut val_start = scheme.len();
            while val_start < s.len() && matches!(s.as_bytes()[val_start], b' ' | b'\t') {
                val_start += 1;
            }
            let mut val_end = val_start;
            while val_end < s.len() && is_token_byte(s.as_bytes()[val_end]) {
                val_end += 1;
            }
            if val_end > val_start {
                return &s[val_end..];
            }
        }
    }
    let end = s
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '&' | ';' | ',' | ')' | ']' | '}' | '"' | '\'')
        })
        .unwrap_or(s.len());
    &s[end..]
}

fn scrub_kv_secrets(input: &str) -> String {
    // Sorted longest-first so compound keys (e.g. x-api-key, access_token) match before key/token.
    const KEYS: &[&str] = &[
        "x-goog-api-key",
        "authorization",
        "client_secret",
        "refresh_token",
        "access_token",
        "private_key",
        "set-cookie",
        "auth_token",
        "x-api-key",
        "id_token",
        "password",
        "api_key",
        "apikey",
        "cookie",
        "passwd",
        "secret",
        "token",
        "pwd",
        "key",
    ];
    let mut clean = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        let bytes = rest.as_bytes();
        let mut matched: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < bytes.len() {
            let prev_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || matches!(bytes[i - 1], b'_' | b'-'));
            if prev_ok {
                for &key in KEYS {
                    if lower[i..].starts_with(key) {
                        let after = &rest[i + key.len()..];
                        let after_key_ok = after
                            .as_bytes()
                            .first()
                            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_' && *b != b'-');
                        if !after_key_ok {
                            continue;
                        }
                        let assignment = trim_key_quotes(after).trim_start_matches([' ', '\t']);
                        if assignment.starts_with(['=', ':']) {
                            let val_ws_trimmed = assignment[1..].trim_start_matches([' ', '\t']);
                            if !val_ws_trimmed.is_empty()
                                && !val_ws_trimmed.starts_with(['\r', '\n'])
                            {
                                matched = Some((i, i + key.len()));
                                break;
                            }
                        }
                    }
                }
                if matched.is_some() {
                    break;
                }
            }
            let ch = rest[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
        let Some((_key_start, key_end)) = matched else {
            clean.push_str(rest);
            break;
        };
        let after = &rest[key_end..];
        let trimmed_quotes = trim_key_quotes(after);
        let after_ws = trimmed_quotes.trim_start_matches([' ', '\t']);
        let sep_offset = rest.len() - after_ws.len();
        clean.push_str(&rest[..sep_offset + 1]);
        let raw_value = &rest[sep_offset + 1..];
        let value = raw_value.trim_start_matches([' ', '\t']);
        let ws_len = raw_value.len() - value.len();
        clean.push_str(&raw_value[..ws_len]);
        clean.push_str("[REDACTED_SECRET]");
        rest = skip_value(value);
    }
    clean
}

fn scrub_auth_schemes(input: &str) -> String {
    const SCHEMES: &[(&str, bool)] = &[
        ("bearer ", false),
        ("basic ", false),
        ("token ", true),
    ];
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut i = 0;
    while i < bytes.len() {
        let mut matched: Option<(usize, bool)> = None;
        let at_word_boundary =
            i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if at_word_boundary {
            for &(scheme, strict) in SCHEMES {
                if lower[i..].starts_with(scheme) {
                    matched = Some((scheme.len(), strict));
                    break;
                }
            }
        }
        if let Some((scheme_len, strict)) = matched {
            let mut val_start = i + scheme_len;
            while val_start < bytes.len() && bytes[val_start] == b' ' {
                val_start += 1;
            }
            let mut val_end = val_start;
            while val_end < bytes.len() && is_token_byte(bytes[val_end]) {
                val_end += 1;
            }
            let tok = &input[val_start..val_end];
            let has_non_alpha = tok
                .bytes()
                .any(|b| b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'='));
            let redact = if strict {
                tok.len() >= 12 || (tok.len() >= 8 && has_non_alpha)
            } else {
                tok.len() >= 4
            };
            if redact {
                out.push_str("[REDACTED_SECRET]");
                i = val_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn scrub_query_secrets(input: &str) -> String {
    const PARAMS: &[&str] = &[
        "access_token=",
        "api_key=",
        "password=",
        "secret=",
        "token=",
        "key=",
    ];
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let lower = input.to_ascii_lowercase();
    let mut i = 0;
    while i < bytes.len() {
        let valid_boundary = i == 0
            || matches!(
                bytes[i - 1],
                b'?' | b'&' | b';' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b'(' | b'['
            );
        let mut matched_len = None;
        if valid_boundary {
            for &param in PARAMS {
                if lower[i..].starts_with(param) {
                    matched_len = Some(param.len());
                    break;
                }
            }
        }
        if let Some(plen) = matched_len {
            let val_start = i + plen;
            let mut val_end = val_start;
            while val_end < bytes.len() && is_query_value_byte(bytes[val_end]) {
                val_end += 1;
            }
            if val_end > val_start {
                out.push_str(&input[i..val_start]);
                out.push_str("[REDACTED_SECRET]");
                i = val_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Scrub accidental API keys, tokens, PEM blocks, JWTs, query secrets, or bearer
/// headers from log strings before persisting.
pub fn redact_secrets(input: &str) -> String {
    let stage1 = scrub_pem_blocks(input);
    let stage2 = scrub_kv_secrets(&stage1);
    let stage3 = scrub_auth_schemes(&stage2);
    let stage4 = scrub_query_secrets(&stage3);

    let mut out = String::with_capacity(stage4.len());
    let mut rest = stage4.as_str();
    const PREFIXES: &[&str] = &[
        "AIza",
        "sk-",
        "csk-",
        "gsk_",
        "ya29.",
        "AKIA",
        "ASIA",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "hf_",
        "xoxb-",
        "xoxp-",
        "eyJ",
    ];
    while !rest.is_empty() {
        let mut earliest: Option<(usize, &str)> = None;
        for &p in PREFIXES {
            if let Some(pos) = rest.find(p)
                && earliest.is_none_or(|(best, _)| pos < best)
            {
                earliest = Some((pos, p));
            }
        }
        let Some((pos, prefix)) = earliest else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let after_prefix = &rest[pos + prefix.len()..];
        let token_len = after_prefix.bytes().take_while(|&b| is_token_byte(b)).count();
        let token = &after_prefix[..token_len];
        let is_jwt = prefix == "eyJ";
        let redact = if is_jwt {
            token_len >= 12 && token.contains('.')
        } else {
            token_len >= 12
        };
        if redact {
            out.push_str("[REDACTED_SECRET]");
            rest = &after_prefix[token_len..];
        } else {
            out.push_str(prefix);
            rest = after_prefix;
        }
    }
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "authorization"
            | "cookie"
            | "set-cookie"
            | "x-api-key"
            | "x-goog-api-key"
            | "api_key"
            | "apikey"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "bearer"
            | "secret"
            | "client_secret"
            | "password"
            | "passwd"
            | "pwd"
            | "private_key"
            | "credential"
            | "credentials"
    ) || k.ends_with("_api_key")
        || k.ends_with("_token")
        || k.ends_with("_secret")
        || k.ends_with("_password")
        || k.ends_with("_private_key")
        || k.ends_with("_credential")
        || k.ends_with("_credentials")
        || k.contains("api_key")
        || k.contains("apikey")
        || k.contains("secret")
        || k.contains("password")
        || k.contains("private_key")
}

fn redact_value(value: Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_secrets(&s)),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    if is_sensitive_key(&k) && !v.is_null() {
                        (k, Value::String("[REDACTED_SECRET]".into()))
                    } else {
                        (k, redact_value(v))
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

fn bounded_line(ts_ms: u64, event: &str, line: String) -> String {
    if line.len() <= MAX_LINE_BYTES {
        return line;
    }
    let event_short: String = redact_secrets(event).chars().take(128).collect();
    json!({
        "ts_ms": ts_ms,
        "event": event_short,
        "truncated": true,
        "original_bytes": line.len(),
    })
    .to_string()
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
        "event": redact_secrets(event),
        "details": redact_value(details),
    });
    if let Ok(raw_line) = serde_json::to_string(&entry)
        && let Ok(mut guard) = lock.lock()
    {
        let line = bounded_line(ts_ms, event, raw_line);
        if guard.1.is_none() {
            guard.1 = open_log(&guard.0, false);
        }
        let needs_rotate = guard
            .1
            .as_ref()
            .is_some_and(|f| f.metadata().is_ok_and(|m| m.len() >= MAX_LOG_BYTES));
        if needs_rotate {
            // Close active handle BEFORE rename so Windows never fails with ERROR_SHARING_VIOLATION.
            guard.1 = None;
            let rotated = guard.0.with_extension("jsonl.1");
            let rotated_ok = is_safe_regular_or_missing(&guard.0)
                && is_safe_regular_or_missing(&rotated)
                && fs::rename(&guard.0, &rotated).is_ok();
            guard.1 = if rotated_ok {
                open_log(&guard.0, false)
            } else {
                // If rename fails (e.g. transient lock or unsafe target), truncate cleanly
                // instead of looping past MAX_LOG_BYTES forever.
                open_log(&guard.0, true)
            };
        }
        if let Some(file) = guard.1.as_mut() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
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

    #[test]
    fn redacts_extended_secrets_pem_jwt_query_and_json_keys() {
        let raw = "BEARER dG9rZW4rMS8yPT0= BASIC YWRtaW46cGFzc3dvcmQ= token gho_1234567890abcdef \
                   csk-1234567890abcdef gsk_1234567890abcdef ya29.a0AfH6SMB1234567890 \
                   AKIAIOSFODNN7EXAMPLE ASIAIOSFODNN7EXAMPLE glpat-1234567890abcdef hf_1234567890abcdef \
                   eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.sig \
                   https://api.example/v1?api_key=mysecret&access_token=tok123&password=pw1 \
                   -----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBg==\n-----END PRIVATE KEY-----";
        let scrubbed = redact_secrets(raw);
        for leaked in [
            "dG9rZW4rMS8yPT0=",
            "YWRtaW46cGFzc3dvcmQ=",
            "gho_123456",
            "csk-123456",
            "gsk_123456",
            "ya29.a0AfH6",
            "AKIAIOSFODNN7EXAMPLE",
            "ASIAIOSFODNN7EXAMPLE",
            "glpat-123456",
            "hf_123456",
            "eyJhbGciOi",
            "mysecret",
            "tok123",
            "pw1",
            "MIIEvQIBADANBg==",
        ] {
            assert!(!scrubbed.contains(leaked), "leaked {leaked} in: {scrubbed}");
        }
        assert!(scrubbed.contains("[REDACTED_PEM]"));

        let obj = redact_value(json!({
            "authorization": "raw-auth",
            "x-api-key": "raw-x-key",
            "api_key": "raw-api-key",
            "nested": {"password": "pw", "safe": "ok"}
        }));
        assert_eq!(obj["authorization"], "[REDACTED_SECRET]");
        assert_eq!(obj["x-api-key"], "[REDACTED_SECRET]");
        assert_eq!(obj["api_key"], "[REDACTED_SECRET]");
        assert_eq!(obj["nested"]["password"], "[REDACTED_SECRET]");
        assert_eq!(obj["nested"]["safe"], "ok");
    }

    #[test]
    fn escaped_json_keys_and_escaped_quotes_inside_values_stay_redacted() {
        for input in [
            r#"Error("{\"api_key\":\"canary\",\"status\":401}")"#,
            r#"Error("{\"password\":\"a\\\"canary\",\"status\":401}")"#,
            r#"Error("{\"token\":\"Bearer canary\",\"status\":401}")"#,
            "Error(\"{\\\"authorization\\\":\\\"Bearer canary\\\"}\")\nstatus=401",
            r#"{"password":"a\"canary","status":401}"#,
            r#"password="a\"canary" status=401"#,
            r#"token='a\'canary' status=401"#,
            "authorization: Bearer canary\nstatus=401",
            "Bearer canary",
            "Basic canary",
        ] {
            let text = redact_secrets(input);
            assert!(text.contains("[REDACTED_SECRET]"), "{input} -> {text}");
            assert!(!text.contains("canary"), "{input} -> {text}");
            if input.contains("status") {
                assert!(text.contains("status"), "{input} -> {text}");
                assert!(text.contains("401"), "{input} -> {text}");
            }
        }
        // A value ending with a literal backslash still closes at its quote.
        let trailing = redact_secrets(r#"{"api_key":"canary\\","status":401}"#);
        assert!(!trailing.contains("canary"), "{trailing}");
        assert!(trailing.contains(r#""status":401"#), "{trailing}");
        let escaped_trailing = redact_secrets(
            r#"Error("{\"api_key\":\"canary\\\\\",\"status\":401}")"#,
        );
        assert!(!escaped_trailing.contains("canary"), "{escaped_trailing}");
        assert!(escaped_trailing.contains("401"), "{escaped_trailing}");
    }

    #[test]
    fn preserves_normal_prose_and_non_secret_fields() {
        for prose in [
            "token budget exceeded",
            "status=401",
            "primary_key lookup missed",
            "password policy requires 12 chars",
        ] {
            assert_eq!(redact_secrets(prose), prose);
        }
    }
}
