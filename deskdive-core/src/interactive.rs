use std::io::{self, BufRead, Write};

use base64::{Engine, engine::general_purpose::STANDARD};
use deskdive::{
    control::{ControlError, ControlHandle, SessionEvent, SessionState},
    ui_copy::*,
};
use tokio::sync::{broadcast::error::RecvError, mpsc};

use super::Error;

const MAX_STDIN_LINE_BYTES: usize = 1024 * 1024;
const MAX_CAMERA_B64_BYTES: usize = 512 * 1024;

fn read_bounded_stdin_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
) -> io::Result<Option<Result<String, &'static str>>> {
    buf.clear();
    let mut oversized = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if oversized {
                return Ok(Some(Err("Input line exceeded 1 MiB limit; ignored.")));
            }
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(nl) = chunk.iter().position(|&b| b == b'\n') {
            let take = nl + 1;
            if oversized || buf.len().saturating_add(take) > MAX_STDIN_LINE_BYTES {
                reader.consume(take);
                buf.clear();
                return Ok(Some(Err("Input line exceeded 1 MiB limit; ignored.")));
            }
            buf.extend_from_slice(&chunk[..take]);
            reader.consume(take);
            break;
        }
        let len = chunk.len();
        if oversized || buf.len().saturating_add(len) > MAX_STDIN_LINE_BYTES {
            oversized = true;
            buf.clear();
        } else {
            buf.extend_from_slice(chunk);
        }
        reader.consume(len);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    match std::str::from_utf8(buf) {
        Ok(s) => Ok(Some(Ok(s.to_owned()))),
        Err(_) => Ok(Some(Err("Input line was not valid UTF-8; ignored."))),
    }
}

fn is_valid_camera_jpeg_b64(b64: &str) -> bool {
    if b64.is_empty() || b64.len() > MAX_CAMERA_B64_BYTES || !b64.starts_with("/9j/") {
        return false;
    }
    STANDARD
        .decode(b64)
        .is_ok_and(|bytes| bytes.starts_with(&[0xFF, 0xD8, 0xFF]))
}

// A pending Tokio stdin read can keep runtime shutdown waiting for Enter
// after Stop or double-Escape. The console reader owns no session resources.
fn console() -> io::Result<mpsc::Receiver<io::Result<String>>> {
    let (tx, rx) = mpsc::channel(8);
    std::thread::Builder::new()
        .name("deskdive-stdin".into())
        .spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buf = Vec::new();
            loop {
                match read_bounded_stdin_line(&mut stdin, &mut buf) {
                    Ok(None) => break,
                    Ok(Some(Ok(line))) => {
                        if tx.blocking_send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Ok(Some(Err(warning))) => {
                        eprintln!("{warning}");
                    }
                    Err(err) => {
                        let _ = tx.blocking_send(Err(err));
                        break;
                    }
                }
            }
        })?;
    Ok(rx)
}

fn show(state: SessionState) {
    let text = match state {
        SessionState::Ready => STATUS_READY,
        SessionState::Listening => STATUS_LISTENING,
        SessionState::Running => STATUS_RUNNING,
        SessionState::Paused => STATUS_PAUSED,
        SessionState::Editing => STATUS_EDITING,
        SessionState::Reviewing => STATUS_REVIEWING,
        SessionState::Terminated => STATUS_TERMINATED,
    };
    eprintln!("{text}");
}

pub async fn run(
    control: &ControlHandle,
    prompt: Option<String>,
    voice_mode: bool,
) -> Result<(), Error> {
    let mut events = control.events().await?;
    let mut lines = console()?;
    let state = control.status().await?.state;
    let mut eof = false;
    let mut writing = false;
    let mut failed = false;
    let mut muted = false;
    let mut pending = prompt.is_some();
    if voice_mode {
        eprintln!(
            "=== DeskDive Gemini Live Voice Mode ===\n\
             Sprich einfach ins Mikrofon (oder tippe Text ein) — Gemini antwortet & liest laut vor!\n\
             Befehle: /mute (Mikrofon aus/an) · /resume · quit · {HINT_DOUBLE_ESC}."
        );
    } else {
        eprintln!("Type a command, /resume or quit. {HINT_DOUBLE_ESC}.");
    }
    show(state);
    if state == SessionState::Terminated {
        return Ok(());
    }
    if let Some(text) = prompt {
        control.command(text).await?;
    }
    // Drain a command already accepted from stdin or --prompt. Continuous
    // voice input alone must never keep a closed terminal session running.
    while !eof || pending {
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => break,
            event = events.recv() => match event {
                Ok(SessionEvent::State(state)) => {
                    if writing {
                        println!();
                        writing = false;
                    }
                    show(state);
                    if state == SessionState::Terminated {
                        break;
                    }
                    if !matches!(state, SessionState::Running | SessionState::Reviewing) {
                        pending = false;
                    }
                }
                Ok(SessionEvent::Text(delta)) => {
                    let mut stdout = io::stdout().lock();
                    stdout.write_all(delta.as_bytes())?;
                    stdout.flush()?;
                    writing = true;
                }
                Ok(SessionEvent::Error(reason)) => {
                    eprintln!("{reason}");
                    failed = true;
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!("Interactive event stream lagged; skipped {skipped} events");
                    continue;
                }
                Err(RecvError::Closed) => break,
            },
            line = lines.recv(), if !eof => {
                let Some(line) = line else {
                    eof = true;
                    continue;
                };
                let line = line?;
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                if text.eq_ignore_ascii_case("quit") || matches!(text, "/quit" | "/stop") {
                    break;
                }
                if matches!(text, "/interrupt" | "/shush" | "/cancel") {
                    let _ = control.interrupt_speech().await;
                    pending = false;
                    continue;
                }
                if text.eq_ignore_ascii_case("/live-screen on") {
                    deskdive::models::brain::live_media::set_live_screen(true);
                    eprintln!("[Opal] Live Screen 1 FPS aktiv");
                    continue;
                }
                if text.eq_ignore_ascii_case("/live-screen off") {
                    deskdive::models::brain::live_media::set_live_screen(false);
                    eprintln!("[Opal] Live Screen gestoppt (Smart On-Demand)");
                    continue;
                }
                if text.eq_ignore_ascii_case("/live-camera on") {
                    deskdive::models::brain::live_media::set_live_camera(true);
                    eprintln!("[Opal] Kamera-Stream 1 FPS aktiv");
                    continue;
                }
                if text.eq_ignore_ascii_case("/live-camera off") {
                    deskdive::models::brain::live_media::set_live_camera(false);
                    eprintln!("[Opal] Kamera-Stream gestoppt");
                    continue;
                }
                if let Some(b64) = text.strip_prefix("/camera-frame ") {
                    let trimmed = b64.trim();
                    if is_valid_camera_jpeg_b64(trimmed) {
                        deskdive::models::brain::live_media::push_camera_frame(trimmed.to_owned());
                    } else {
                        tracing::warn!(
                            "Ignoring invalid /camera-frame payload (expected base64 JPEG)"
                        );
                    }
                    continue;
                }
                if let Some(id_str) = text.strip_prefix("/confirm ") {
                    match id_str.trim().parse::<u64>() {
                        Ok(id) => match control.confirm_review(id).await {
                            Ok(res) => eprintln!("[Opal] Bestätigt (#{id}): {res:?}"),
                            Err(err) => eprintln!("[Opal] Bestätigung fehlgeschlagen: {err}"),
                        },
                        Err(_) => eprintln!("[Opal] Verwendung: /confirm <id>"),
                    }
                    continue;
                }
                if let Some(id_str) = text.strip_prefix("/deny ") {
                    match id_str.trim().parse::<u64>() {
                        Ok(id) => match control.cancel_review(id).await {
                            Ok(()) => eprintln!("[Opal] Abgelehnt (#{id})"),
                            Err(err) => eprintln!("[Opal] Ablehnung fehlgeschlagen: {err}"),
                        },
                        Err(_) => eprintln!("[Opal] Verwendung: /deny <id>"),
                    }
                    continue;
                }
                if text.eq_ignore_ascii_case("/mouse-free on")
                    || text.eq_ignore_ascii_case("/mouse-free off")
                {
                    let enabled = text.eq_ignore_ascii_case("/mouse-free on");
                    let _ = control.set_keep_mouse_free(enabled).await?;
                    eprintln!(
                        "[Opal] Keep-Mouse-Free {}",
                        if enabled { "aktiv" } else { "aus" }
                    );
                    continue;
                }
                if text.eq_ignore_ascii_case("/silent on")
                    || text.eq_ignore_ascii_case("/silent off")
                {
                    let enabled = text.eq_ignore_ascii_case("/silent on");
                    let _ = control.set_silent_replies(enabled).await?;
                    eprintln!(
                        "[Opal] Stille Antworten {}",
                        if enabled { "aktiv" } else { "aus" }
                    );
                    continue;
                }
                if text.eq_ignore_ascii_case("/auto-escalate on")
                    || text.eq_ignore_ascii_case("/auto-escalate off")
                {
                    let enabled = text.eq_ignore_ascii_case("/auto-escalate on");
                    let _ = control.set_auto_escalate(enabled).await?;
                    eprintln!(
                        "[Opal] Auto-Escalate {}",
                        if enabled { "aktiv" } else { "aus" }
                    );
                    continue;
                }
                if text.eq_ignore_ascii_case("/mute on")
                    || text.eq_ignore_ascii_case("/mute off")
                    || text.eq_ignore_ascii_case("/mute")
                    || text.eq_ignore_ascii_case("/unmute")
                {
                    let target = if text.eq_ignore_ascii_case("/mute on") {
                        true
                    } else if text.eq_ignore_ascii_case("/mute off")
                        || text.eq_ignore_ascii_case("/unmute")
                    {
                        false
                    } else {
                        !muted
                    };
                    muted = control.set_muted(target).await?;
                    if muted {
                        eprintln!("[Opal] Mikrofon stummgeschaltet — aktive Tasks laufen weiter");
                    } else {
                        eprintln!("[Opal] Mikrofon aktiv");
                    }
                    continue;
                }
                let resume = text == "/resume";
                if !resume && control.status().await.is_ok_and(|s| s.state == SessionState::Paused) {
                    let _ = control.resume().await;
                }
                let result = if resume { control.resume().await } else { control.command(line).await };
                match result {
                    Ok(()) => {
                        pending |= !resume;
                        failed = false;
                    }
                    Err(ControlError::Blocked(_)) => eprintln!("Use /resume after a pause or finish the current review."),
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
    if writing {
        println!();
    }
    if failed && eof {
        return Err("The command did not finish.".into());
    }
    Ok(())
}
