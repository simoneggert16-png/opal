//! Native drivers speak physical pixels. This module owns observation identity,
//! serialization of primitives, and the lifetime of synthetic inputs.

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicI32, AtomicU64, Ordering},
    },
    time::Duration,
};

use super::*;

const HISTORY_LEN: usize = 16;
const MAX_SCROLL_NOTCHES: u32 = 200;

pub(super) trait Driver: Clone + Send + Sync + 'static {
    fn core(&self) -> &DesktopCore;
    fn monitors(&self) -> Result<Vec<MonitorInfo>, DesktopError>;
    fn capture(&self, bounds: Rect) -> Result<RgbaImage, DesktopError>;
    fn active_window(&self) -> Result<Option<WindowInfo>, DesktopError>;
    fn pointer(&self) -> Result<Option<(i32, i32, bool, bool)>, DesktopError>;
    fn move_to(&self, x: i32, y: i32) -> Result<(), DesktopError>;
    fn button(&self, button: MouseButton, pressed: bool) -> Result<(), DesktopError>;
    fn click_count(&self, _count: u8) {}
    fn wheel(&self, delta: i32) -> Result<(), DesktopError>;
    fn key(&self, key: &str, pressed: bool) -> Result<(), DesktopError>;
    fn validate_key(&self, _key: &str) -> Result<(), DesktopError> {
        Ok(())
    }
    fn type_text(&self, text: &str) -> impl Future<Output = Result<(), DesktopError>> + Send;
    fn input_events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>>;
    fn caps(&self) -> Capabilities;
    fn capture_backend(&self) -> Option<&'static str> {
        None
    }
    fn record(&self, _primitive: Primitive) {}
    fn auto_scope_multi_monitor(&self) -> bool {
        false
    }
    fn focus_identity(&self) -> Option<FocusIdentity> {
        None
    }
    fn shell_covering(&self, _x: i32, _y: i32) -> Option<Rect> {
        None
    }
    fn coverage_check(&self, _bounds: Rect) -> Result<(), DesktopError> {
        Ok(())
    }
    fn observe_semantics(&self) -> Result<Vec<SemanticNode>, DesktopError> {
        Err(DesktopError::Unavailable("UIA unavailable".into()))
    }
    fn act_semantic(
        &self,
        _node_id: u64,
        _op: SemanticOp,
        _keep_mouse_free: bool,
    ) -> Result<Option<String>, DesktopError> {
        Err(DesktopError::Unavailable("UIA unavailable".into()))
    }
    fn clipboard_write_text(&self, _text: &str) -> Result<(), DesktopError> {
        Err(DesktopError::Unavailable("clipboard unavailable".into()))
    }
    fn clipboard_write_files(&self, _paths: &[String]) -> Result<(), DesktopError> {
        Err(DesktopError::Unavailable("clipboard unavailable".into()))
    }
    fn tile_hashes(
        &self,
        _bounds: Rect,
        _roi: Option<Rect>,
        _tile_px: u32,
    ) -> Result<Vec<u64>, DesktopError> {
        Err(DesktopError::Unavailable("tile diff unavailable".into()))
    }
}

pub(super) async fn type_chars(
    text: &str,
    mut send: impl FnMut(char) -> Result<(), DesktopError>,
) -> Result<(), DesktopError> {
    for ch in text.chars() {
        send(ch)?;
        tokio::task::yield_now().await;
    }
    Ok(())
}

#[derive(Clone, Debug)]
struct ObservationMeta {
    observation_id: u64,
    captured_at: Instant,
    bounds: Rect,
    monitors: Vec<MonitorInfo>,
    active_window: Option<WindowInfo>,
    pointer: Option<PointerState>,
}

#[derive(Default)]
pub(super) struct DesktopCore {
    history: Mutex<VecDeque<ObservationMeta>>,
    sequence: AtomicU64,
    actions: tokio::sync::Mutex<()>,
    interrupt: Mutex<CancellationToken>,
    held: Mutex<Vec<Held>>,
    scroll: AtomicI32,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Held {
    Button(MouseButton),
    Key(String),
}

fn canonical_key_name(key: &str) -> String {
    if key == " " {
        return "Space".into();
    }
    let lower = key.trim().to_ascii_lowercase();
    match lower.as_str() {
        "ctrl" | "control" => "Ctrl".into(),
        "alt" | "option" => "Alt".into(),
        "shift" => "Shift".into(),
        "super" | "meta" | "win" | "windows" | "cmd" | "command" => "Super".into(),
        "esc" | "escape" => "Escape".into(),
        "return" | "enter" => "Enter".into(),
        "tab" => "Tab".into(),
        "backspace" => "Backspace".into(),
        "space" => "Space".into(),
        "delete" | "del" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "left" | "arrowleft" => "Left".into(),
        "right" | "arrowright" => "Right".into(),
        "up" | "arrowup" => "Up".into(),
        "down" | "arrowdown" => "Down".into(),
        "pageup" | "page_up" => "PageUp".into(),
        "pagedown" | "page_down" => "PageDown".into(),
        "capslock" | "caps_lock" => "CapsLock".into(),
        "printscreen" | "print_screen" | "prtsc" | "prtscn" | "print" | "snapshot" => {
            "PrintScreen".into()
        }
        "pause" | "break" => "Pause".into(),
        "numlock" | "num_lock" => "NumLock".into(),
        "scrolllock" | "scroll_lock" => "ScrollLock".into(),
        "menu" | "apps" | "contextmenu" => "Menu".into(),
        "volumemute" | "mute" => "VolumeMute".into(),
        "volumedown" => "VolumeDown".into(),
        "volumeup" => "VolumeUp".into(),
        "mediaplaypause" | "playpause" => "MediaPlayPause".into(),
        "medianext" | "nexttrack" => "MediaNext".into(),
        "mediaprev" | "prevtrack" => "MediaPrev".into(),
        _ => lower,
    }
}

impl Held {
    fn send(&self, driver: &impl Driver, down: bool) -> Result<(), DesktopError> {
        match self {
            Self::Button(b) => driver.button(*b, down),
            Self::Key(k) => driver.key(k, down),
        }
    }
}

impl DesktopCore {
    pub(super) fn wheel(&self, delta: i32) {
        self.scroll.fetch_add(delta, Ordering::Relaxed);
    }

    pub(super) fn observations(&self) -> Vec<Observation> {
        let empty = Arc::new(RgbaImage::new(0, 0));
        self.history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|meta| Observation {
                observation_id: meta.observation_id,
                captured_at: meta.captured_at,
                bounds: meta.bounds,
                frame: Arc::clone(&empty),
                monitors: meta.monitors.clone(),
                active_window: meta.active_window.clone(),
                pointer: meta.pointer,
            })
            .collect()
    }

    pub(super) fn held(&self) -> Vec<Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn release(&self, driver: &impl Driver) -> Result<(), DesktopError> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let mut error = None;
        // Release in reverse press order. A failed release must not strand the
        // other inputs, and stays tracked for a subsequent release attempt.
        for i in (0..held.len()).rev() {
            match held[i].send(driver, false) {
                Ok(()) => {
                    held.remove(i);
                }
                Err(e) => error = Some(e),
            }
        }
        driver.click_count(0);
        error.map_or(Ok(()), Err)
    }

    fn remember(
        &self,
        captured_at: Instant,
        bounds: Rect,
        monitors: &[MonitorInfo],
        active_window: Option<&WindowInfo>,
        pointer: Option<PointerState>,
    ) -> u64 {
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let observation_id = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        history.retain(|o| o.monitors == monitors);
        if history.len() == HISTORY_LEN {
            history.pop_front();
        }
        history.push_back(ObservationMeta {
            observation_id,
            captured_at,
            bounds,
            monitors: monitors.to_vec(),
            active_window: active_window.cloned(),
            pointer,
        });
        observation_id
    }

    fn resolve(&self, id: u64, monitors: &[MonitorInfo]) -> Result<Rect, DesktopError> {
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        history.retain(|o| o.monitors == monitors);
        history
            .iter()
            .find(|o| o.observation_id == id)
            .map(|o| o.bounds)
            .ok_or(DesktopError::StaleObservation(id))
    }
}

fn select_active_monitor_bounds(
    monitors: &[MonitorInfo],
    active_window: Option<&WindowInfo>,
    raw_pointer: Option<(i32, i32, bool, bool)>,
) -> Option<Rect> {
    if monitors.len() <= 1 {
        return None;
    }
    let is_terminal = active_window.is_some_and(|w| {
        let app = w.app.as_deref().unwrap_or_default().to_ascii_lowercase();
        let title = w.title.to_ascii_lowercase();
        app.contains("cascadia_hosting_window_class")
            || app.contains("consolewindowclass")
            || title.contains("powershell")
            || title.contains("deskdive")
    });
    let pointer_monitor = raw_pointer.and_then(|(px, py, ..)| {
        monitors.iter().find(|m| m.bounds.contains(px, py))
    });
    let window_monitor = active_window.and_then(|w| w.bounds).and_then(|wb| {
        monitors
            .iter()
            .filter_map(|m| {
                let area = m.bounds.intersection_area(wb);
                (area > 0).then_some((area, m))
            })
            .max_by_key(|(area, _)| *area)
            .map(|(_, m)| m)
            .or_else(|| {
                let (cx, cy) = wb.center();
                monitors.iter().find(|m| m.bounds.contains(cx, cy))
            })
    });
    // Always prioritize the monitor where the user's physical mouse pointer currently lives:
    // on dual-monitor setups, users look at and hover over Monitor B (e.g. Chrome on ultrawide)
    // and press their mouse side button without clicking to focus Chrome first.
    if let Some(pm) = pointer_monitor {
        return Some(pm.bounds);
    }
    if let Some(wm) = window_monitor
        && !is_terminal
    {
        return Some(wm.bounds);
    }
    monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .map(|m| m.bounds)
}

fn observe(driver: &impl Driver, request: CaptureRequest) -> Result<Observation, DesktopError> {
    let monitors = driver.monitors()?;
    let pre_window = driver.active_window()?;
    let pre_pointer = driver.pointer()?;
    let bounds = if request.monitor_id.is_none() && driver.auto_scope_multi_monitor() {
        match select_active_monitor_bounds(&monitors, pre_window.as_ref(), pre_pointer) {
            Some(scoped) => scoped,
            None => CoordinateMapper::new(monitors.clone())?.bounds(None)?,
        }
    } else {
        CoordinateMapper::new(monitors.clone())?.bounds(request.monitor_id.as_deref())?
    };
    let (w, h) = request.max_size.unwrap_or((bounds.width, bounds.height));
    if w == 0 || h == 0 {
        return Err(DesktopError::InvalidInput(format!("max_size {w}x{h}")));
    }

    if let Err(err) = driver.coverage_check(bounds) {
        let strict = std::env::var("DESKDIVE_STRICT_COVERAGE")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let fatal = match &err {
            DesktopError::Unavailable(msg) => msg.contains("Unverified DeskDive HUD") || strict,
            DesktopError::ProtectedContent(msg) => {
                msg.contains("Protected input field") || strict
            }
            _ => true,
        };
        if fatal {
            return Err(err);
        }
        tracing::warn!("coverage check warning (non-strict mode): {err}");
    }

    let frame = driver.capture(bounds)?;
    let captured_at = Instant::now();
    let active_window = driver.active_window()?.or(pre_window);
    if frame.dimensions() != (bounds.width, bounds.height) || monitors != driver.monitors()? {
        return Err(DesktopError::Backend("capture geometry".into()));
    }
    let pointer = driver.pointer()?.or(pre_pointer).and_then(|(x, y, left, right)| {
        Some(PointerState {
            point: NormPoint::from_pixel(bounds, x, y).ok()?,
            left,
            right,
            scroll: driver.core().scroll.swap(0, Ordering::Relaxed),
        })
    });
    let frame = if frame.width() > w || frame.height() > h {
        let scale =
            (f64::from(w) / f64::from(frame.width())).min(f64::from(h) / f64::from(frame.height()));
        let scaled = |n| (f64::from(n) * scale).round().max(1.0) as u32;
        image::imageops::resize(
            &frame,
            scaled(frame.width()),
            scaled(frame.height()),
            image::imageops::FilterType::Triangle,
        )
    } else {
        frame
    };
    let observation_id = driver.core().remember(
        captured_at,
        bounds,
        &monitors,
        active_window.as_ref(),
        pointer,
    );
    Ok(Observation {
        observation_id,
        captured_at,
        bounds,
        frame: Arc::new(frame),
        monitors,
        active_window,
        pointer,
    })
}

/// Drop runs on task abort too, including while a drag is asleep between samples.
struct Action<'a, D: Driver> {
    driver: &'a D,
    token: CancellationToken,
    interrupted: CancellationToken,
    armed: bool,
}

impl<D: Driver> Drop for Action<'_, D> {
    fn drop(&mut self) {
        if self.armed
            && let Err(error) = self.driver.core().release(self.driver)
        {
            tracing::error!("Failed to release held desktop inputs on action drop: {error}");
        }
    }
}

impl<D: Driver> Action<'_, D> {
    fn check(&self) -> Result<(), DesktopError> {
        if self.token.is_cancelled() || self.interrupted.is_cancelled() {
            Err(DesktopError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn set(&self, input: Held, pressed: bool) -> Result<(), DesktopError> {
        let input = match input {
            Held::Key(k) => Held::Key(canonical_key_name(&k)),
            other => other,
        };
        let mut held = self
            .driver
            .core()
            .held
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.check()?;
        if pressed {
            if held.contains(&input) {
                return Err(DesktopError::InvalidInput(format!("duplicate {input:?}")));
            }
            input.send(self.driver, true)?;
            held.push(input);
        } else {
            input.send(self.driver, false)?;
            held.retain(|v| v != &input);
        }
        Ok(())
    }

    fn resolve_current(&self, id: u64) -> Result<Rect, DesktopError> {
        self.driver.core().resolve(id, &self.driver.monitors()?)
    }

    fn motion(&self, point: (i32, i32)) -> Result<(), DesktopError> {
        self.check()?;
        self.driver.move_to(point.0, point.1)?;
        crate::models::motor::telemetry::record_first_motion();
        Ok(())
    }

    async fn wait_until(&self, deadline: Instant) -> Result<(), DesktopError> {
        tokio::select! {
            biased;
            _ = self.token.cancelled() => Err(DesktopError::Cancelled),
            _ = self.interrupted.cancelled() => Err(DesktopError::Cancelled),
            _ = tokio::time::sleep_until(deadline) => Ok(()),
        }
    }

    async fn glide_to(
        &self,
        id: u64,
        target: (i32, i32),
        monitors: &[MonitorInfo],
    ) -> Result<(), DesktopError> {
        let Some((x, y, ..)) = self.driver.pointer()? else {
            return self.motion(target);
        };
        if (x, y) == target {
            return Ok(());
        }
        let dx = f64::from(target.0) - f64::from(x);
        let dy = f64::from(target.1) - f64::from(y);
        if dx.hypot(dy) <= 3.0 {
            return self.motion(target);
        }
        self.travel(id, (x, y), target, monitors).await
    }

    async fn travel(
        &self,
        id: u64,
        from: (i32, i32),
        to: (i32, i32),
        monitors: &[MonitorInfo],
    ) -> Result<(), DesktopError> {
        if from == to {
            return Ok(());
        }
        let dx = f64::from(to.0) - f64::from(from.0);
        let dy = f64::from(to.1) - f64::from(from.1);
        let duration_ms = if self.driver.auto_scope_multi_monitor() {
            (40.0 + 0.08 * dx.hypot(dy)).clamp(40.0, 105.0).round() as u64
        } else {
            (90.0 + 0.20 * dx.hypot(dy)).clamp(90.0, 220.0).round() as u64
        };
        let steps = (duration_ms * 60).div_ceil(1000).max(1);
        let started = Instant::now();
        let mut last = from;
        for i in 1..=steps {
            // Anchor every sample to the start so a slow backend never accumulates delay.
            let nanos = u128::from(duration_ms) * 1_000_000 * u128::from(i) / u128::from(steps);
            let deadline = started + Duration::from_nanos(nanos as u64);
            if i < steps && Instant::now() > deadline {
                continue;
            }
            self.wait_until(deadline).await?;
            if i == steps {
                break;
            }

            let t = i as f64 / steps as f64;
            let eased = 1.0 - (1.0 - t).powi(2);
            let point = (
                (f64::from(from.0) + dx * eased).round() as i32,
                (f64::from(from.1) + dy * eased).round() as i32,
            );
            if point == last || point == to {
                continue;
            }
            if !monitors.is_empty() && !monitors.iter().any(|m| m.bounds.contains(point.0, point.1))
            {
                continue;
            }
            self.motion(point)?;
            last = point;
        }
        // The display layout may have changed while this action was asleep.
        self.resolve_current(id)?;
        self.motion(to)
    }

    async fn run(&self, id: u64, p: &Primitive) -> Result<(), DesktopError> {
        self.check()?;
        let monitors = self.driver.monitors()?;
        let bounds = self.driver.core().resolve(id, &monitors)?;
        match p {
            Primitive::Move { point } => self.motion(point.to_pixel(bounds)?)?,
            Primitive::Press { button } => self.set(Held::Button(*button), true)?,
            Primitive::Release { button } => self.set(Held::Button(*button), false)?,
            Primitive::Click {
                point,
                button,
                count,
            } => {
                if *count == 0 {
                    return Err(DesktopError::InvalidInput("count=0".into()));
                }
                let px_target = point.to_pixel(bounds)?;
                if let Some(rect) = self.driver.shell_covering(px_target.0, px_target.1) {
                    return Err(DesktopError::Occluded(format!(
                        "taskbar covers ({}, {}) at {rect:?}",
                        px_target.0, px_target.1
                    )));
                }
                if self.driver.auto_scope_multi_monitor() {
                    crate::session_log::record(
                        "desktop_click",
                        serde_json::json!({
                            "obs_id": id,
                            "norm_x": point.x,
                            "norm_y": point.y,
                            "pixel_x": px_target.0,
                            "pixel_y": px_target.1,
                            "bounds": {
                                "x": bounds.x,
                                "y": bounds.y,
                                "w": bounds.width,
                                "h": bounds.height,
                            },
                            "button": format!("{button:?}"),
                            "count": *count,
                        }),
                    );
                }
                self.glide_to(id, px_target, &monitors)
                    .await?;
                if self.driver.auto_scope_multi_monitor() {
                    // Brief hover settle so browser SPAs (e.g. Lichess, Gmail) register pointer-enter
                    // cleanly before mousedown.
                    self.wait_until(Instant::now() + Duration::from_millis(10))
                        .await?;
                } else {
                    tokio::task::yield_now().await;
                }
                self.check()?;
                self.resolve_current(id)?;
                for i in 1..=*count {
                    if i > 1 {
                        self.wait_until(Instant::now() + Duration::from_millis(50))
                            .await?;
                        self.resolve_current(id)?;
                    }
                    self.driver.click_count(i);
                    self.set(Held::Button(*button), true)?;
                    if self.driver.auto_scope_multi_monitor() {
                        // Realistic 14ms button press hold ensures Chromium/React/Lichess pointerdown+up
                        // handlers never drop zero-duration synthetic clicks.
                        self.wait_until(Instant::now() + Duration::from_millis(14))
                            .await?;
                    }
                    self.set(Held::Button(*button), false)?;
                }
                self.driver.click_count(0);
            }
            Primitive::Drag { from, to, button } => {
                let from = from.to_pixel(bounds)?;
                let to = to.to_pixel(bounds)?;
                if let Some(rect) = self.driver.shell_covering(from.0, from.1) {
                    return Err(DesktopError::Occluded(format!(
                        "taskbar covers drag start ({}, {}) at {rect:?}",
                        from.0, from.1
                    )));
                }
                if let Some(rect) = self.driver.shell_covering(to.0, to.1) {
                    return Err(DesktopError::Occluded(format!(
                        "taskbar covers drag end ({}, {}) at {rect:?}",
                        to.0, to.1
                    )));
                }
                self.motion(from)?;
                self.set(Held::Button(*button), true)?;
                self.travel(id, from, to, &monitors).await?;
                self.set(Held::Button(*button), false)?;
            }
            Primitive::Stroke { points, button } => {
                if points.is_empty() {
                    return Err(DesktopError::InvalidInput("empty stroke".into()));
                }
                let pixels: Vec<(i32, i32)> = points
                    .iter()
                    .map(|p| p.to_pixel(bounds))
                    .collect::<Result<_, _>>()?;
                self.motion(pixels[0])?;
                self.set(Held::Button(*button), true)?;
                let step_ms = if pixels.len() > 16 { 5 } else { 8 };
                for pair in pixels.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let dx = f64::from(b.0) - f64::from(a.0);
                    let dy = f64::from(b.1) - f64::from(a.1);
                    let dist = dx.hypot(dy);
                    let sub = (dist / 22.0).ceil().clamp(1.0, 12.0) as usize;
                    for s in 1..=sub {
                        let t = s as f64 / sub as f64;
                        let px = (f64::from(a.0) + dx * t).round() as i32;
                        let py = (f64::from(a.1) + dy * t).round() as i32;
                        self.wait_until(Instant::now() + Duration::from_millis(step_ms))
                            .await?;
                        if !monitors.is_empty()
                            && !monitors.iter().any(|m| m.bounds.contains(px, py))
                        {
                            continue;
                        }
                        self.motion((px, py))?;
                    }
                }
                self.resolve_current(id)?;
                self.set(Held::Button(*button), false)?;
            }
            Primitive::Scroll { target, delta } => {
                let px_target = target.to_pixel(bounds)?;
                if let Some(rect) = self.driver.shell_covering(px_target.0, px_target.1) {
                    return Err(DesktopError::Occluded(format!(
                        "taskbar covers scroll target ({}, {}) at {rect:?}",
                        px_target.0, px_target.1
                    )));
                }
                self.glide_to(id, px_target, &monitors).await?;
                tokio::task::yield_now().await;
                self.check()?;
                self.resolve_current(id)?;
                let notches = delta.unsigned_abs().min(MAX_SCROLL_NOTCHES);
                let step = delta.signum();
                for i in 0..notches {
                    if i > 0 {
                        self.wait_until(Instant::now() + Duration::from_millis(12))
                            .await?;
                    }
                    self.check()?;
                    self.driver.wheel(step)?;
                    self.driver.core().wheel(step);
                }
            }
            Primitive::Key { chord } => {
                if chord.is_empty() || chord.iter().any(String::is_empty) {
                    return Err(DesktopError::InvalidInput("chord".into()));
                }
                let mut canonical = Vec::with_capacity(chord.len());
                for key in chord {
                    let norm = canonical_key_name(key);
                    if norm.is_empty() {
                        return Err(DesktopError::InvalidInput("chord".into()));
                    }
                    self.driver.validate_key(&norm)?;
                    if canonical.contains(&norm) {
                        return Err(DesktopError::InvalidInput(format!("duplicate key {key}")));
                    }
                    canonical.push(norm);
                }
                {
                    let held = self
                        .driver
                        .core()
                        .held
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    for key in &canonical {
                        if held.contains(&Held::Key(key.clone())) {
                            return Err(DesktopError::InvalidInput(format!(
                                "duplicate Held::Key({key:?})"
                            )));
                        }
                    }
                }
                for key in &canonical {
                    self.set(Held::Key(key.clone()), true)?;
                    tokio::task::yield_now().await;
                }
                if self.driver.auto_scope_multi_monitor() {
                    // Hold chord briefly so Windows apps and browsers reliably observe the combo.
                    self.wait_until(Instant::now() + Duration::from_millis(20))
                        .await?;
                }
                for key in canonical.iter().rev() {
                    self.set(Held::Key(key.clone()), false)?;
                }
            }
            Primitive::PressHold { key, duration } => {
                let norm = canonical_key_name(key);
                if norm.is_empty() {
                    return Err(DesktopError::InvalidInput("press_hold key".into()));
                }
                self.driver.validate_key(&norm)?;
                let hold = (*duration).min(Duration::from_millis(3000));
                {
                    let held = self
                        .driver
                        .core()
                        .held
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if held.contains(&Held::Key(norm.clone())) {
                        return Err(DesktopError::InvalidInput(format!(
                            "duplicate Held::Key({norm:?})"
                        )));
                    }
                }
                self.set(Held::Key(norm.clone()), true)?;
                let wait_res = if !hold.is_zero() {
                    self.wait_until(Instant::now() + hold).await
                } else {
                    Ok(())
                };
                let release_res = self.set(Held::Key(norm), false);
                wait_res?;
                release_res?;
            }
            Primitive::Text(text) => {
                tokio::select! {
                    biased;
                    _ = self.token.cancelled() => return Err(DesktopError::Cancelled),
                    _ = self.interrupted.cancelled() => return Err(DesktopError::Cancelled),
                    result = self.driver.type_text(text) => result?,
                }
            }
        }
        self.check()
    }
}

impl<D: Driver> DesktopBackend for D {
    fn observe(&self, request: CaptureRequest) -> BoxFuture<'_, Result<Observation, DesktopError>> {
        let driver = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || observe(&driver, request))
                .await
                .map_err(|e| DesktopError::Backend(e.to_string()))?
        })
    }

    fn apply(
        &self,
        observation_id: u64,
        primitive: Primitive,
        token: CancellationToken,
    ) -> BoxFuture<'_, Result<Receipt, DesktopError>> {
        let core = self.core();
        let interrupted = core
            .interrupt
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Box::pin(async move {
            let _serial = core.actions.lock().await;
            let started_at = Instant::now();
            let mut action = Action {
                driver: self,
                token,
                interrupted,
                armed: true,
            };
            let result = action.run(observation_id, &primitive).await;
            action.armed = false;
            if let Err(e) = result {
                core.release(self)?;
                return Err(e);
            }
            self.record(primitive);
            Ok(Receipt {
                observation_id,
                started_at,
                completed_at: Instant::now(),
            })
        })
    }

    fn events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>> {
        self.input_events()
    }

    fn release_all_inputs(&self) -> BoxFuture<'_, Result<(), DesktopError>> {
        Box::pin(async move {
            std::mem::take(
                &mut *self
                    .core()
                    .interrupt
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
            )
            .cancel();
            self.core().release(self)
        })
    }

    fn capabilities(&self) -> Capabilities {
        self.caps()
    }

    fn capture_backend(&self) -> Option<&'static str> {
        Driver::capture_backend(self)
    }

    fn focus_identity(&self) -> Option<FocusIdentity> {
        Driver::focus_identity(self)
    }

    fn shell_covering(&self, x: i32, y: i32) -> Option<Rect> {
        Driver::shell_covering(self, x, y)
    }

    fn coverage_check(&self, bounds: Rect) -> Result<(), DesktopError> {
        Driver::coverage_check(self, bounds)
    }

    fn observe_semantics(&self) -> Result<Vec<SemanticNode>, DesktopError> {
        Driver::observe_semantics(self)
    }

    fn act_semantic(
        &self,
        node_id: u64,
        op: SemanticOp,
        keep_mouse_free: bool,
    ) -> Result<Option<String>, DesktopError> {
        Driver::act_semantic(self, node_id, op, keep_mouse_free)
    }

    fn clipboard_write_text(&self, text: &str) -> Result<(), DesktopError> {
        Driver::clipboard_write_text(self, text)
    }

    fn clipboard_write_files(&self, paths: &[String]) -> Result<(), DesktopError> {
        Driver::clipboard_write_files(self, paths)
    }

    fn tile_hashes(
        &self,
        bounds: Rect,
        roi: Option<Rect>,
        tile_px: u32,
    ) -> Result<Vec<u64>, DesktopError> {
        Driver::tile_hashes(self, bounds, roi, tile_px)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, x: i32, y: i32, width: u32, height: u32, primary: bool) -> MonitorInfo {
        MonitorInfo {
            id: id.into(),
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            scale_factor: 1.0,
            primary,
        }
    }

    fn win(title: &str, app: Option<&str>, bounds: Option<Rect>) -> WindowInfo {
        WindowInfo {
            id: "1".into(),
            title: title.into(),
            app: app.map(Into::into),
            bounds,
            ..Default::default()
        }
    }

    #[test]
    fn single_monitor_returns_none() {
        let monitors = vec![mon("primary", 0, 0, 1920, 1080, true)];
        let active = win("Browser", Some("Chrome_WidgetWin_1"), Some(monitors[0].bounds));
        assert_eq!(
            select_active_monitor_bounds(&monitors, Some(&active), Some((500, 500, false, false))),
            None
        );
    }

    #[test]
    fn dual_monitor_pointer_takes_priority_over_active_window() {
        let left = mon("left", 0, 0, 1920, 1080, true);
        let right = mon("right", 1920, 0, 2560, 1440, false);
        let monitors = vec![left.clone(), right.clone()];
        let active = win(
            "Docs",
            Some("Chrome_WidgetWin_1"),
            Some(Rect {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            }),
        );
        assert_eq!(
            select_active_monitor_bounds(
                &monitors,
                Some(&active),
                Some((2500, 500, false, false))
            ),
            Some(right.bounds)
        );
    }

    #[test]
    fn pointer_absent_or_in_gap_falls_back_to_non_terminal_window() {
        let left = mon("left", 0, 0, 1920, 1080, true);
        let right = mon("right", 1920, 0, 2560, 1440, false);
        let monitors = vec![left, right.clone()];
        let active = win(
            "Figma",
            Some("Chrome_WidgetWin_1"),
            Some(Rect {
                x: 2000,
                y: 100,
                width: 1200,
                height: 900,
            }),
        );
        // Pointer absent
        assert_eq!(
            select_active_monitor_bounds(&monitors, Some(&active), None),
            Some(right.bounds)
        );
        // Pointer in L-shaped display gap below the shorter left monitor
        assert_eq!(
            select_active_monitor_bounds(
                &monitors,
                Some(&active),
                Some((500, 1300, false, false))
            ),
            Some(right.bounds)
        );
    }

    #[test]
    fn straddling_window_selects_monitor_with_largest_intersection() {
        let left = mon("left", 0, 0, 1920, 1080, true);
        let right = mon("right", 1920, 0, 1920, 1080, false);
        let monitors = vec![left.clone(), right.clone()];

        // 300px on left, 700px on right -> selects right
        let mostly_right = win(
            "Editor",
            Some("Chrome_WidgetWin_1"),
            Some(Rect {
                x: 1620,
                y: 100,
                width: 1000,
                height: 800,
            }),
        );
        assert_eq!(
            select_active_monitor_bounds(&monitors, Some(&mostly_right), None),
            Some(right.bounds)
        );

        // 800px on left, 200px on right -> selects left
        let mostly_left = win(
            "Editor",
            Some("Chrome_WidgetWin_1"),
            Some(Rect {
                x: 1120,
                y: 100,
                width: 1000,
                height: 800,
            }),
        );
        assert_eq!(
            select_active_monitor_bounds(&monitors, Some(&mostly_left), None),
            Some(left.bounds)
        );
    }

    #[test]
    fn terminal_windows_fall_back_to_primary_monitor() {
        let primary = mon("primary", 0, 0, 1920, 1080, true);
        let secondary = mon("secondary", 1920, 0, 2560, 1440, false);
        let monitors = vec![primary.clone(), secondary.clone()];
        let on_secondary = Some(Rect {
            x: 2000,
            y: 100,
            width: 1000,
            height: 700,
        });

        for active in [
            win("Terminal", Some("Cascadia_Hosting_Window_Class"), on_secondary),
            win("Windows PowerShell", Some("OtherClass"), on_secondary),
            win("DeskDive Control", Some("OtherClass"), on_secondary),
        ] {
            assert_eq!(
                select_active_monitor_bounds(&monitors, Some(&active), None),
                Some(primary.bounds)
            );
        }
    }

    #[test]
    fn negative_x_secondary_monitor_selected_by_pointer_and_window() {
        let neg_left = mon("left", -2560, 0, 2560, 1440, false);
        let primary = mon("primary", 0, 0, 1920, 1080, true);
        let monitors = vec![neg_left.clone(), primary.clone()];

        // Pointer on negative-X secondary monitor
        assert_eq!(
            select_active_monitor_bounds(&monitors, None, Some((-1200, 600, false, false))),
            Some(neg_left.bounds)
        );

        // Window mostly on negative-X secondary monitor with no pointer
        let straddling_neg = win(
            "Browser",
            Some("Chrome_WidgetWin_1"),
            Some(Rect {
                x: -900,
                y: 100,
                width: 1000,
                height: 800,
            }),
        );
        assert_eq!(
            select_active_monitor_bounds(&monitors, Some(&straddling_neg), None),
            Some(neg_left.bounds)
        );
    }

    #[test]
    fn canonical_key_names_collapse_aliases() {
        assert_eq!(canonical_key_name("control"), "Ctrl");
        assert_eq!(canonical_key_name("Ctrl"), "Ctrl");
        assert_eq!(canonical_key_name("Win"), "Super");
        assert_eq!(canonical_key_name("windows"), "Super");
        assert_eq!(canonical_key_name("Super"), "Super");
        assert_eq!(canonical_key_name("Esc"), "Escape");
        assert_eq!(canonical_key_name("Return"), "Enter");
        assert_eq!(canonical_key_name("A"), "a");
    }
}
