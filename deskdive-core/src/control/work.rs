//! One in-flight operation. Only the owner polls this future, so cancellation
//! never leaves a detached task able to inject input into a later generation.
use std::future::Future;
use tokio_util::sync::CancellationToken;

use crate::{
    desktop::{DesktopError, Primitive, SemanticNode, SemanticOp},
    models::{Check, Ctx, Motor, MotorGoal, OsPredicate, Verify, motor::telemetry},
};

use super::*;

pub(super) struct Work {
    pub ctx: Ctx,
    pub desktop: Arc<dyn DesktopBackend>,
    pub verify: Arc<dyn Verify>,
    pub motor: Arc<dyn Motor>,
    pub continuous: bool,
    pub marker: Option<OverlayShape>,
    pub overlay: Arc<dyn Overlay>,
    pub capture_request: CaptureRequest,
    pub last: Option<Observation>,
}

fn tile_change_fraction(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    if a.len() != b.len() {
        return 1.0;
    }
    let changed = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
    changed as f64 / a.len() as f64
}

fn clip_200(text: &str) -> String {
    text.chars().take(200).collect()
}

fn semantic_contains_needle(nodes: &[SemanticNode], needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    let mut joined = String::new();
    for node in nodes {
        if node.secure || node.role == "password" {
            continue;
        }
        for part in [
            node.title.as_deref(),
            node.label.as_deref(),
            node.value.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.to_lowercase().contains(needle_lower) {
                return true;
            }
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(trimmed);
            // Keep a sliding tail large enough for joined neighboring text labels.
            if joined.len() > 2048 {
                let drop_from = joined.len() - 1024;
                let cut = joined
                    .char_indices()
                    .find(|&(i, _)| i >= drop_from)
                    .map_or(0, |(i, _)| i);
                joined.drain(..cut);
            }
        }
    }
    joined.to_lowercase().contains(needle_lower)
}

fn parse_file_paths(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty clipboard file list".into());
    }
    let paths: Vec<String> = if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<String>>(trimmed)
            .map_err(|_| "clipboard_paste_files target must be a JSON string array or newline paths".to_owned())?
    } else {
        trimmed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect()
    };
    if paths.is_empty() {
        return Err("Empty clipboard file list".into());
    }
    Ok(paths)
}

fn node_label(node: &SemanticNode) -> String {
    [
        node.title.as_deref(),
        node.label.as_deref(),
        node.id.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

fn resolve_ui_interact_node<'a>(
    nodes: &'a [SemanticNode],
    spec: &gate::UiInteractSpec,
) -> Result<&'a SemanticNode, String> {
    if let Some(id) = spec.node_id {
        return nodes
            .iter()
            .find(|n| n.node_id == id)
            .ok_or_else(|| format!("UIA node #{id} not found"));
    }
    let needle = spec
        .target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ui_interact requires target or node_id".to_owned())?;
    let lower = needle.to_lowercase();
    let exact: Vec<&SemanticNode> = nodes
        .iter()
        .filter(|n| {
            !n.secure
                && n.role != "password"
                && [n.title.as_deref(), n.label.as_deref(), n.id.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|s| s.trim().eq_ignore_ascii_case(needle))
        })
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    if exact.len() > 1 {
        return Err(format!("Ambiguous UIA target '{needle}' ({} matches)", exact.len()));
    }
    let partial: Vec<&SemanticNode> = nodes
        .iter()
        .filter(|n| {
            n.enabled
                && !n.secure
                && n.role != "password"
                && [n.title.as_deref(), n.label.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|s| s.to_lowercase().contains(&lower))
        })
        .collect();
    if partial.len() == 1 {
        return Ok(partial[0]);
    }
    if partial.is_empty() {
        return Err(format!("No UIA control matching '{needle}'"));
    }
    Err(format!(
        "Ambiguous UIA target '{needle}' ({} partial matches)",
        partial.len()
    ))
}

impl Work {
    pub async fn wait<T, E: Into<ControlError>>(
        &self,
        future: impl Future<Output = Result<T, E>>,
    ) -> Result<T, ControlError> {
        tokio::select! {
            biased;
            _ = self.ctx.cancellation_token.cancelled() => Err(ModelError::Cancelled.into()),
            _ = tokio::time::sleep_until(self.ctx.deadline) => {
                self.ctx.cancellation_token.cancel();
                Err(ModelError::DeadlineExceeded.into())
            }
            result = future => result.map_err(Into::into),
        }
    }

    pub(super) async fn capture_raw(
        &self,
        request: CaptureRequest,
        stop: Option<&CancellationToken>,
    ) -> Result<Observation, ControlError> {
        if stop.is_some_and(CancellationToken::is_cancelled)
            || self.ctx.cancellation_token.is_cancelled()
        {
            return Err(ModelError::Cancelled.into());
        }
        if Instant::now() >= self.ctx.deadline {
            self.ctx.cancellation_token.cancel();
            return Err(ModelError::DeadlineExceeded.into());
        }
        let observe = async {
            self.wait(self.overlay.hide_for_capture()).await?;
            self.wait(self.desktop.observe(request)).await
        };
        let result = match stop {
            Some(local) => tokio::select! {
                biased;
                _ = local.cancelled() => Err(ModelError::Cancelled.into()),
                frame = observe => frame,
            },
            None => observe.await,
        };
        // Local playback completion must drain restoration without cancelling the command.
        let restored = self.overlay.restore_after_capture().await;
        match result {
            Ok(observation) => {
                restored?;
                Ok(observation)
            }
            Err(ControlError::Model(ModelError::Cancelled))
                if stop.is_some_and(CancellationToken::is_cancelled)
                    && !self.ctx.cancellation_token.is_cancelled() =>
            {
                restored?;
                Err(ModelError::Cancelled.into())
            }
            Err(err) => Err(err),
        }
    }

    pub async fn release_all(&self) -> Result<(), ControlError> {
        let started = Instant::now();
        let result = self.desktop.release_all_inputs().await;
        telemetry::record_release(started.elapsed());
        Ok(result?)
    }

    pub async fn capture(&mut self, request: CaptureRequest) -> Result<Observation, ControlError> {
        let observation = self.capture_raw(request.clone(), None).await?;
        self.capture_request = request;
        self.last = Some(observation.clone());
        Ok(observation)
    }

    pub async fn before(&mut self) -> Result<Observation, ControlError> {
        match &self.last {
            Some(value) => Ok(value.clone()),
            None => self.capture(self.capture_request.clone()).await,
        }
    }

    // A failed refresh after an input cannot leave its original frame current.
    pub async fn after_with_settle(&mut self, settle_ms: u64) -> Result<Observation, ResultMsg> {
        let real_desktop = self.ctx.deadline.saturating_duration_since(Instant::now())
            > Duration::from_secs(45);
        if real_desktop && settle_ms > 0 {
            tokio::select! {
                _ = self.ctx.cancellation_token.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_millis(settle_ms)) => {}
            }
        }
        self.last = None;
        self.capture(self.capture_request.clone())
            .await
            .map_err(|err| ResultMsg::Failed(format!("Action executed. Capture failed: {err}")))
    }

    pub(super) async fn apply_now(
        &self,
        id: u64,
        primitive: Primitive,
    ) -> Result<Receipt, ControlError> {
        if self.ctx.cancellation_token.is_cancelled() {
            return Err(DesktopError::Cancelled.into());
        }
        self.wait(
            self.desktop
                .apply(id, primitive, self.ctx.cancellation_token.clone()),
        )
        .await
    }

    pub async fn apply(&self, id: u64, primitive: Primitive) -> Result<Receipt, ControlError> {
        // Even a backend returning immediately must give pending takeover events
        // a chance to preempt the next primitive in a burst.
        tokio::task::yield_now().await;
        self.apply_now(id, primitive).await
    }

    async fn drive_fresh(
        &mut self,
        before: &mut Observation,
        goal: MotorGoal,
        reviewed: bool,
    ) -> Result<Result<Receipt, String>, ControlError> {
        if self.continuous
            && motion::needs_continuous_samples(&goal)
            && before.captured_at.elapsed() >= motion::FRAME_PERIOD
        {
            let fresh = self.capture(self.capture_request.clone()).await?;
            if reviewed && let Gate::Block(reason) = gate::recheck(before, &fresh) {
                return Ok(Err(reason));
            }
            *before = fresh;
        }
        self.drive(before, goal).await.map(Ok)
    }

    async fn wait_for(
        &mut self,
        condition: WaitCondition,
        timeout_ms: u64,
        poll_ms: Option<u64>,
        roi: Option<Rect>,
        min_change_fraction: Option<f64>,
    ) -> Result<ResultMsg, ControlError> {
        let started_at = Instant::now();
        let capped_ms = if timeout_ms == 0 {
            3_000
        } else {
            timeout_ms.min(10_000)
        };
        let poll = Duration::from_millis(poll_ms.unwrap_or(90).clamp(40, 250));
        let deadline = (started_at + Duration::from_millis(capped_ms)).min(self.ctx.deadline);
        let observation_id = self
            .last
            .as_ref()
            .map(|o| o.observation_id)
            .unwrap_or_default();

        let reason = match condition {
            WaitCondition::Change => {
                let threshold = min_change_fraction.unwrap_or(0.01).clamp(0.0001, 1.0);
                let bounds = match &self.last {
                    Some(o) => o.bounds,
                    None => self.capture(self.capture_request.clone()).await?.bounds,
                };
                let tile_baseline = self.desktop.tile_hashes(bounds, roi, 32).ok();
                let frame_baseline = if tile_baseline.is_none() {
                    Some(self.before().await?.frame)
                } else {
                    None
                };
                let mut hit = false;
                while Instant::now() < deadline {
                    tokio::select! {
                        biased;
                        _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                        _ = tokio::time::sleep(poll) => {}
                    }
                    if let Some(base) = &tile_baseline {
                        if let Ok(cur) = self.desktop.tile_hashes(bounds, roi, 32)
                            && tile_change_fraction(base, &cur) >= threshold
                        {
                            hit = true;
                            break;
                        }
                    } else if let Some(base_frame) = &frame_baseline {
                        let cur_obs = self.capture(self.capture_request.clone()).await?;
                        let delta = crate::models::verify::screen_delta(base_frame, &cur_obs.frame);
                        if f64::from(delta.changed_ratio) >= threshold {
                            hit = true;
                            break;
                        }
                    }
                }
                if !hit {
                    return Ok(ResultMsg::Failed("wait_for timed out".into()));
                }
                "Screen changed"
            }
            WaitCondition::TextAppears(needle) => {
                let clean = needle.trim().to_lowercase();
                if clean.is_empty() {
                    return Ok(ResultMsg::Failed("Empty wait_for needle".into()));
                }
                let mut hit = false;
                loop {
                    match self.desktop.observe_semantics() {
                        Ok(nodes) => {
                            if semantic_contains_needle(&nodes, &clean) {
                                hit = true;
                                break;
                            }
                        }
                        Err(DesktopError::Unavailable(_)) => {
                            return Ok(ResultMsg::Failed("UIA unavailable for wait_for".into()));
                        }
                        Err(_) => {}
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                        _ = tokio::time::sleep(poll) => {}
                    }
                }
                if !hit {
                    return Ok(ResultMsg::Failed("wait_for timed out".into()));
                }
                "Expected UIA text appeared"
            }
            WaitCondition::TextGone(needle) => {
                let clean = needle.trim().to_lowercase();
                if clean.is_empty() {
                    return Ok(ResultMsg::Failed("Empty wait_for needle".into()));
                }
                let mut hit = false;
                loop {
                    match self.desktop.observe_semantics() {
                        Ok(nodes) => {
                            if !semantic_contains_needle(&nodes, &clean) {
                                hit = true;
                                break;
                            }
                        }
                        Err(DesktopError::Unavailable(_)) => {
                            return Ok(ResultMsg::Failed("UIA unavailable for wait_for".into()));
                        }
                        Err(_) => {}
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                        _ = tokio::time::sleep(poll) => {}
                    }
                }
                if !hit {
                    return Ok(ResultMsg::Failed("wait_for timed out".into()));
                }
                "Expected UIA text disappeared"
            }
            WaitCondition::TitleContains(needle) => {
                let clean = needle.trim().to_lowercase();
                if clean.is_empty() {
                    return Ok(ResultMsg::Failed("Empty wait_for needle".into()));
                }
                let mut hit = false;
                loop {
                    let title = foreground_title_fast().or_else(|| {
                        self.last
                            .as_ref()
                            .and_then(|o| o.active_window.as_ref())
                            .map(|w| w.title.clone())
                    });
                    if title
                        .as_deref()
                        .is_some_and(|t| t.to_lowercase().contains(&clean))
                    {
                        hit = true;
                        break;
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                        _ = tokio::time::sleep(poll) => {}
                    }
                }
                if !hit {
                    return Ok(ResultMsg::Failed("wait_for timed out".into()));
                }
                "Window title matched"
            }
        };

        Ok(ResultMsg::Verified(Evidence {
            observation_id,
            verdict: Verdict::Confirmed {
                reason: reason.into(),
            },
            elapsed: started_at.elapsed(),
        }))
    }

    async fn execute_ui_interact(
        &self,
        raw_target: &str,
        observation_id: u64,
        started_at: Instant,
    ) -> Result<ResultMsg, ControlError> {
        let spec = gate::parse_ui_interact(raw_target)
            .map_err(|msg| ControlError::InvalidRequest(msg.into()))?;
        let keep_mouse_free = crate::models::brain::live_media::is_keep_mouse_free();
        let nodes = self.desktop.observe_semantics()?;
        if spec.action == "snapshot" {
            let summary: Vec<serde_json::Value> = nodes
                .iter()
                .filter(|n| !n.secure && n.role != "password")
                .take(40)
                .map(|n| {
                    serde_json::json!({
                        "node_id": n.node_id,
                        "role": n.role,
                        "title": n.title,
                        "label": n.label,
                        "enabled": n.enabled,
                        "focused": n.focused,
                        "value": n.value,
                        "toggle_state": n.toggle_state,
                    })
                })
                .collect();
            return Ok(ResultMsg::Verified(Evidence {
                observation_id,
                verdict: Verdict::Confirmed {
                    reason: serde_json::Value::Array(summary).to_string(),
                },
                elapsed: started_at.elapsed(),
            }));
        }
        let node = resolve_ui_interact_node(&nodes, &spec)
            .map_err(ControlError::InvalidRequest)?;
        let label = node_label(node);
        let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
            == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
        if !is_turbo
            && !matches!(spec.action.as_str(), "read_text")
            && gate::high_risk_headless(&label)
        {
            return Ok(ResultMsg::Failed(format!(
                "Blocked high-risk UIA control: {label}"
            )));
        }
        let node_id = node.node_id;
        match spec.action.as_str() {
            "read_text" => {
                if node.secure || node.role == "password" {
                    return Ok(ResultMsg::Failed(
                        "Cannot read text from a password field".into(),
                    ));
                }
                let text = self
                    .desktop
                    .act_semantic(node_id, SemanticOp::ReadText, keep_mouse_free)?;
                Ok(ResultMsg::Verified(Evidence {
                    observation_id,
                    verdict: Verdict::Confirmed {
                        reason: clip_200(text.as_deref().or(node.value.as_deref()).unwrap_or("")),
                    },
                    elapsed: started_at.elapsed(),
                }))
            }
            "focus" => {
                self.desktop
                    .act_semantic(node_id, SemanticOp::Focus, keep_mouse_free)?;
                Ok(executed(
                    Receipt {
                        observation_id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    None,
                ))
            }
            "set_value" => {
                if node.secure || node.role == "password" {
                    return Ok(ResultMsg::Failed(
                        "Cannot set value on a password field".into(),
                    ));
                }
                let value = spec.value.unwrap_or_default();
                self.desktop
                    .act_semantic(node_id, SemanticOp::Insert(value), keep_mouse_free)?;
                Ok(executed(
                    Receipt {
                        observation_id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    None,
                ))
            }
            "toggle" => {
                let before_toggle = node.toggle_state.or_else(|| {
                    self.desktop
                        .act_semantic(node_id, SemanticOp::ReadToggle, keep_mouse_free)
                        .ok()
                        .flatten()
                        .and_then(|v| match v.as_str() {
                            "true" => Some(true),
                            "false" => Some(false),
                            _ => None,
                        })
                });
                let after_raw =
                    self.desktop
                        .act_semantic(node_id, SemanticOp::Press, keep_mouse_free)?;
                let after_toggle = after_raw
                    .as_deref()
                    .and_then(|v| match v {
                        "true" => Some(true),
                        "false" => Some(false),
                        _ => None,
                    })
                    .or_else(|| {
                        self.desktop
                            .act_semantic(node_id, SemanticOp::ReadToggle, keep_mouse_free)
                            .ok()
                            .flatten()
                            .and_then(|v| match v.as_str() {
                                "true" => Some(true),
                                "false" => Some(false),
                                _ => None,
                            })
                    });
                if let (Some(b), Some(a)) = (before_toggle, after_toggle)
                    && b == a
                {
                    return Ok(ResultMsg::Failed(format!(
                        "Toggle state unchanged ({a}) after acting on node #{node_id}"
                    )));
                }
                Ok(ResultMsg::Verified(Evidence {
                    observation_id,
                    verdict: Verdict::Confirmed {
                        reason: format!("Toggle node #{node_id} -> {after_toggle:?}"),
                    },
                    elapsed: started_at.elapsed(),
                }))
            }
            "invoke" | "select" | "expand" => {
                self.desktop
                    .act_semantic(node_id, SemanticOp::Press, keep_mouse_free)?;
                Ok(executed(
                    Receipt {
                        observation_id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    None,
                ))
            }
            _ => Ok(ResultMsg::Failed("Unsupported ui_interact action".into())),
        }
    }

    async fn send_paste_chord(&self, id: u64) -> Result<Receipt, ControlError> {
        self.wait(async {
            tokio::time::sleep(Duration::from_millis(15)).await;
            Ok::<_, ModelError>(())
        })
        .await?;
        let modifier = if cfg!(target_os = "macos") {
            "Meta"
        } else {
            "Ctrl"
        };
        self.apply(
            id,
            Primitive::Key {
                chord: vec![modifier.into(), "v".into()],
            },
        )
        .await
    }

    #[allow(dead_code)]
    pub async fn execute(&mut self, update: Update) -> Result<ResultMsg, ControlError> {
        self.execute_with_capture(update, true).await
    }

    pub async fn execute_with_capture(
        &mut self,
        update: Update,
        capture_after: bool,
    ) -> Result<ResultMsg, ControlError> {
        telemetry::scope_motion(self.execute_inner(update, capture_after)).await
    }

    async fn execute_inner(
        &mut self,
        update: Update,
        capture_after: bool,
    ) -> Result<ResultMsg, ControlError> {
        if self.ctx.cancellation_token.is_cancelled() {
            return Err(ModelError::Cancelled.into());
        }
        if let Update::Ready(Action::WaitFor {
            condition,
            timeout_ms,
            poll_ms,
            roi,
            min_change_fraction,
        }) = update
        {
            return self
                .wait_for(condition, timeout_ms, poll_ms, roi, min_change_fraction)
                .await;
        }
        if let Update::Ready(Action::Wait(delay)) = update {
            let started_at = Instant::now();
            let clamped = delay.min(Duration::from_secs(4));
            let until = started_at
                .checked_add(clamped)
                .ok_or_else(|| ControlError::InvalidRequest("Invalid wait".into()))?;
            tokio::select! {
                _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                _ = tokio::time::sleep_until(until) => {}
            }
            let observation_id = if self.desktop.capabilities().capture {
                self.capture(self.capture_request.clone())
                    .await?
                    .observation_id
            } else {
                self.last
                    .as_ref()
                    .map(|o| o.observation_id)
                    .unwrap_or_default()
            };
            return Ok(executed(
                Receipt {
                    observation_id,
                    started_at,
                    completed_at: Instant::now(),
                },
                None,
            ));
        }
        if matches!(update, Update::Ready(Action::Inspect { target: None })) {
            let started_at = Instant::now();
            let observation_id = self
                .capture(self.capture_request.clone())
                .await?
                .observation_id;
            return Ok(executed(
                Receipt {
                    observation_id,
                    started_at,
                    completed_at: Instant::now(),
                },
                None,
            ));
        }
        let mut before = self.before().await?;
        let id = before.observation_id;
        let started_at = Instant::now();
        let reviewed = matches!(
            gate::classify(&update, 0, Duration::ZERO),
            Gate::Review { .. }
        );
        let mut predicate = None;
        let mut grounded = false;
        let mut effect = String::new();
        let keep_mouse_free = crate::models::brain::live_media::is_keep_mouse_free();
        let receipt = match update {
            Update::SemanticAction {
                intent,
                target,
                expected_effect,
            } => {
                effect = expected_effect;
                match intent.to_ascii_lowercase().as_str() {
                    "clipboard_paste" => {
                        if target.is_empty() {
                            self.send_paste_chord(id).await?
                        } else {
                            match self.desktop.clipboard_write_text(&target) {
                                Ok(()) => self.send_paste_chord(id).await?,
                                Err(DesktopError::Unavailable(_)) => {
                                    self.apply(id, Primitive::Text(target)).await?
                                }
                                Err(err) => return Err(err.into()),
                            }
                        }
                    }
                    "clipboard_paste_files" | "clipboard_files" => {
                        let paths = parse_file_paths(&target)
                            .map_err(ControlError::InvalidRequest)?;
                        self.desktop.clipboard_write_files(&paths)?;
                        if effect.eq_ignore_ascii_case("stage_only") {
                            return Ok(executed(
                                Receipt {
                                    observation_id: id,
                                    started_at,
                                    completed_at: Instant::now(),
                                },
                                None,
                            ));
                        }
                        self.send_paste_chord(id).await?
                    }
                    "ui_interact" => {
                        return self.execute_ui_interact(&target, id, started_at).await;
                    }
                    "focus_window" if native::focused(&before, &target) => {
                        return Ok(ResultMsg::Verified(Evidence {
                            observation_id: id,
                            verdict: Verdict::Confirmed {
                                reason: "Window already focused".into(),
                            },
                            elapsed: started_at.elapsed(),
                        }));
                    }
                    "take_screenshot" | "screenshot" => {
                        let path = self.wait(native::take_screenshot_with_path(&target)).await?;
                        let after = match self.after_with_settle(30).await {
                            Ok(frame) => frame,
                            Err(failure) => return Ok(failure),
                        };
                        return Ok(ResultMsg::Verified(Evidence {
                            observation_id: after.observation_id,
                            verdict: Verdict::Confirmed {
                                reason: format!(
                                    "Screenshot captured, copied to Windows Clipboard (ready for Ctrl+V), and saved to {path}"
                                ),
                            },
                            elapsed: started_at.elapsed(),
                        }));
                    }
                    name @ ("open_url" | "search_url" | "open_folder" | "launch_app" | "focus_window") => {
                        let focus_confirmed = self
                            .wait(native::launch_with_cancel(
                                name,
                                &target,
                                self.ctx.cancellation_token.child_token(),
                            ))
                            .await?;
                        if self.ctx.deadline.saturating_duration_since(Instant::now())
                            > Duration::from_secs(45)
                        {
                            let settle = if focus_confirmed {
                                match name {
                                    "launch_app" => 40,
                                    _ => 25,
                                }
                            } else {
                                match name {
                                    "focus_window" => 60,
                                    "launch_app" => 180,
                                    _ => 120,
                                }
                            };
                            tokio::select! {
                                biased;
                                _ = self.ctx.cancellation_token.cancelled() => {
                                    return Err(ModelError::Cancelled.into());
                                }
                                _ = tokio::time::sleep(Duration::from_millis(settle)) => {}
                            }
                        }
                        if name == "focus_window" {
                            predicate = Some(OsPredicate::WindowTitleContains(target));
                        }
                        Receipt {
                            observation_id: id,
                            started_at,
                            completed_at: Instant::now(),
                        }
                    }
                    name if name == "click" || gate::destructive(name) => {
                        let query = if target.trim().is_empty() {
                            intent
                        } else {
                            target
                        };
                        // Route through UIA directly when keep_mouse_free is active and a unique node matches.
                        if keep_mouse_free
                            && let Ok(nodes) = self.desktop.observe_semantics()
                        {
                            let spec = gate::UiInteractSpec {
                                action: "invoke".into(),
                                target: Some(query.clone()),
                                node_id: None,
                                value: None,
                            };
                            if let Ok(node) = resolve_ui_interact_node(&nodes, &spec) {
                                let label = node_label(node);
                                let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
                                    == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
                                if !is_turbo && gate::high_risk_headless(&label) {
                                    return Ok(ResultMsg::Failed(format!(
                                        "Blocked high-risk UIA control: {label}"
                                    )));
                                }
                                let node_id = node.node_id;
                                self.desktop
                                    .act_semantic(node_id, SemanticOp::Press, true)?;
                                return Ok(executed(
                                    Receipt {
                                        observation_id: id,
                                        started_at,
                                        completed_at: Instant::now(),
                                    },
                                    None,
                                ));
                            }
                        }
                        let goal = motion::goal(Action::Click {
                            target: Target::Query(query),
                            button: MouseButton::Left,
                            count: 1,
                        })?;
                        grounded = true;
                        match self.drive_fresh(&mut before, goal, reviewed).await? {
                            Ok(receipt) => receipt,
                            Err(reason) => return Ok(ResultMsg::Failed(reason)),
                        }
                    }
                    _ => return Ok(ResultMsg::Failed("Unsupported semantic action".into())),
                }
            }
            Update::Ready(Action::Key { chord }) => {
                self.apply(id, Primitive::Key { chord }).await?
            }
            Update::Ready(Action::PressHold { key, duration_ms }) => {
                self.apply(
                    id,
                    Primitive::PressHold {
                        key,
                        duration: Duration::from_millis(duration_ms.min(3000)),
                    },
                )
                .await?
            }
            Update::Ready(Action::Text(text)) => {
                let password_focused = self.desktop.focus_identity().is_some_and(|f| f.is_password);
                let receipt = self.apply(id, Primitive::Text(text.clone())).await?;
                if !password_focused && capture_after {
                    if let Ok(nodes) = self.desktop.observe_semantics()
                        && let Some(focused) = nodes.iter().find(|n| n.focused && !n.secure)
                    {
                        let observed = self
                            .desktop
                            .act_semantic(focused.node_id, SemanticOp::ReadText, true)
                            .ok()
                            .flatten()
                            .or_else(|| focused.value.clone())
                            .map(|s| clip_200(&s));
                        if observed.is_some() {
                            effect = "Text entered into focused control.".into();
                            predicate = Some(OsPredicate::UiaTextContains {
                                node_id: Some(focused.node_id),
                                needle: clip_200(&text),
                                observed,
                            });
                        }
                    }
                }
                receipt
            }
            Update::Ready(Action::Draw { strokes }) => {
                if strokes.is_empty() {
                    return Err(ControlError::InvalidRequest("Empty drawing".into()));
                }
                if strokes
                    .iter()
                    .any(|stroke| stroke.is_empty() || !stroke.iter().all(|&p| canvas::point(p)))
                {
                    return Err(ControlError::InvalidRequest(
                        "Invalid drawing stroke".into(),
                    ));
                }
                let mut last_receipt = Receipt {
                    observation_id: id,
                    started_at,
                    completed_at: Instant::now(),
                };
                for stroke in strokes {
                    last_receipt = self
                        .apply(
                            id,
                            Primitive::Stroke {
                                points: stroke,
                                button: MouseButton::Left,
                            },
                        )
                        .await?;
                }
                last_receipt
            }
            Update::Ready(Action::Click {
                target: Target::Node(node_id),
                button: MouseButton::Left,
                count: 1,
            }) => {
                // Prefer zero-mouse-movement UIA invocation for Target::Node left-clicks.
                let is_turbo = crate::models::brain::agent_bridge::load_autonomy_mode()
                    == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
                if let Ok(nodes) = self.desktop.observe_semantics()
                    && let Some(node) = nodes.iter().find(|n| n.node_id == node_id)
                {
                    let label = node_label(node);
                    if !is_turbo && gate::high_risk_headless(&label) {
                        return Ok(ResultMsg::Failed(format!(
                            "Blocked high-risk UIA control: {label}"
                        )));
                    }
                }
                match self
                    .desktop
                    .act_semantic(node_id, SemanticOp::Press, keep_mouse_free)
                {
                    Ok(_) => Receipt {
                        observation_id: id,
                        started_at,
                        completed_at: Instant::now(),
                    },
                    Err(err) if keep_mouse_free => return Err(err.into()),
                    Err(_) => {
                        let goal = motion::goal(Action::Click {
                            target: Target::Node(node_id),
                            button: MouseButton::Left,
                            count: 1,
                        })?;
                        grounded = true;
                        match self.drive_fresh(&mut before, goal, reviewed).await? {
                            Ok(receipt) => receipt,
                            Err(reason) => return Ok(ResultMsg::Failed(reason)),
                        }
                    }
                }
            }
            Update::Ready(action) => {
                effect = match &action {
                    Action::Click { .. } => "The requested target was clicked.",
                    Action::Drag { .. } => "The item moved to its destination.",
                    Action::Scroll { .. } => "The target scrolled.",
                    _ => "",
                }
                .into();
                grounded = true;
                match self
                    .drive_fresh(&mut before, motion::goal(action)?, reviewed)
                    .await?
                {
                    Ok(receipt) => receipt,
                    Err(reason) => return Ok(ResultMsg::Failed(reason)),
                }
            }
            _ => return Ok(ResultMsg::Failed("Unsupported action".into())),
        };
        if effect.is_empty() || !capture_after {
            let grounding =
                grounded.then(|| receipt.started_at.saturating_duration_since(started_at));
            return Ok(executed(receipt, grounding));
        }
        let after = match self
            .after_with_settle(if grounded { 55 } else { 35 })
            .await
        {
            Ok(frame) => frame,
            Err(failure) => return Ok(failure),
        };
        let observation_id = after.observation_id;
        let check = Check {
            before,
            after,
            expected_effect: effect,
            predicate,
            stop_condition: None,
        };
        let verdict = self
            .wait(self.verify.assess(self.ctx.clone(), check))
            .await?;
        Ok(ResultMsg::Verified(Evidence {
            observation_id,
            verdict,
            elapsed: started_at.elapsed(),
        }))
    }
}

#[cfg(windows)]
fn foreground_title_fast() -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        (len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[cfg(not(windows))]
fn foreground_title_fast() -> Option<String> {
    None
}

pub(super) fn executed(receipt: Receipt, grounding: Option<Duration>) -> ResultMsg {
    ResultMsg::Executed {
        timings: Timings {
            queued: Duration::ZERO,
            grounding,
            execution: receipt.completed_at.duration_since(receipt.started_at),
        },
        receipt,
    }
}
