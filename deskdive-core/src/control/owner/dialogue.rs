//! A Brain stream stays open across tool calls. Both the initiating Brain and
//! a local confirmer can receive the final outcome of a reviewed action.
use futures::{FutureExt, stream};

use super::*;

const DEFERRED_LIMIT: usize = 256;
const MAX_QUEUED_UPDATES: usize = 8;
const MAX_TOTAL_QUEUED: usize = 32;
const MAX_PENDING_FEEDBACK: usize = 64;
const MAX_PENDING_AUDIO: usize = 64;

#[derive(Default)]
pub(super) struct Destination {
    pub caller: Option<Reply<ResultMsg>>,
    pub command_id: Option<String>,
    pub command_reply: Option<Reply<()>>,
    pub queued: Duration,
}

impl From<Reply<ResultMsg>> for Destination {
    fn from(caller: Reply<ResultMsg>) -> Self {
        Self {
            caller: Some(caller),
            ..Self::default()
        }
    }
}

pub(super) enum BrainStep {
    Event(BrainEvent),
    // Reserve the rejected call's place in the ordered response stream.
    Reject(Envelope),
}

impl BrainStep {
    fn envelope(&self) -> Option<&Envelope> {
        match self {
            Self::Event(BrainEvent::Update { envelope, .. }) | Self::Reject(envelope) => {
                Some(envelope)
            }
            _ => None,
        }
    }
}

pub(super) struct Dialogue {
    events: stream::Peekable<stream::Fuse<Output<BrainEvent>>>,
    deferred_updates: VecDeque<BrainStep>,
    deferred_audio: VecDeque<BrainEvent>,
    pending_feedback: VecDeque<BrainInput>,
    pending_audio: VecDeque<Vec<i16>>,
    finishing: bool,
    eof: bool,
    pub epoch: u64,
    opening_generation: u64,
    opening_scene_revision: u64,
    pub deadline: Option<Instant>,
    pub input: mpsc::Sender<BrainInput>,
    _cancel: tokio_util::sync::DropGuard,
}

impl Dialogue {
    pub(super) fn arm_deadline(&mut self, timeout: Duration) {
        self.deadline = Some(Instant::now() + timeout);
    }

    pub(super) fn clear_deadline(&mut self) {
        self.deadline = None;
    }

    fn clear_deferred(&mut self) {
        self.deferred_updates.clear();
        self.deferred_audio.clear();
    }

    fn bind_turn(&self, envelope: &mut Envelope, update: &mut Update, status: &ControlStatus) {
        // The stream keeps its opening Ctx across interruptions. Rebind only
        // that stream's post-barge-in updates, retaining explicit frame/scene fencing.
        if envelope.generation_id == self.opening_generation
            && self.opening_generation != status.generation_id
        {
            let stale_obs = envelope
                .observation_id
                .is_some_and(|obs| Some(obs) != status.observation_id);
            let stale_rev = envelope.scene_revision != self.opening_scene_revision
                && envelope.scene_revision != status.scene_revision;
            if stale_obs || stale_rev {
                return;
            }
            envelope.generation_id = status.generation_id;
            if envelope.observation_id.is_none()
                && envelope.scene_revision == self.opening_scene_revision
            {
                let old_rev = envelope.scene_revision;
                envelope.scene_revision = status.scene_revision;
                if let Update::SceneDelta { base_revision, .. } = update
                    && *base_revision == old_rev
                {
                    *base_revision = status.scene_revision;
                }
            }
        }
    }

    fn defer(&mut self, event: BrainEvent) -> Result<(), String> {
        if self.deferred_updates.len() + self.deferred_audio.len() >= DEFERRED_LIMIT {
            // Stopping reads here could hide a withdrawal behind a full queue.
            return Err(ModelError::Protocol(
                "Too many queued events while waiting for the desktop".into(),
            )
            .to_string());
        }
        match event {
            BrainEvent::Audio(_) => {
                self.deferred_audio.push_back(event);
                Ok(())
            }
            other => {
                if let BrainEvent::Update { envelope, update } = &other {
                    let waiting = self
                        .deferred_updates
                        .iter()
                        .filter(|entry| entry.envelope().is_some());
                    if waiting.clone().count() >= MAX_TOTAL_QUEUED {
                        return Err("Too many queued updates".into());
                    }
                    if waiting
                        .filter(|entry| matches!(entry, BrainStep::Event(_)))
                        .count()
                        >= MAX_QUEUED_UPDATES
                    {
                        if !matches!(update, Update::Begin(_) | Update::Delta(_)) {
                            self.deferred_updates
                                .push_back(BrainStep::Reject(envelope.clone()));
                        }
                        return Ok(());
                    }
                }
                self.deferred_updates.push_back(BrainStep::Event(other));
                Ok(())
            }
        }
    }

    fn prune(&mut self, envelope: &Envelope, live: bool) -> bool {
        let before = self.deferred_updates.len();
        self.deferred_updates.retain(|entry| {
            !entry.envelope().is_some_and(|queued| {
                queued.command_id == envelope.command_id
                    && (live
                        || (queued.session_id == envelope.session_id
                            && queued.generation_id == envelope.generation_id
                            && queued.scene_revision == envelope.scene_revision
                            && (queued.observation_id.is_none()
                                || envelope.observation_id.is_none()
                                || queued.observation_id == envelope.observation_id)))
            })
        });
        self.deferred_updates.len() < before
    }

    pub async fn next_event(
        &mut self,
        has_job: bool,
        reviewing: bool,
        busy: bool,
    ) -> Result<BrainStep, String> {
        loop {
            let can_drain_audio = !reviewing && !self.deferred_audio.is_empty();
            let can_drain_update = !reviewing && !has_job && !self.deferred_updates.is_empty();
            let can_drain = can_drain_audio || can_drain_update;
            // Give a self-waking transport another poll before dispatching a
            // queued action. A withdrawal may be waiting behind a cooperative yield.
            let incoming = tokio::select! {
                biased;
                event = self.events.next(), if !self.eof => event,
                _ = tokio::task::yield_now(), if can_drain => {
                    if !tokio::task::coop::has_budget_remaining() {
                        continue;
                    }
                    if can_drain_audio {
                        return Ok(BrainStep::Event(self.deferred_audio.pop_front().unwrap()));
                    }
                    return Ok(self.deferred_updates.pop_front().unwrap());
                }
                else => return std::future::pending().await,
            };
            let Some(event) = incoming else {
                self.eof = true;
                self.pending_audio.clear();
                return Ok(BrainStep::Event(BrainEvent::Finished));
            };
            let event = event.map_err(|error| error.to_string())?;
            match &event {
                BrainEvent::Interrupted => {}
                BrainEvent::Update {
                    envelope,
                    update: Update::Cancelled(reason),
                } => {
                    // A withdrawal for a queued call must not reach barge_in:
                    // the active job, playback, review and siblings are unrelated.
                    if self.prune(envelope, reason == Update::LIVE_TOOL_CANCELLED) {
                        // Finished can precede the last job's result. Once that job
                        // drains, this withdrawal can be the last event of the turn.
                        if !busy && self.finishing && self.idle() {
                            return Ok(BrainStep::Event(BrainEvent::Finished));
                        }
                        continue;
                    }
                }
                BrainEvent::Finished => {}
                _ => {
                    self.finishing = false;
                    let defer = match event {
                        BrainEvent::Update {
                            update: Update::Ready(Action::Stop),
                            ..
                        } => reviewing,
                        BrainEvent::Update { .. } => {
                            has_job || reviewing || !self.deferred_updates.is_empty()
                        }
                        BrainEvent::TextDelta(_) => {
                            busy || reviewing || !self.deferred_updates.is_empty()
                        }
                        BrainEvent::Audio(_) => reviewing || !self.deferred_audio.is_empty(),
                        BrainEvent::Finished | BrainEvent::Interrupted => false,
                    };
                    if defer {
                        self.defer(event)?;
                        continue;
                    }
                }
            }
            return Ok(BrainStep::Event(event));
        }
    }

    pub fn backlogged(&self) -> Option<mpsc::Sender<BrainInput>> {
        (!self.pending_feedback.is_empty() || !self.pending_audio.is_empty())
            .then(|| self.input.clone())
    }

    pub fn flush_input(&mut self) {
        while let Ok(slot) = self.input.try_reserve() {
            let Some(item) = self
                .pending_feedback
                .pop_front()
                .or_else(|| self.pending_audio.pop_front().map(BrainInput::Audio))
            else {
                break;
            };
            slot.send(item);
        }
        if self.input.is_closed() {
            self.pending_feedback.clear();
            self.pending_audio.clear();
        }
    }

    fn send_audio(&mut self, pcm: Vec<i16>) {
        if self.pending_audio.len() == MAX_PENDING_AUDIO {
            self.pending_audio.pop_front();
        }
        self.pending_audio.push_back(pcm);
        self.flush_input();
    }

    pub(super) fn push_live_observation(&mut self, observation: Observation, scene_revision: u64) {
        // Coalesce unconsumed background observations so pending_feedback stays tiny & fresh.
        self.pending_feedback
            .retain(|item| !matches!(item, BrainInput::Observation { .. }));
        if self.pending_feedback.len() < MAX_PENDING_FEEDBACK {
            self.pending_feedback.push_back(BrainInput::Observation {
                observation,
                scene_revision,
            });
            self.flush_input();
        }
    }

    fn idle(&self) -> bool {
        self.deferred_updates.is_empty()
            && self.deferred_audio.is_empty()
            && self.pending_feedback.is_empty()
    }

    /// True when another planned action update is already queued right behind the current one
    /// (e.g. `[click, text, Enter, wait]` burst), so intermediate throwaway captures can be skipped.
    pub(super) fn has_queued_update(&mut self) -> bool {
        self.deferred_updates
            .iter()
            .any(|step| matches!(step, BrainStep::Event(BrainEvent::Update { .. })))
            || matches!(
                std::pin::Pin::new(&mut self.events).peek().now_or_never(),
                Some(Some(Ok(BrainEvent::Update { .. })))
            )
    }

    // Idle speech has priority. If the previous stream is already finished,
    // apply the onset gate to this PCM instead of sending it to a retiring turn.
    fn finished_now(&mut self) -> bool {
        self.idle()
            && (self.finishing
                || matches!(
                    std::pin::Pin::new(&mut self.events).peek().now_or_never(),
                    Some(None | Some(Ok(BrainEvent::Finished)))
                ))
    }
}

/// A barge-in cancels the reply, but the recognizer still owns the new utterance.
pub(super) struct Microphone {
    pub epoch: u64,
    pub events: Output<SpeechEvent>,
    onset: SpeechOnset,
    _cancel: tokio_util::sync::DropGuard,
}

impl Owner {
    fn maybe_semantics_for_command(&self, text: &str) -> Option<Vec<crate::desktop::SemanticNode>> {
        let lower = text.trim().to_lowercase();
        let wants_button = [
            "press ", "click ", "klick ", "klicke ", "drück ", "drücke ", "drueck ", "druecke ",
            "hey opal", "bitte ", "please ", "can you ", "kannst du ",
        ]
        .iter()
        .any(|p| lower.contains(p));
        wants_button
            .then(|| self.desktop.observe_semantics().ok())
            .flatten()
    }

    pub(super) async fn command(&mut self, text: String, reply: Option<Reply<()>>) {
        let pw_focused = self.is_password_focused();
        if self.config.deadband_px >= 32.0 {
            crate::session_log::record(
                "user_command",
                serde_json::json!({
                    "text": if pw_focused { "[hidden]" } else { text.as_str() },
                    "state": format!("{:?}", self.status.state),
                }),
            );
        }
        let nodes = self
            .desktop
            .capabilities()
            .capture
            .then(|| self.maybe_semantics_for_command(&text))
            .flatten();
        let active = self.last.as_ref().and_then(|o| o.active_window.as_ref());
        let instant = self
            .desktop
            .capabilities()
            .capture
            .then(|| {
                instant::parse_with_context(
                    &text,
                    instant::InstantContext {
                        active_window: active,
                        last_scroll: self.last_scroll,
                        semantic_nodes: nodes.as_deref(),
                    },
                )
            })
            .flatten();
        let error = if matches!(self.status.state, Terminated | Paused | Reviewing) {
            Some(ControlError::Blocked(self.status.state))
        } else if text.trim().is_empty() {
            Some(ControlError::InvalidRequest("Empty command".into()))
        } else {
            instant
                .as_ref()
                .and_then(|action| self.input_error(&action.update))
        };
        if let Some(error) = error {
            if let Some(reply) = reply {
                let _ = reply.send(Err(error));
            }
            return;
        }
        let mut mic = self.speech.take();
        if let Some(microphone) = &mut mic {
            microphone.onset = SpeechOnset::default();
        }
        if let Err(error) = self.interrupt(Running).await {
            if let Some(reply) = reply {
                let _ = reply.send(Err(error));
            }
            return;
        }
        if let Some(microphone) = &mut mic {
            microphone.epoch = self.current_epoch();
        }
        self.speech = mic;
        if self.speech.is_none() {
            self.listen();
        }
        if self.config.deadband_px >= 32.0 {
            self.command_grace_until = Some(Instant::now() + Duration::from_millis(650));
        }
        let Some(action) = instant else {
            self.prepare_brain(BrainInput::Text(text), reply);
            return;
        };
        self.hud_command = Some(Arc::from(text));
        self.submit_instant(action, reply).await;
    }

    pub(super) async fn submit_instant(
        &mut self,
        action: instant::InstantAction,
        reply: Option<Reply<()>>,
    ) {
        self.instant_turn = true;
        self.instant_browser_only = action.browser_only;
        self.instant_at_cursor = action.at_cursor;
        self.submit(
            Envelope {
                session_id: self.status.session_id.clone(),
                generation_id: self.status.generation_id,
                seq: self.status.next_seq,
                command_id: format!("instant-{}", self.status.next_seq),
                observation_id: self.status.observation_id,
                scene_revision: self.status.scene_revision,
            },
            action.update,
            Destination {
                command_reply: reply,
                ..Destination::default()
            },
        )
        .await;
    }

    pub(super) fn prepare_brain(&mut self, input: BrainInput, reply: Option<Reply<()>>) {
        self.hud_command = match &input {
            BrainInput::Text(text) => Some(Arc::from(text.as_str())),
            _ => None,
        };
        let mut work = self.work();
        let request = self.config.capture.clone();
        let scene = self.scene();
        let context = self.hud_context();
        let cues = self.feedback();
        self.active_command = None;
        self.job = Some(Box::pin(async move {
            let result = async {
                work.wait(work.overlay.present_hud(scene, context)).await?;
                cues.send(HudCueKind::Phase(HudPhase::Thinking));
                if work.desktop.capabilities().capture {
                    work.capture(request).await?;
                }
                Ok(input)
            }
            .await;
            (work, Completion::Prompt(reply, result))
        }));
    }

    fn stream_context(&self) -> Ctx {
        let mut ctx = self.context(CancellationToken::new());
        if self.models.capabilities.brain_audio_input {
            // The transport takes a fixed Instant. For duplex streams only the
            // owner can enforce the renewable turn deadline, so park that timer
            // beyond the session lifetime. Dropping either stream cancels it.
            ctx.deadline = Instant::now() + Duration::from_secs(u32::MAX.into());
        }
        ctx
    }

    pub(super) fn open_brain(&mut self, prompt: BrainInput) {
        let is_idle_prewarm = self.is_headless_voice()
            && matches!(&prompt, BrainInput::Audio(pcm) if pcm.is_empty());
        let (input, mut rx) = mpsc::channel(128);
        let _ = input.try_send(prompt);
        if let Some(observation) = self.last.clone() {
            let _ = input.try_send(BrainInput::Observation {
                observation,
                scene_revision: self.status.scene_revision,
            });
        }
        let ctx = self.stream_context();
        let cancel = ctx.cancellation_token.clone().drop_guard();
        let deadline = (!is_idle_prewarm).then(|| Instant::now() + self.config.model_timeout);
        let events = self
            .models
            .brain
            .open(ctx, stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed());
        self.dialogue = Some(Dialogue {
            input,
            events: events.fuse().peekable(),
            pending_feedback: VecDeque::new(),
            pending_audio: VecDeque::new(),
            finishing: false,
            eof: false,
            deferred_updates: VecDeque::new(),
            deferred_audio: VecDeque::new(),
            epoch: self.current_epoch(),
            opening_generation: self.status.generation_id,
            opening_scene_revision: self.status.scene_revision,
            _cancel: cancel,
            deadline,
        });
    }

    async fn stop_playback(&mut self) {
        self.audio_queue.clear();
        self.playback = None;
        if let Some(audio) = &self.audio
            && let Err(error) = audio.flush_playback().await
        {
            self.report_error(error);
        }
    }

    async fn barge_in(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.withdraw(None);
            if let Some(brain) = &mut self.dialogue {
                brain.clear_deferred();
            }
            self.stop_playback().await;
            return;
        }
        if self.models.capabilities.brain_audio_input
            && let Some(mut brain) = self.dialogue.take()
        {
            // The opening PCM is already on this socket. Detach it during
            // cleanup so a drained job cannot reply to a withdrawn tool.
            let mut microphone = self.speech.take();
            brain.clear_deferred();
            brain.pending_feedback.clear();
            brain.finishing = false;
            let target_state = if self.is_headless_voice() {
                if self.muted { Ready } else { Listening }
            } else {
                Running
            };
            if self.interrupt(target_state).await.is_ok() {
                let epoch = self.current_epoch();
                brain.epoch = epoch;
                if let Some(mic) = &mut microphone {
                    mic.epoch = epoch;
                }
                if self.is_headless_voice() {
                    brain.clear_deadline();
                } else {
                    brain.arm_deadline(self.config.model_timeout);
                }
                self.dialogue = Some(brain);
                self.speech = microphone;
                if let Err(error) = self.present().await {
                    self.recover_headless_or_pause(error, false).await;
                }
            }
            return;
        }
        self.interrupt_speech().await;
    }

    async fn interrupt_speech(&mut self) {
        // Local STT owns the start of the next utterance, even after closing
        // the previous HTTP brain.
        let mut microphone = self.speech.take();
        let state = if microphone.is_some() {
            Listening
        } else {
            Ready
        };
        if self.interrupt(state).await.is_ok() {
            if let Some(mic) = &mut microphone {
                mic.epoch = self.current_epoch();
            }
            self.speech = microphone;
            if self.is_headless_voice() && self.speech.is_some() && self.dialogue.is_none() && self.job.is_none() {
                self.prepare_brain(BrainInput::Audio(Vec::new()), None);
            }
        }
    }

    pub(super) fn respond(
        &mut self,
        reply: Destination,
        mut result: Result<ResultMsg, ControlError>,
    ) {
        if let Ok(ResultMsg::Executed { timings, .. }) = &mut result {
            timings.queued = reply.queued;
        }
        if let (Some(command_id), Some(brain)) = (reply.command_id, &mut self.dialogue)
            && !brain.eof
            && !brain.input.is_closed()
        {
            let result = match &result {
                Ok(msg) => msg.clone(),
                Err(error) => ResultMsg::Failed(error.to_string()),
            };
            if self.config.deadband_px >= 32.0 {
                let duration_ms = match &result {
                    ResultMsg::Executed { timings, .. } => {
                        (timings.queued
                            + timings.grounding.unwrap_or(Duration::ZERO)
                            + timings.execution)
                            .as_millis() as u64
                    }
                    ResultMsg::Verified(ev) => ev.elapsed.as_millis() as u64,
                    ResultMsg::Failed(_) | ResultMsg::Nack { .. } => 0,
                };
                let summary = match &result {
                    ResultMsg::Executed { .. } => serde_json::json!({ "status": "executed" }),
                    ResultMsg::Verified(ev) => serde_json::json!({
                        "status": "verified",
                        "verdict": format!("{:?}", ev.verdict),
                    }),
                    ResultMsg::Failed(reason) => {
                        serde_json::json!({ "status": "failed", "reason": reason })
                    }
                    ResultMsg::Nack { reason, .. } => {
                        serde_json::json!({ "status": "nack", "reason": reason })
                    }
                };
                crate::session_log::record(
                    "tool_result",
                    serde_json::json!({
                        "command_id": command_id,
                        "duration_ms": duration_ms,
                        "result": summary,
                        "active_window": self.last.as_ref().and_then(|o| o.active_window.as_ref()).map(|w| &w.title),
                    }),
                );
            }
            brain
                .pending_feedback
                .push_back(BrainInput::ToolResult { command_id, result });
            if let Some(observation) = self.last.clone() {
                brain.pending_feedback.push_back(BrainInput::Observation {
                    observation,
                    scene_revision: self.status.scene_revision,
                });
            }
            brain.flush_input();
        }
        if let Some(caller) = reply.caller {
            let _ = caller.send(result);
        } else if reply.command_reply.is_some() || (self.instant_turn && self.pending.is_none()) {
            let outcome = result.and_then(|msg| match msg {
                ResultMsg::Failed(reason) => Err(ControlError::InvalidRequest(reason)),
                ResultMsg::Nack { reason, .. } if self.pending.is_none() => {
                    Err(ControlError::InvalidRequest(reason))
                }
                _ => Ok(()),
            });
            if let Some(caller) = reply.command_reply {
                let _ = caller.send(outcome);
            } else if let Err(error) = outcome {
                self.report_error(error);
            }
        }
    }

    async fn brain_error(&mut self, error: impl std::fmt::Display) {
        if self.config.deadband_px >= 32.0 {
            crate::session_log::record(
                "brain_error",
                serde_json::json!({ "error": error.to_string() }),
            );
        }
        if let Some(pending) = &mut self.pending {
            pending.withdraw(None);
            self.dialogue = None;
            self.stop_playback().await;
            self.report_error(error);
        } else if self.is_headless_voice() {
            // In headless SkyIsland voice mode there is no DeskDive Resume pill:
            // report the error, cancel the failed turn, and return cleanly to Listening
            // so the user never gets stuck in a silent, unrecoverable Paused state!
            self.report_error(error);
            let mut microphone = self.speech.take();
            if self.interrupt(Listening).await.is_ok() {
                if let Some(mic) = &mut microphone {
                    mic.epoch = self.current_epoch();
                }
                self.speech = microphone;
                if self.speech.is_none() {
                    self.listen();
                }
            }
        } else {
            self.pause_with_error(error).await;
        }
    }

    pub(super) async fn brain_event(&mut self, step: Result<BrainStep, String>) {
        if self
            .dialogue
            .as_ref()
            .is_some_and(|d| d.epoch != self.current_epoch())
        {
            return;
        }
        let event = match step {
            Ok(BrainStep::Event(event)) => event,
            Ok(BrainStep::Reject(envelope)) => {
                self.respond(
                    Destination {
                        command_id: Some(envelope.command_id),
                        ..Destination::default()
                    },
                    Ok(self.nack("Too many queued updates")),
                );
                return;
            }
            Err(error) => {
                self.brain_error(error).await;
                return;
            }
        };
        match event {
            BrainEvent::Update {
                mut envelope,
                mut update,
            } => {
                let arm = self.models.capabilities.brain_audio_output
                    || !self.models.capabilities.brain_audio_input
                    || self.is_headless_voice();
                if let Some(b) = &mut self.dialogue {
                    b.bind_turn(&mut envelope, &mut update, &self.status);
                    if arm {
                        b.arm_deadline(self.config.model_timeout);
                    }
                }
                if let Update::Cancelled(reason) = &update {
                    if let Some(pending) = &mut self.pending {
                        pending.withdraw(Some(&envelope.command_id));
                        return;
                    }
                    if reason == Update::LIVE_TOOL_CANCELLED
                        && self.models.capabilities.brain_audio_input
                    {
                        self.status.next_seq += 1;
                        if self.job.is_none()
                            || self.active_command.as_ref() == Some(&envelope.command_id)
                        {
                            self.barge_in().await;
                        }
                        return;
                    }
                }
                let command_id = (!matches!(
                    update,
                    Update::Begin(_) | Update::Delta(_) | Update::Cancelled(_)
                ))
                .then(|| envelope.command_id.clone());
                self.submit(
                    envelope,
                    update,
                    Destination {
                        command_id,
                        ..Destination::default()
                    },
                )
                .await;
            }
            BrainEvent::Audio(pcm) => {
                if (self.models.capabilities.brain_audio_output || self.is_headless_voice())
                    && let Some(brain) = &mut self.dialogue
                {
                    brain.arm_deadline(self.config.model_timeout);
                }
                if self.audio.is_none() {
                    return;
                }
                let queued_samples: usize = self.audio_queue.iter().map(Vec::len).sum();
                if self.audio_queue.len() >= MAX_AUDIO_CHUNKS
                    || queued_samples.saturating_add(pcm.len()) > MAX_AUDIO_SAMPLES
                {
                    self.brain_error("Too many queued audio chunks").await;
                    return;
                }
                self.audio_queue.push_back(pcm);
                if self.playback.is_none() {
                    self.start_playback();
                }
            }
            BrainEvent::Finished => {
                let brain = self.dialogue.as_mut().unwrap();
                brain.finishing = true;
                brain.clear_deadline();
            }
            BrainEvent::Interrupted => self.barge_in().await,
            BrainEvent::TextDelta(text) => {
                if (self.models.capabilities.brain_audio_output
                    || !self.models.capabilities.brain_audio_input
                    || self.is_headless_voice())
                    && let Some(brain) = &mut self.dialogue
                {
                    brain.arm_deadline(self.config.model_timeout);
                }
                let _ = self.events.send(SessionEvent::Text(text));
            }
        }
    }

    pub(super) fn start_playback(&mut self) {
        if let (Some(pcm), Some(audio)) = (self.audio_queue.pop_front(), self.audio.clone()) {
            self.playback = Some(Box::pin(async move { audio.play_24k(pcm).await }));
        }
    }

    pub(super) fn draining_audio(&self) -> bool {
        self.dialogue
            .as_ref()
            .is_some_and(|brain| brain.finishing && brain.idle())
            && self.job.is_none()
            && self.pending.is_none()
            && self.playback.is_none()
            && self.audio.as_ref().is_some_and(|audio| audio.is_playing())
    }

    pub(super) async fn finish_if_idle(&mut self) -> bool {
        if let Some(brain) = &self.dialogue {
            if brain.pending_feedback.len() > MAX_PENDING_FEEDBACK {
                self.brain_error("Too many pending responses").await;
                return false;
            }
            if !brain.finishing || !brain.idle() {
                return false;
            }
        } else if !self.instant_turn {
            return false;
        }
        if self.job.is_some() || self.pending.is_some() || self.playback.is_some() {
            return false;
        }
        if self.draining_audio() {
            return true;
        }
        if self.dialogue.is_some() {
            // The recognizer owns the next utterance, even as the old turn ends.
            let mut microphone = self.speech.take();
            self.retire_generation();
            if let Some(mic) = &mut microphone {
                mic.epoch = self.current_epoch();
            }
            self.speech = microphone;
        } else if self.instant_turn {
            self.status.generation_id += 1;
            self.repeats.reset();
            self.hud_command = None;
        }
        self.instant_turn = false;
        self.instant_browser_only = true;
        self.instant_at_cursor = false;
        if self.speech.is_some() {
            self.status.state = Listening;
        } else {
            self.status.state = Ready;
            self.listen();
        }
        let _ = self
            .overlay
            .finish_hud(self.scene(), self.hud_context())
            .await;
        false
    }
}

impl Owner {
    pub(in crate::control) fn listen(&mut self) {
        self.listen_with_prewarm(true);
    }

    pub(super) fn listen_with_prewarm(&mut self, prewarm: bool) {
        if self.muted {
            return;
        }
        let Some(audio) = self.audio.clone() else {
            return;
        };
        if !self.models.capabilities.speech_input {
            return;
        }
        self.mic_retry_at = None;
        let duplex = self.models.capabilities.brain_audio_input;
        // Feed live mic audio during playback so adaptive EchoGate::detect_barge_in can
        // interrupt Gemini mid-sentence (~80ms) on both headsets and speakers.
        // Set DESKDIVE_BARGE_IN=0 to fall back to strict half-duplex speaker gating.
        let allow_duplex_while_playing = duplex
            && (self.config.deadband_px < 32.0
                || std::env::var("DESKDIVE_BARGE_IN")
                    .ok()
                    .as_deref()
                    != Some("0"));
        let events = self.events.clone();
        let pcm = audio
            .capture_16k()
            .inspect(move |chunk| {
                if let Err(error) = chunk {
                    tracing::warn!("Microphone stopped. {error}");
                    let _ = events.send(SessionEvent::Error(error.to_string()));
                }
            })
            .take_while(|chunk| futures::future::ready(chunk.is_ok()))
            .filter_map(move |chunk| {
                futures::future::ready(
                    chunk
                        .ok()
                        .filter(|_| allow_duplex_while_playing || !audio.is_playing()),
                )
            })
            .boxed();
        let ctx = self.context(CancellationToken::new());
        self.speech = Some(Microphone {
            epoch: self.current_epoch(),
            _cancel: ctx.cancellation_token.clone().drop_guard(),
            onset: SpeechOnset::default(),
            events: self.models.speech.open(ctx, pcm),
        });
        if self.status.state == Ready {
            self.status.state = Listening;
        }
        // In Opal headless voice mode, pre-warm the Gemini Live WebSocket immediately
        // so the very first spoken word starts streaming at 0 ms latency (no SpeechOnset lag!).
        if prewarm && self.is_headless_voice() && self.dialogue.is_none() && self.job.is_none() {
            self.prepare_brain(BrainInput::Audio(Vec::new()), None);
        }
    }

    pub(super) fn partial(&mut self, text: String) {
        if self.status.state != Listening || (text.is_empty() && !self.has_partial) {
            return;
        }
        self.has_partial = !text.is_empty();
        self.feedback().send(HudCueKind::Partial(text));
    }

    pub(super) async fn speech_event(&mut self, event: Option<Result<SpeechEvent, ModelError>>) {
        if self
            .speech
            .as_ref()
            .is_some_and(|mic| mic.epoch != self.current_epoch())
        {
            return;
        }
        let prompt = match event {
            Some(Ok(SpeechEvent::Partial(text))) => {
                self.partial(text);
                return;
            }
            Some(Ok(SpeechEvent::Final(text))) => {
                self.partial(String::new());
                if text.trim().is_empty() {
                    return;
                }
                let active = self.last.as_ref().and_then(|o| o.active_window.as_ref());
                let is_instant = self.desktop.capabilities().capture
                    && instant::parse_with_context(
                        &text,
                        instant::InstantContext {
                            active_window: active,
                            last_scroll: self.last_scroll,
                            semantic_nodes: None,
                        },
                    )
                    .is_some();
                if self.status.state == Running || is_instant {
                    self.command(text, None).await;
                    return;
                }
                BrainInput::Text(text)
            }
            Some(Ok(SpeechEvent::Audio(pcm))) if self.models.capabilities.brain_audio_input => {
                let audio_playing = self.audio.as_ref().is_some_and(|audio| audio.is_playing());
                if self.job.is_none()
                    && self.playback.is_none()
                    && !audio_playing
                    && let Some(brain) = &mut self.dialogue
                    && brain.finished_now()
                {
                    brain.finishing = true;
                    let _ = self.finish_if_idle().await;
                }
                if let Some(brain) = &mut self.dialogue
                    && !brain.eof
                {
                    brain.send_audio(pcm);
                    return;
                }
                let gate = &mut self.speech.as_mut().unwrap().onset;
                if audio_playing {
                    *gate = SpeechOnset::default();
                    return;
                }
                let Some(onset) = gate.push(pcm) else {
                    return;
                };
                self.partial(String::new());
                if self.dialogue.is_some() {
                    let mut microphone = self.speech.take();
                    if self.interrupt(Running).await.is_err() {
                        return;
                    }
                    if let Some(mic) = &mut microphone {
                        mic.epoch = self.current_epoch();
                    }
                    self.speech = microphone;
                }
                BrainInput::Audio(onset)
            }
            Some(Ok(SpeechEvent::SpeechStarted)) => {
                self.partial(String::new());
                if self.status.state == Running {
                    self.interrupt_speech().await;
                }
                return;
            }
            Some(Err(ModelError::DeadlineExceeded)) => {
                self.partial(String::new());
                self.speech = None;
                self.listen();
                return;
            }
            None | Some(Err(_)) => {
                self.partial(String::new());
                let err_msg = match &event {
                    Some(Err(error)) => {
                        tracing::warn!("Voice input stopped. {error}");
                        error.to_string()
                    }
                    _ => "eof".into(),
                };
                if self.config.deadband_px >= 32.0 {
                    crate::session_log::record(
                        "mic_stream_stopped",
                        serde_json::json!({
                            "reason": err_msg,
                            "state": format!("{:?}", self.status.state),
                        }),
                    );
                }
                self.speech = None;
                // In headless Opal voice mode, schedule automatic microphone recovery inside
                // Owner::run's select! loop so Bluetooth/USB reconnects recover cleanly.
                if self.is_headless_voice()
                    && !self.muted
                    && self.status.state != Terminated
                    && self.audio.is_some()
                {
                    self.mic_retry_at = Some((
                        self.current_epoch(),
                        Instant::now() + Duration::from_secs(3),
                    ));
                }
                if self.status.state == Listening {
                    self.status.state = Ready;
                    let _ = self.present().await;
                }
                return;
            }
            _ => return,
        };
        self.status.state = Running;
        self.prepare_brain(prompt, None);
    }
}

/// Measure 10 ms windows across capture packets. Keep 300 ms of pre-roll and
/// the entire candidate, including brief dips between voiced syllables.
struct SpeechOnset {
    recent: VecDeque<i16>,
    voiced: usize,
    active_span: usize,
    gap: usize,
    window: OnsetWindow,
    quiet: usize,
    quiet_energy: u64,
    last_voiced_rms: f64,
    floor: f64,
}

#[derive(Default)]
struct OnsetWindow {
    samples: usize,
    hits: usize,
    energy: u64,
}

impl OnsetWindow {
    fn rms(&self) -> f64 {
        (self.energy as f64 / self.samples as f64).sqrt()
    }

    fn voiced(&self, threshold: f64) -> bool {
        self.hits >= 2 && self.rms() >= threshold
    }
}

impl Default for SpeechOnset {
    fn default() -> Self {
        Self {
            recent: VecDeque::new(),
            voiced: 0,
            active_span: 0,
            gap: 0,
            window: OnsetWindow::default(),
            quiet: 0,
            quiet_energy: 0,
            last_voiced_rms: 0.,
            floor: Self::MIN_FLOOR,
        }
    }
}

impl SpeechOnset {
    const WINDOW: usize = 160;
    const ONSET: usize = 4_800;
    const PREROLL: usize = 4_800;
    const MAX_GAP: usize = 640;
    const MIN_FLOOR: f64 = 100.0;
    const MAX_FLOOR: f64 = 360.0;

    fn threshold(&self) -> f64 {
        2.8 * self.floor
    }

    fn reset_candidate(&mut self) {
        self.voiced = 0;
        self.active_span = 0;
        self.gap = 0;
        self.window = OnsetWindow::default();
        self.quiet = 0;
        self.quiet_energy = 0;
        self.last_voiced_rms = 0.;
    }

    fn background(&mut self, rms: f64) {
        if rms < self.threshold() {
            let alpha = if rms > self.floor { 0.08 } else { 0.12 };
            self.floor =
                (self.floor + alpha * (rms - self.floor)).clamp(Self::MIN_FLOOR, Self::MAX_FLOOR);
        }
        self.reset_candidate();
    }

    fn credit(&mut self, window: OnsetWindow) {
        self.voiced = (self.voiced + window.samples).min(Self::ONSET);
        self.gap = 0;
        if window.samples >= 2 {
            self.last_voiced_rms = window.rms();
        }
    }

    fn finish_window(&mut self, threshold: f64) {
        let window = std::mem::take(&mut self.window);
        if window.voiced(threshold) {
            self.credit(window);
        } else if self.voiced > 0 {
            self.gap += Self::WINDOW;
            if self.gap > Self::MAX_GAP {
                self.reset_candidate();
            }
        } else {
            self.background(window.rms());
        }
    }

    fn measure(&mut self, sample: i16) {
        let threshold = self.threshold();
        let amplitude = sample.unsigned_abs();
        let hit = f64::from(amplitude) >= threshold;
        if self.active_span == 0 && hit {
            self.window = OnsetWindow::default();
            self.active_span = 1;
        } else if self.active_span != 0 {
            self.active_span += 1;
        }
        self.window.samples += 1;
        self.window.hits += usize::from(hit);
        self.window.energy += u64::from(amplitude).pow(2);
        if self.window.samples == Self::WINDOW {
            self.finish_window(threshold);
        } else if self.voiced > 0
            && self.voiced + self.window.samples >= Self::ONSET
            && self.window.voiced(threshold)
        {
            self.voiced = Self::ONSET;
        }
    }

    fn close_tail(&mut self) {
        let window = std::mem::take(&mut self.window);
        let sustained = self.voiced > 0
            && self.gap == 0
            && window.samples == 1
            && window.hits == 1
            && window.rms() <= 4.0 * self.last_voiced_rms;
        // A single hit can continue a syllable, but cannot finish onset.
        if window.voiced(self.threshold()) || (sustained && self.voiced + 1 < Self::ONSET) {
            self.credit(window);
        } else if self.voiced == 0 {
            self.reset_candidate();
        } else {
            self.gap += window.samples;
        }
    }

    fn observe(&mut self, sample: i16) {
        // Hold a trailing valley apart until we know whether it spans 10 ms.
        let threshold = self.threshold();
        if self.active_span != 0 && f64::from(sample.unsigned_abs()) < threshold {
            self.quiet += 1;
            self.quiet_energy += u64::from(sample.unsigned_abs()).pow(2);
            if self.voiced == 0 && self.window.samples + self.quiet == Self::WINDOW {
                let combined_rms =
                    ((self.window.energy + self.quiet_energy) as f64 / Self::WINDOW as f64).sqrt();
                if self.window.hits < 2 || combined_rms < threshold {
                    self.background(combined_rms);
                    return;
                }
            }
            if self.quiet == Self::WINDOW && self.window.samples > 0 {
                self.close_tail();
            }
            if self.quiet >= Self::WINDOW && self.gap + self.quiet > Self::MAX_GAP {
                self.reset_candidate();
            }
            return;
        }
        let quiet = std::mem::take(&mut self.quiet);
        self.quiet_energy = 0;
        if self.voiced > 0 && quiet >= Self::WINDOW {
            self.gap += quiet;
            self.active_span += quiet;
        } else {
            // Short valleys belong in the RMS measurement, including those
            // split across packets. The original samples are in the pre-roll.
            for offset in (1..=quiet).rev() {
                self.measure(self.recent[self.recent.len() - 1 - offset]);
                if self.voiced == Self::ONSET {
                    return;
                }
            }
        }
        self.measure(sample);
    }

    fn push(&mut self, pcm: Vec<i16>) -> Option<Vec<i16>> {
        let mut samples = pcm.into_iter();
        while let Some(sample) = samples.next() {
            self.recent.push_back(sample);
            self.observe(sample);
            // Replaying a short valley can complete onset before the current
            // sample. Return its tail before trimming any more pre-roll.
            if self.voiced == Self::ONSET {
                self.reset_candidate();
                return Some(self.recent.drain(..).chain(samples).collect());
            }
            let keep = Self::PREROLL + self.active_span + self.quiet;
            if self.recent.len() > keep {
                self.recent.drain(..self.recent.len() - keep);
            }
        }
        None
    }
}

#[cfg(test)]
mod speech_onset {
    use super::SpeechOnset;

    #[test]
    fn repeated_utterances_and_their_dips_do_not_raise_the_floor() {
        let mut gate = SpeechOnset::default();
        assert!(gate.push(vec![140; 16_000]).is_none());
        let floor = gate.floor;
        for _ in 0..4 {
            let utterance = [vec![600; 2_400], vec![270; 640], vec![450; 2_400]].concat();
            assert!(gate.push(utterance).is_some());
            assert_eq!(gate.floor, floor);
        }
    }

    #[test]
    fn quiet_syllables_keep_short_dips_without_counting_them_as_voice() {
        let mut gate = SpeechOnset::default();
        assert!(gate.push(vec![47; 5_127]).is_none());
        let utterance = [
            vec![450; 1_600],
            vec![80; 320],
            vec![600; 1_600],
            vec![55; 640],
            vec![500; 1_599],
        ]
        .concat();
        for chunk in utterance.chunks(237) {
            assert!(gate.push(chunk.to_vec()).is_none());
        }
        let tail = vec![500, 17, 25];
        let pcm = gate.push(tail.clone()).expect("300 ms of speech");
        assert_eq!(pcm, [vec![47; 4_800], utterance, tail].concat());
    }

    #[test]
    fn a_valley_at_onset_preserves_the_full_pre_roll_and_packet_tail() {
        let mut gate = SpeechOnset::default();
        let pcm = [vec![7; 4_800], vec![600; 4_799], vec![0, 600, 19]].concat();
        let captured = gate.push(pcm.clone()).unwrap();
        assert_eq!(captured.len(), pcm.len());
        assert_eq!(captured, pcm);
    }

    #[test]
    fn a_fifth_quiet_window_breaks_the_run_and_trims_the_pre_roll() {
        let mut gate = SpeechOnset::default();
        assert!(gate.push(vec![550; 4_640]).is_none());
        assert!(gate.push(vec![20; 800]).is_none());
        assert!(gate.push(vec![450; 4_799]).is_none());
        let pcm = gate.push(vec![450]).expect("a fresh 300 ms run");
        assert_eq!(
            pcm,
            [vec![550; 4_000], vec![20; 800], vec![450; 4_800]].concat()
        );
    }

    #[test]
    fn a_mixed_window_neither_shortens_a_long_gap_nor_erases_a_quiet_syllable() {
        let mut gate = SpeechOnset::default();
        let separated = [vec![600; 4_640], vec![0; 720], vec![600; 80]].concat();
        assert!(gate.push(separated).is_none());

        let mut gate = SpeechOnset::default();
        let speech = [vec![300; 2_320], vec![0; 640], vec![300; 2_640]].concat();
        assert_eq!(gate.push(speech.clone()), Some(speech));
    }

    #[test]
    fn single_peaks_separated_by_a_pause_do_not_complete_onset() {
        for gap in [500, 640] {
            let mut gate = SpeechOnset::default();
            let pcm = [
                vec![600; 4640],
                vec![0; 80],
                vec![600],
                vec![0; gap],
                vec![i16::MIN],
                vec![0; 159],
                vec![600],
            ]
            .concat();
            assert!(gate.push(pcm).is_none(), "{gap}");
        }
    }

    #[test]
    fn loud_partial_tail_is_retained_across_a_forty_ms_pause() {
        for level in [4000, i16::MAX] {
            let mut gate = SpeechOnset::default();
            let pcm = [vec![level; 2241], vec![0; 640], vec![level; 2559]].concat();
            assert!(gate.push(pcm.clone()).as_ref() == Some(&pcm));
        }
    }

    #[test]
    fn quiet_gaps_use_sample_boundaries_even_when_a_syllable_ends_mid_window() {
        for level in [300, 4000] {
            for first in [2_240, 2_241, 2_320, 2_399] {
                for gap in [639, 640, 641, 720] {
                    let mut gate = SpeechOnset::default();
                    let needed = if gap <= 640 { 4_800 - first } else { 4_800 };
                    // With a one-sample remainder the last window needs a second hit.
                    let needed = needed + usize::from(needed % SpeechOnset::WINDOW == 1);
                    let pcm = [vec![level; first], vec![0; gap], vec![level; needed]].concat();
                    for chunk in pcm[..pcm.len() - 1].chunks(137) {
                        assert!(
                            gate.push(chunk.to_vec()).is_none(),
                            "{first} then {gap} quiet"
                        );
                    }
                    assert!(
                        gate.push(vec![level]).as_ref() == Some(&pcm),
                        "{level}: {first} then {gap} quiet"
                    );
                }
            }
        }
    }

    #[test]
    fn a_single_final_hit_cannot_trigger_on_the_following_silence() {
        let mut gate = SpeechOnset::default();
        let pcm = [vec![600; 2_399], vec![0; 640], vec![600; 2_401]].concat();
        assert!(gate.push(pcm).is_none());
        assert_eq!((gate.voiced, gate.window.hits), (4_799, 1));
        assert!(gate.push(vec![0; 160]).is_none());
    }

    #[test]
    fn opening_partial_window_preserves_the_exact_pause_length() {
        let mut gate = SpeechOnset::default();
        assert!(
            gate.push([vec![4000; 80], vec![0; 720], vec![4000; 4640]].concat())
                .is_none()
        );
        let mut gate = SpeechOnset::default();
        let pcm = [vec![4000; 80], vec![0; 640], vec![4000; 4720]].concat();
        assert!(gate.push(pcm.clone()).as_ref() == Some(&pcm));
        let mut gate = SpeechOnset::default();
        assert!(
            gate.push([vec![4000; 80], vec![0; 80], vec![4000]].concat())
                .is_none()
        );
        assert_eq!((gate.voiced, gate.window.samples), (160, 1));
    }

    #[test]
    fn short_voiced_syllable_separates_two_forty_ms_pauses() {
        let pcm = [
            vec![600; 2240],
            vec![0; 640],
            vec![600; 80],
            vec![0; 640],
            vec![600; 2480],
        ]
        .concat();
        assert!(SpeechOnset::default().push(pcm.clone()).as_ref() == Some(&pcm));
    }

    #[test]
    fn isolated_spikes_do_not_extend_the_next_utterance() {
        // Even a full-scale impulse can exceed the RMS threshold on its own.
        for peak in [1_000, i16::MIN] {
            let mut gate = SpeechOnset::default();
            assert!(gate.push(vec![peak]).is_none());
            assert!(gate.push(vec![0; 159]).is_none());
            assert_eq!((gate.voiced, gate.active_span, gate.gap), (0, 0, 0));
            assert!(gate.push(vec![600; 4_799]).is_none());
            assert!(gate.push(vec![600]).is_some());
        }
    }

    #[test]
    fn a_full_scale_impulse_cannot_complete_a_sustained_utterance() {
        let mut gate = SpeechOnset::default();
        for peak in [i16::MAX, i16::MIN] {
            for quiet in [159, 160, 320, 639, 640, 641] {
                let mut candidate = SpeechOnset::default();
                assert!(candidate.push(vec![600; 4_640]).is_none());
                assert!(candidate.push(vec![peak]).is_none());
                assert!(candidate.push(vec![0; quiet]).is_none());
                assert!(
                    candidate.push(vec![600; 159]).is_none(),
                    "{peak} then {quiet}"
                );
            }
        }
        let impulse = [vec![i16::MIN], vec![0; 159]].concat();
        assert!(gate.push(vec![600; 4_640]).is_none());
        assert!(gate.push(impulse.clone()).is_none());
        assert!(gate.push(vec![600; 159]).is_none());
        assert!(gate.push(vec![600]).is_some());

        assert!(gate.push(vec![600; 4_640]).is_none());
        assert!(gate.push(impulse.repeat(32)).is_none());
        assert!(gate.push(vec![600; 4_799]).is_none());
        assert!(gate.push(vec![600]).is_some());
    }

    #[test]
    fn a_zero_crossing_at_a_window_edge_is_still_part_of_the_waveform() {
        let mut gate = SpeechOnset::default();
        let speech: Vec<_> = (0..4_800)
            .map(|i| (600.0 * (std::f64::consts::TAU * f64::from(i) / 128.0).cos()) as i16)
            .collect();
        assert_eq!(gate.push(speech.clone()), Some(speech));
    }

    #[test]
    fn a_single_peak_during_a_dip_neither_counts_as_voice_nor_restarts_the_gap() {
        for offset in [0, 79, 159] {
            let mut gate = SpeechOnset::default();
            assert!(gate.push(vec![600; 4_640]).is_none());
            assert!(gate.push(vec![0; 320]).is_none());
            let mut impulse = vec![0; 160];
            impulse[offset] = i16::MIN;
            assert!(gate.push(impulse).is_none());
            assert!(gate.push(vec![0; 320]).is_none());
            assert!(gate.push(vec![600; 4_799]).is_none());
            assert!(gate.push(vec![600]).is_some());
        }
    }

    #[test]
    fn steady_ambient_noise_and_a_step_up_stay_quiet() {
        let mut gate = SpeechOnset::default();
        // The peaks cross the instantaneous threshold, but each full window
        // measures about 188 RMS before the step and 501 RMS afterwards.
        for peak in [420, 1_120] {
            let noise = [peak, 0, 0, 0, 0, -peak, 0, 0, 0, 0].repeat(1_600);
            assert!(gate.push(noise).is_none());
        }
        assert_eq!(gate.floor, 360.0);
        assert!(gate.push(vec![1_100; 4_800]).is_some());
    }
}
