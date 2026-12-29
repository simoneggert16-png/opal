//! One in-flight operation. Only the owner polls this future, so cancellation
//! never leaves a detached task able to inject input into a later generation.
use std::future::Future;
use tokio_util::sync::CancellationToken;

use crate::{
    desktop::Primitive,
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
        if let Update::Ready(Action::Wait(delay)) = update {
            let started_at = Instant::now();
            let is_lichess = self
                .last
                .as_ref()
                .and_then(|o| o.active_window.as_ref())
                .is_some_and(|w| w.title.to_ascii_lowercase().contains("lichess.org"));
            if is_lichess && delay >= Duration::from_millis(600) {
                // Smart Lichess turn-watcher: wait 380ms minimum for our drag to register,
                // then poll the foreground browser title every 90ms and wake up THE INSTANT
                // Lichess switches back to "Du bist am Zug" / "Your turn" / "Partie beendet"!
                let max_wait = delay.min(Duration::from_secs(6));
                let until = started_at + max_wait;
                let min_until = started_at + Duration::from_millis(380);
                tokio::select! {
                    biased;
                    _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                    _ = tokio::time::sleep_until(min_until) => {}
                }
                let mut saw_waiting = false;
                while Instant::now() < until {
                    if let Some(title) = foreground_title_fast() {
                        let lower = title.to_ascii_lowercase();
                        if lower.contains("auf den gegner warten") || lower.contains("waiting for opponent") {
                            saw_waiting = true;
                        } else if lower.contains("partie beendet")
                            || lower.contains("game over")
                            || (saw_waiting && (lower.contains("du bist am zug") || lower.contains("your turn")))
                            || (started_at.elapsed() >= Duration::from_millis(950)
                                && (lower.contains("du bist am zug") || lower.contains("your turn")))
                        {
                            // Brief 90ms paint settle so Lichess renders the move notation row cleanly.
                            self.wait(async {
                                tokio::time::sleep(Duration::from_millis(90)).await;
                                Ok::<_, ModelError>(())
                            })
                            .await?;
                            break;
                        }
                    }
                    tokio::select! {
                        biased;
                        _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                        _ = tokio::time::sleep(Duration::from_millis(90)) => {}
                    }
                }
            } else {
                let clamped = delay.min(Duration::from_secs(4));
                let until = started_at
                    .checked_add(clamped)
                    .ok_or_else(|| ControlError::InvalidRequest("Invalid wait".into()))?;
                tokio::select! {
                    _ = self.ctx.cancellation_token.cancelled() => return Err(ModelError::Cancelled.into()),
                    _ = tokio::time::sleep_until(until) => {}
                }
            }
            // Capture a fresh post-wait frame so animations/game transitions/page loads are
            // immediately visible to the executor on the very next turn!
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
        let receipt = match update {
            Update::SemanticAction {
                intent,
                target,
                expected_effect,
            } => {
                effect = expected_effect;
                match intent.to_ascii_lowercase().as_str() {
                    "clipboard_paste" => {
                        let primitive = if target.is_empty() {
                            let modifier = if cfg!(target_os = "macos") {
                                "Meta"
                            } else {
                                "Ctrl"
                            };
                            Primitive::Key {
                                chord: vec![modifier.into(), "v".into()],
                            }
                        } else {
                            Primitive::Text(target)
                        };
                        self.apply(id, primitive).await?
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
                    name @ ("open_url" | "launch_app" | "focus_window") => {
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
            Update::Ready(Action::Text(text)) => self.apply(id, Primitive::Text(text)).await?,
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
