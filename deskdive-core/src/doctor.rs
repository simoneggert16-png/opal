//! Local readiness checks. Never send credentials, prompts or screen pixels to a probe.
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

#[cfg(target_os = "linux")]
use deskdive::desktop::DesktopBackend;
use deskdive::{
    desktop::CaptureRequest,
    models::{
        ModelError,
        routing::{self, RoutingConfig},
    },
    overlay::{self, PillState, Scene},
};
use futures::{FutureExt, StreamExt};
use serde::Serialize;
use tokio::{process::Command, time::timeout};
use url::Url;

#[derive(Serialize)]
struct Check {
    name: String,
    ok: bool,
    detail: String,
    fix: Option<String>,
}

#[derive(Default)]
struct Report(Vec<Check>);

impl Report {
    fn check(
        &mut self,
        name: impl Into<String>,
        ok: bool,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) {
        self.0.push(Check {
            name: name.into(),
            ok,
            detail: detail.into(),
            fix: (!ok).then(|| fix.into()),
        });
    }

    fn print(&self, json: bool) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if json {
            let mut next = Vec::new();
            for fix in self.0.iter().filter_map(|c| c.fix.as_deref()) {
                if !next.contains(&fix) {
                    next.push(fix);
                }
            }
            let status = if next.is_empty() { "ok" } else { "issues" };
            if next.is_empty() {
                next.push("deskdive run --text-only");
            }
            serde_json::to_writer(
                &mut out,
                &serde_json::json!({
                    "status":status, "checks":self.0, "next_steps":next
                }),
            )?;
            return writeln!(out);
        }
        writeln!(out, "DeskDive diagnostics")?;
        for check in &self.0 {
            let status = if check.ok { "ok" } else { "missing" };
            writeln!(out, "[{status}] {} {}", check.name, check.detail)?;
            if let Some(fix) = &check.fix {
                writeln!(out, "  Fix: {fix}")?;
            }
        }
        Ok(())
    }
}

async fn executable(command: &mut Command) -> bool {
    let probe = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(timeout(Duration::from_secs(3), probe).await, Ok(Ok(status)) if status.success())
}

/// Resolve optional local ML worker environments strictly under a trusted
/// installation root (`DESKDIVE_ENGINE_ROOT` when absolute, or the canonical
/// parent directory of the running executable) — never relative to CWD.
fn trusted_engine_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("DESKDIVE_ENGINE_ROOT")
        && !root.is_empty()
    {
        let path = PathBuf::from(root);
        if path.is_absolute()
            && let Ok(canon) = std::fs::canonicalize(&path)
            && canon.is_dir()
        {
            return Some(canon);
        }
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let canon = std::fs::canonicalize(exe).ok()?;
    Some(canon.parent()?.to_path_buf())
}

async fn worker(report: &mut Report, name: &str, minor: u8, modules: &str) {
    let relative_dir = format!("engine/{name}/.venv");
    let rel_python = if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    };
    let resolved_python = trusted_engine_root().map(|root| {
        root.join("engine")
            .join(name)
            .join(".venv")
            .join(rel_python)
    });
    // Do not import CUDA or load weights in the diagnostic process.
    let check = format!(
        "import sys, importlib.util as u; sys.exit(0 if sys.version_info[:2] == (3,{minor}) and all(u.find_spec(m) for m in '{modules}'.split()) else 1)"
    );
    let exists = resolved_python.as_ref().is_some_and(|p| p.is_file());
    let ok = match resolved_python.as_ref().filter(|p| p.is_file()) {
        Some(python) => executable(Command::new(python).args(["-I", "-c", &check])).await,
        None => false,
    };
    let display_python = resolved_python
        .unwrap_or_else(|| Path::new(&relative_dir).join(rel_python));
    let setup = if exists {
        String::new()
    } else if cfg!(windows) {
        format!("py -3.{minor} -m venv {relative_dir} && ")
    } else {
        format!("python3.{minor} -m venv {relative_dir} && ")
    };
    let fix = format!(
        "{setup}{} -m pip install -r engine/{name}/requirements.txt",
        display_python.display()
    );
    report.check(
        relative_dir,
        ok,
        format!("(optional Python 3.{minor} worker)"),
        fix,
    );
}

#[cfg(target_os = "linux")]
const WAYLAND_FIX: &str = "deskdive doctor --session wayland";
#[cfg(target_os = "linux")]
const DISPLAY_FIX: &str = "xvfb-run -a deskdive doctor";
#[cfg(not(target_os = "linux"))]
const WAYLAND_FIX: &str = "deskdive doctor --session wayland";
#[cfg(not(target_os = "linux"))]
const DISPLAY_FIX: &str = "deskdive run --headless --text-only";

fn desktop_error_fix(message: &str) -> &'static str {
    if message.contains("GNOME XWayland") || message.contains("--session wayland") {
        WAYLAND_FIX
    } else if message.contains("Protected input field") {
        "Move focus out of any password or protected input field and retry"
    } else if message.contains("Protected content window") {
        "Move or minimize capture-protected windows on the selected display and retry"
    } else if message.contains("Unverified DeskDive HUD") {
        "Stop any stale DeskDive process and retry"
    } else {
        DISPLAY_FIX
    }
}

#[cfg(target_os = "linux")]
fn extensions(report: &mut Report) {
    use x11rb::protocol::xproto::ConnectionExt;
    let Ok((conn, _)) = x11rb::connect(None) else {
        return;
    };
    for name in [
        "RANDR",
        "MIT-SHM",
        "XTEST",
        "XInputExtension",
        "SHAPE",
        "RENDER",
        "XFIXES",
        "Composite",
        "XKEYBOARD",
    ] {
        let available = conn
            .query_extension(name.as_bytes())
            .is_ok_and(|reply| reply.reply().is_ok_and(|r| r.present));
        report.check(
            format!("X11 {name}"),
            available,
            if available {
                "available"
            } else {
                "unavailable on this server"
            },
            DISPLAY_FIX,
        );
    }
}

/// Wayland has no X11 extensions to probe and no native overlay yet, so it
/// reports the parts that exist and says plainly which do not.
#[cfg(target_os = "linux")]
async fn wayland_display(report: &mut Report) -> Result<(), super::Error> {
    use deskdive::session::Session;
    #[cfg(feature = "wayland")]
    {
        use deskdive::desktop::wayland::CaptureTool;
        if CaptureTool::detect() == CaptureTool::KWin {
            let registration = deskdive::desktop::kwin::inspect_current();
            report.check(
                "KWin desktop entry",
                registration.ok,
                registration.detail,
                registration.fix.unwrap_or_default(),
            );
        }
    }
    let fix = "install a Wayland capture tool (grim on wlroots, or spectacle on KDE Plasma); on KDE run deskdive register";
    let desktop = match deskdive::desktop::desktop_for(Session::Wayland) {
        Ok(desktop) => desktop,
        Err(e) => {
            report.check("Wayland capture", false, e.to_string(), fix);
            return Ok(());
        }
    };
    let obs = match desktop.observe(CaptureRequest::default()).await {
        Ok(obs) => obs,
        Err(e) => {
            report.check("Wayland capture", false, e.to_string(), fix);
            return Ok(());
        }
    };
    let via = desktop.capture_backend().unwrap_or("Wayland capture");
    report.check("Wayland capture", true, format!("via {via}"), "");
    for m in &obs.monitors {
        let b = m.bounds;
        report.check(
            format!("Monitor {}", m.id),
            true,
            format!(
                "{}x{} at ({}, {}) · {:.2}x{}",
                b.width,
                b.height,
                b.x,
                b.y,
                m.scale_factor,
                if m.primary { " primary" } else { "" }
            ),
            "",
        );
    }
    report.check(
        "Input injection",
        false,
        "not available on Wayland yet (in development)",
        "use --session x11 to drive XWayland windows only",
    );
    Ok(())
}

async fn display(report: &mut Report, hud: overlay::HudOptions) -> Result<(), super::Error> {
    #[cfg(target_os = "linux")]
    let desktop = {
        use deskdive::session::{self, Outcome, Session};
        match session::resolve() {
            Outcome::Headless => {
                report.check(
                    "DISPLAY",
                    false,
                    "unset. Use a graphical session for desktop control.",
                    DISPLAY_FIX,
                );
                return Ok(());
            }
            Outcome::Unreachable { reason } => {
                report.check("Display session", false, reason, DISPLAY_FIX);
                return Ok(());
            }
            Outcome::NeedsChoice { reason, .. } => {
                report.check(
                    "Display session",
                    false,
                    reason,
                    "deskdive doctor --session wayland (or --session x11)",
                );
                return Ok(());
            }
            Outcome::Unsupported {
                session,
                how,
                reason,
            } => {
                report.check("Display session", true, format!("{session}, {how}"), "");
                report.check(
                    format!("{session} support"),
                    false,
                    reason,
                    "cargo install --locked --features wayland --git https://github.com/lymvista/DeskDive",
                );
                return Ok(());
            }
            Outcome::Ready {
                session,
                how,
                control,
            } => {
                report.check("Display session", true, format!("{session}, {how}"), "");
                if let Some(note) = control.note {
                    report.check("Display control", true, note, "");
                }
                if control.backend == Session::Wayland {
                    return wayland_display(report).await;
                }
            }
        }
        let display = std::env::var("DISPLAY").unwrap_or_default();
        if display.is_empty() {
            report.check(
                "DISPLAY",
                false,
                "unset. Use an X11 session for desktop control.",
                DISPLAY_FIX,
            );
            return Ok(());
        }
        let desktop = deskdive::desktop::X11Desktop::new()?;
        report.check("DISPLAY", true, display, "");
        extensions(report);
        desktop
    };
    #[cfg(not(target_os = "linux"))]
    let desktop = deskdive::desktop::platform_desktop()?;
    let caps = desktop.capabilities();
    let monitoring = caps.physical_input_monitoring
        && !matches!(
            desktop.events().next().now_or_never(),
            Some(None | Some(Err(_)))
        );
    report.check(
        if cfg!(target_os = "linux") {
            "XI2 physical input monitoring"
        } else {
            "Physical input monitoring"
        },
        monitoring,
        if monitoring { "active" } else { "unavailable" },
        DISPLAY_FIX,
    );
    report.check(
        "Input injection",
        caps.input_injection,
        if caps.input_injection {
            "available"
        } else {
            "unavailable"
        },
        DISPLAY_FIX,
    );
    let obs = desktop.observe(CaptureRequest::default()).await?;
    match desktop.coverage_check(obs.bounds) {
        Ok(()) => report.check("Capture coverage safety", true, "clear", ""),
        Err(err) => {
            let msg = err.to_string();
            report.check(
                "Capture coverage safety",
                false,
                msg.clone(),
                desktop_error_fix(&msg),
            );
        }
    }
    match desktop.observe_semantics() {
        Ok(nodes) => report.check(
            "UI Automation",
            true,
            format!("{} semantic nodes", nodes.len()),
            "",
        ),
        Err(err) => report.check(
            "UI Automation",
            false,
            err.to_string(),
            "Run inside an interactive desktop session with an accessible foreground window",
        ),
    }
    for m in &obs.monitors {
        let b = m.bounds;
        report.check(
            format!("Monitor {}", m.id),
            true,
            format!(
                "{}x{} at ({}, {}) · {:.1} DPI ({:.2}x){}",
                b.width,
                b.height,
                b.x,
                b.y,
                m.scale_factor * 96.,
                m.scale_factor,
                if m.primary { " primary" } else { "" }
            ),
            "",
        );
    }
    let overlay = overlay::platform_overlay_with_options(hud)?;
    overlay
        .present_hud(
            Scene {
                revision: 0,
                bounds: obs.bounds,
                shapes: vec![],
                pill: PillState::Ready,
            },
            Default::default(),
        )
        .await?;
    overlay.hide_for_capture().await?;
    let requested = overlay.hud_diagnostics().map(|(_, strategy)| strategy);
    let capture = desktop.observe(CaptureRequest::default()).await;
    overlay.restore_after_capture().await?;
    // The guarded read may have retired a failed MIT-SHM segment.
    #[cfg(target_os = "linux")]
    report.check(
        "X11 capture",
        true,
        if desktop.uses_shm() {
            "via MIT-SHM"
        } else {
            "via GetImage"
        },
        "",
    );
    let clean = capture?;
    let mode = if let Some((scale, strategy)) = overlay.hud_diagnostics() {
        report.check("HUD scale", true, format!("{scale:.2}x"), "");
        if requested == Some(overlay::CaptureStrategy::Reconstruct)
            && strategy == overlay::CaptureStrategy::Hide
        {
            "Reconstruct used the Hide fallback for this cycle check".to_owned()
        } else {
            format!("{strategy:?} capture cycle check")
        }
    } else {
        "No native HUD".to_owned()
    };
    report.check(
        "Capture exclusion",
        caps.capture_exclusion && clean.bounds == obs.bounds,
        mode,
        DISPLAY_FIX,
    );
    Ok(())
}

fn key_fix(key: &str) -> String {
    if cfg!(windows) {
        format!(
            "$env:{key} = [System.Net.NetworkCredential]::new('', (Read-Host '{key}' -AsSecureString)).Password"
        )
    } else {
        format!("read -rs -p '{key} ' {key} && export {key}")
    }
}

async fn models(report: &mut Report, config: &RoutingConfig) {
    let mut keys = BTreeSet::from(["DEEPSEEK_API_KEY", "GEMINI_API_KEY"]);
    let mut endpoints = BTreeSet::new();
    for profile in config.profiles.values() {
        keys.extend(profile.credential_env());
        if let Ok(endpoint) = profile.endpoint_url()
            && let Ok(mut url) = Url::parse(endpoint)
        {
            url.set_path("/");
            endpoints.insert(url);
        }
    }
    for key in keys {
        let present = routing::credential_present(key);
        report.check(
            key,
            present,
            if present { "present" } else { "missing" },
            key_fix(key),
        );
    }
    match routing::build_models(config) {
        Ok(_) => report.check("Model routing", true, "ready", ""),
        Err(error) => {
            let fix = match &error {
                ModelError::MissingEnv { variable, .. } => key_fix(variable),
                _ => "deskdive doctor --config deskdive.example.toml".into(),
            };
            report.check("Model routing", false, error.to_string(), fix);
        }
    }
    // Check each origin without transmitting credentials, paths or model input.
    let probes = endpoints.into_iter().map(|url| async move {
        let ok = routing::endpoint_reachable(&url).await;
        (url, ok)
    });
    for (url, ok) in futures::future::join_all(probes).await {
        let fix = match (url.host_str(), url.port_or_known_default()) {
            (Some("127.0.0.1"), Some(8001)) => {
                "engine/vlx/.venv/bin/python engine/grounder/serve.py --model Qwen/Qwen3.5-4B"
            }
            (Some("127.0.0.1"), Some(8765)) => {
                "(cd engine/dexter && .venv/bin/python -m deskdive_dexter --model-dir \"$DEXTER_MODEL_DIR\" --device cuda:0)"
            }
            (Some("127.0.0.1"), Some(8000)) => {
                "(cd engine/vlx && .venv/bin/python -m deskdive_vlx --model-dir \"$VLX_MODEL_DIR\" --device cuda:0)"
            }
            _ => "deskdive doctor --config deskdive.example.toml",
        };
        report.check(
            url.origin().ascii_serialization(),
            ok,
            if ok {
                "TCP reachable"
            } else {
                "TCP unreachable"
            },
            fix,
        );
    }
}

pub async fn run(
    config: Result<RoutingConfig, super::Error>,
    json: bool,
    hud: overlay::HudOptions,
) -> Result<(), super::Error> {
    let mut report = Report::default();
    let config = match config {
        Ok(config) => config,
        Err(error) => {
            let fix = "deskdive doctor --config deskdive.example.toml";
            if json {
                report.check("Configuration", false, error.to_string(), fix);
                report.print(true)?;
                return Err(error);
            }
            return Err(format!("{error}\n  Fix: {fix}").into());
        }
    };
    if let Err(e) = display(&mut report, hud).await {
        let msg = e.to_string();
        report.check("Desktop", false, msg.clone(), desktop_error_fix(&msg));
    }
    #[cfg(target_os = "linux")]
    for program in ["arecord", "aplay"] {
        report.check(
            program,
            executable(Command::new(program).arg("--version")).await,
            "voice audio tool",
            "sudo apt-get install alsa-utils",
        );
    }
    worker(
        &mut report,
        "dexter",
        13,
        "torch transformers lerobot dexter_server vla_protocol msgpack websockets PIL",
    )
    .await;
    worker(
        &mut report,
        "vlx",
        12,
        "torch transformers fla fastapi uvicorn PIL",
    )
    .await;
    report.check(
        "nvidia-smi",
        executable(Command::new("nvidia-smi").arg("-L")).await,
        "optional CUDA workers",
        if cfg!(windows) {
            "Start-Process https://www.nvidia.com/drivers/"
        } else if cfg!(target_os = "macos") {
            "deskdive run --text-only"
        } else {
            "xdg-open https://www.nvidia.com/drivers/"
        },
    );
    models(&mut report, &config).await;
    report.print(json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_coverage_errors_suggest_targeted_fixes() {
        let focus = desktop_error_fix("Protected input field is focused");
        assert!(focus.contains("password or protected input field"));
        assert!(!focus.contains("--headless"));

        let overlap = desktop_error_fix("Protected content window overlaps the selected display");
        assert!(overlap.contains("capture-protected windows"));
        assert!(!overlap.contains("--headless"));

        let hud = desktop_error_fix("Unverified DeskDive HUD capture exclusion");
        assert!(hud.contains("stale DeskDive process"));
        assert!(!hud.contains("--headless"));

        assert_eq!(
            desktop_error_fix("Desktop window enumeration failed"),
            DISPLAY_FIX
        );
    }
}
