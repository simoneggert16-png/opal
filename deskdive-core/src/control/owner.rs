//! The only writer of session state. Slow work is polled alongside input and
//! HUD events. A second operation cannot start until the first one has drained.
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;

use futures::{StreamExt, future::BoxFuture, stream::BoxStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::desktop::{InputEvent, InputKind, InputSource};
use crate::models::{BrainEvent, BrainInput, Ctx, Output, SpeechEvent};
use crate::overlay::{HudContext, HudCue, HudCueKind, HudPhase, OverlayEvent, PillState, Scene};

use super::{work::Work, *};
use SessionState::*;

mod dialogue;
use dialogue::{BrainStep, Destination, Dialogue, Microphone};
mod feedback;
use feedback::ActionFeedback;
mod review;
use review::Pending;

const MAX_AUDIO_CHUNKS: usize = 512;
const MAX_AUDIO_SAMPLES: usize = 24_000 * 60;

type Job = BoxFuture<'static, (Work, Completion)>;

enum TurnWork {
    Dialogue(Result<BrainStep, String>),
    Playback(Result<(), AudioError>),
    Job(Box<Work>, Completion),
    Speech(Option<Result<SpeechEvent, ModelError>>),
}

async fn next_work(
    dialogue: &mut Option<Dialogue>,
    playback: &mut Option<BoxFuture<'static, Result<(), AudioError>>>,
    job: &mut Option<Job>,
    speech: &mut Option<Microphone>,
    has_pending: bool,
) -> TurnWork {
    let has_job = job.is_some();
    let busy = has_job || playback.is_some() || has_pending;
    let has_dialogue = dialogue.is_some();
    let speech_ready = speech.is_some() && !has_pending && (!has_job || has_dialogue);
    let audio_sink = dialogue
        .as_ref()
        .filter(|_| playback.is_some() && speech_ready)
        .map(|brain| brain.input.clone());
    let poll_dialogue = async {
        dialogue
            .as_mut()
            .unwrap()
            .next_event(has_job, has_pending, busy)
            .await
    };
    let poll_speech = async {
        if let Some(input) = audio_sink {
            // We are the only producer. Wait for space for this PCM
            // chunk plus the outstanding tool result and its frame, but do not
            // let a closed brain channel impersonate microphone EOF.
            let _ = input.reserve_many(3).await;
        }
        speech.as_mut().unwrap().events.next().await
    };
    if busy {
        tokio::select! {
            biased;
            // Urgent withdrawals and errors must preempt busy work.
            event = poll_dialogue, if has_dialogue => TurnWork::Dialogue(event),
            result = async { playback.as_mut().unwrap().await }, if playback.is_some() => {
                TurnWork::Playback(result)
            }
            (work, completion) = async { job.as_mut().unwrap().await }, if job.is_some() => {
                TurnWork::Job(Box::new(work), completion)
            }
            event = poll_speech, if speech_ready => TurnWork::Speech(event),
        }
    } else {
        tokio::select! {
            biased;
            // While idle, queued user speech wins over an ordinary Brain completion.
            event = poll_speech, if speech_ready => TurnWork::Speech(event),
            event = poll_dialogue, if has_dialogue => TurnWork::Dialogue(event),
        }
    }
}

enum Completion {
    Prompt(Option<Reply<()>>, Result<BrainInput, ControlError>),
    Proposed(Destination, Result<(), ControlError>),
    Rechecked(Destination, Result<Gate, ControlError>),
    Submitted(Destination, Result<ResultMsg, ControlError>),
    Observed(Reply<Observation>, Result<Observation, ControlError>),
    Annotated(
        Destination,
        Result<Vec<OverlayShape>, ControlError>,
        Option<ResultMsg>,
    ),
}

pub(super) struct Owner {
    status: ControlStatus,
    events: broadcast::Sender<SessionEvent>,
    job: Option<Job>,
    last: Option<Observation>,
    capture_request: CaptureRequest,
    token: CancellationToken,
    config: ControlConfig,
    desktop: Arc<dyn DesktopBackend>,
    overlay: Arc<dyn Overlay>,
    audio: Option<Arc<dyn AudioBackend>>,
    models: ModelBundle,
    shapes: Vec<OverlayShape>,
    last_escape: Option<Instant>,
    takeover_until: Option<Instant>,
    command_grace_until: Option<Instant>,
    motion_window_start: Option<Instant>,
    motion_acc: (f64, f64),
    last_vision_refresh: Instant,
    vision_refresh: Option<(u64, BoxFuture<'static, Result<Observation, DesktopError>>)>,
    mic_retry_at: Option<(u64, Instant)>,
    control_epoch: Arc<AtomicU64>,
    last_scroll: Option<(Instant, i32)>,
    no_overlay: bool,
    recent_typed_text: String,
    recent_typed_at: Option<Instant>,
    recent_typed_window: Option<String>,
    muted: bool,
    repeats: gate::RepeatGuard,
    pending: Option<Pending>,
    active_command: Option<String>,
    active_command_is_passive: bool,
    hud_command: Option<Arc<str>>,
    hud_seq: Arc<AtomicU64>,
    has_partial: bool,
    review_observation: Option<u64>,
    instant_turn: bool,
    instant_browser_only: bool,
    instant_at_cursor: bool,
    audio_queue: VecDeque<Vec<i16>>,
    dialogue: Option<Dialogue>,
    speech: Option<Microphone>,
    playback: Option<BoxFuture<'static, Result<(), AudioError>>>,
}

impl Owner {
    pub(super) fn new(
        config: ControlConfig,
        desktop: Arc<dyn DesktopBackend>,
        overlay: Arc<dyn Overlay>,
        audio: Option<Arc<dyn AudioBackend>>,
        models: ModelBundle,
    ) -> Self {
        crate::models::brain::live_media::set_keep_mouse_free(config.keep_mouse_free);
        crate::models::brain::live_media::set_silent_replies(config.silent_replies);
        crate::models::brain::live_media::set_auto_escalate(config.auto_escalate);
        Self {
            events: broadcast::channel(256).0,
            status: ControlStatus {
                session_id: Uuid::new_v4().to_string(),
                generation_id: 1,
                scene_revision: 0,
                observation_id: None,
                next_seq: 1,
                state: Ready,
                review_id: None,
                control_epoch: 1,
            },
            token: CancellationToken::new(),
            job: None,
            last: None,
            capture_request: config.capture.clone(),
            config,
            desktop,
            overlay,
            audio,
            models,
            shapes: Vec::new(),
            last_escape: None,
            takeover_until: None,
            command_grace_until: None,
            motion_window_start: None,
            motion_acc: (0.0, 0.0),
            last_vision_refresh: Instant::now(),
            vision_refresh: None,
            mic_retry_at: None,
            control_epoch: Arc::new(AtomicU64::new(1)),
            last_scroll: None,
            no_overlay: std::env::var("DESKDIVE_NO_OVERLAY").ok().as_deref() == Some("1"),
            recent_typed_text: String::new(),
            recent_typed_at: None,
            recent_typed_window: None,
            muted: false,
            repeats: gate::RepeatGuard::default(),
            pending: None,
            active_command: None,
            active_command_is_passive: false,
            hud_command: None,
            hud_seq: Arc::default(),
            has_partial: false,
            review_observation: None,
            instant_turn: false,
            instant_browser_only: true,
            instant_at_cursor: false,
            audio_queue: VecDeque::new(),
            dialogue: None,
            speech: None,
            playback: None,
        }
    }

    pub(super) fn current_epoch(&self) -> u64 {
        self.control_epoch
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn bump_epoch(&mut self) -> u64 {
        let next = self
            .control_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        self.status.control_epoch = next;
        next
    }

    pub(super) fn is_password_focused(&self) -> bool {
        self.desktop
            .focus_identity()
            .is_some_and(|f| f.is_password)
    }

    pub(super) async fn run(
        mut self,
        mut controls: mpsc::Receiver<Control>,
        mut requests: mpsc::Receiver<Request>,
        inputs: BoxStream<'static, Result<InputEvent, DesktopError>>,
        hud: BoxStream<'static, Result<OverlayEvent, OverlayError>>,
    ) {
        let mut inputs = inputs.fuse();
        let mut hud = hud.fuse();
        let mut state = self.status.state;
        loop {
            let draining_audio = self.finish_if_idle().await;
            if self.is_headless_voice()
                && self.status.state == Running
                && self.job.is_none()
                && self.active_command.is_none()
                && self.pending.is_none()
                && !crate::models::brain::live_media::is_desktop_task_active()
            {
                self.status.state = if self.muted { Ready } else { Listening };
            }
            if state != self.status.state {
                let prev = state;
                state = self.status.state;
                self.motion_window_start = None;
                self.motion_acc = (0.0, 0.0);
                if self.config.deadband_px >= 32.0 {
                    crate::session_log::record(
                        "session_state_change",
                        serde_json::json!({
                            "from": format!("{prev:?}"),
                            "to": format!("{state:?}"),
                        }),
                    );
                }
                let _ = self.events.send(SessionEvent::State(state));
            }
            let deadline = self
                .pending
                .as_ref()
                .map(|review| review.prompt.deadline)
                .or_else(|| self.dialogue.as_ref().and_then(|brain| brain.deadline));
            let backlogged = self.dialogue.as_ref().and_then(Dialogue::backlogged);
            let has_pending = self.pending.is_some();
            let can_request = self.job.is_none();
            let has_work = self.dialogue.is_some()
                || self.job.is_some()
                || self.playback.is_some()
                || (self.speech.is_some() && !has_pending);
            let mic_retry = self.mic_retry_at.map(|(_, at)| at).filter(|_| {
                self.speech.is_none()
                    && !self.muted
                    && self.status.state != Terminated
                    && self.is_headless_voice()
            });
            let can_vision_refresh = self.vision_refresh.is_none()
                && self.is_headless_voice()
                && crate::models::brain::live_media::is_live_screen()
                && self.dialogue.is_some()
                && self.job.is_none()
                && self.active_command.is_none()
                && self.pending.is_none()
                && !crate::models::brain::live_media::is_desktop_task_active()
                && self.desktop.capabilities().capture;
            tokio::select! {
                biased;
                _ = async { tokio::time::sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                    if has_pending {
                        if let Some(review_id) = self.pending.as_ref().map(|p| p.prompt.review_id) {
                            crate::session_log::record(
                                "review_resolved",
                                serde_json::json!({
                                    "review_id": review_id,
                                    "outcome": "expired",
                                }),
                            );
                        }
                        self.pause_with_error("Confirmation expired. The action was cancelled.").await;
                    } else {
                        self.recover_headless_or_pause(ModelError::DeadlineExceeded, false).await;
                    }
                }
                Some(input) = inputs.next() => match input {
                    Ok(event) => self.input(event).await,
                    Err(error) => {
                        self.report_error(error);
                        let _ = self.interrupt(Terminated).await;
                    }
                },
                Some(event) = hud.next() => match event {
                    Ok(event) => self.overlay_event(event).await,
                    Err(error) => {
                        self.report_error(error);
                        let _ = self.interrupt(Terminated).await;
                    }
                },
                control = controls.recv() => match control {
                    Some(control) => self.control(control).await,
                    None => break,
                },
                work = next_work(
                    &mut self.dialogue,
                    &mut self.playback,
                    &mut self.job,
                    &mut self.speech,
                    has_pending,
                ), if has_work => match work {
                    TurnWork::Dialogue(event) => self.brain_event(event).await,
                    TurnWork::Playback(result) => {
                        self.playback = None;
                        if let Err(error) = result {
                            self.recover_headless_or_pause(error, false).await;
                        } else {
                            self.start_playback();
                        }
                    }
                    TurnWork::Job(work, completion) => {
                        let work = *work;
                        self.job = None;
                        self.active_command = None;
                        self.active_command_is_passive = false;
                        self.review_observation = match completion {
                            Completion::Rechecked(..) => self
                                .pending
                                .as_ref()
                                .and_then(|p| p.origin_observation)
                                .or(self.status.observation_id),
                            _ => None,
                        };
                        self.last = work.last;
                        self.capture_request = work.capture_request;
                        self.status.observation_id = self.last.as_ref().map(|o| o.observation_id);
                        match (work.marker, completion) {
                            (Some(marker), Completion::Submitted(reply, Ok(receipt))) => {
                                self.annotate(reply, vec![marker], Some(receipt));
                            }
                            (_, completion) => self.complete(completion).await,
                        }
                    }
                    TurnWork::Speech(speech) => self.speech_event(speech).await,
                },
                permit = async { backlogged.as_ref().unwrap().reserve().await }, if backlogged.is_some() => {
                    // Release the reservation before the sole producer drains feedback first.
                    drop(permit);
                    self.dialogue.as_mut().unwrap().flush_input();
                }
                request = requests.recv(), if can_request => match request {
                    Some(Request::Submit(queued_at, envelope, update, reply)) => {
                        let reply = Destination { queued: queued_at.elapsed(), ..reply.into() };
                        self.submit(envelope, update, reply).await;
                    }
                    Some(Request::Observe(request, reply)) => {
                        if blocked(self.status.state) {
                            let _ = reply.send(Err(ControlError::Blocked(self.status.state)));
                            continue;
                        }
                        self.vision_refresh = None;
                        let mut work = self.work();
                        self.job = Some(Box::pin(async move {
                            let result = work.capture(request).await;
                            (work, Completion::Observed(reply, result))
                        }));
                    }
                    None => break,
                },
                _ = async { tokio::time::sleep_until(mic_retry.unwrap()).await }, if mic_retry.is_some() => {
                    let retry_epoch = self.mic_retry_at.take().map(|(e, _)| e);
                    if retry_epoch == Some(self.current_epoch()) {
                        self.listen();
                        let _ = self.present().await;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(50)), if draining_audio => {}
                // Non-blocking passive Live Screen preview refresh completion.
                result = async {
                    match &mut self.vision_refresh {
                        Some((_, fut)) => fut.await,
                        None => std::future::pending().await,
                    }
                },
                    if self.vision_refresh.is_some() => {
                    let (refresh_epoch, _) = self.vision_refresh.take().unwrap();
                    self.last_vision_refresh = Instant::now();
                    if refresh_epoch == self.current_epoch()
                        && let Ok(observation) = result
                        && self.job.is_none()
                        && self.active_command.is_none()
                        && self.pending.is_none()
                        && crate::models::brain::live_media::is_live_screen()
                        && !crate::models::brain::live_media::is_desktop_task_active()
                        && let Some(brain) = &mut self.dialogue
                    {
                        // Never overwrite self.status.observation_id from passive preview refreshes
                        // so in-flight tool calls never receive spurious StaleObservation NACKs.
                        brain.push_live_observation(observation, self.status.scene_revision);
                    }
                }
                // Only run 950 ms passive vision refresh when Live Screen is explicitly enabled.
                _ = tokio::time::sleep_until(self.last_vision_refresh + Duration::from_millis(950)),
                    if can_vision_refresh => {
                    self.last_vision_refresh = Instant::now();
                    let desktop = self.desktop.clone();
                    let request = self.capture_request.clone();
                    let epoch = self.current_epoch();
                    self.vision_refresh = Some((
                        epoch,
                        Box::pin(async move { desktop.observe(request).await }),
                    ));
                }
            }
        }
        let _ = self.interrupt(Terminated).await;
    }

    async fn control(&mut self, control: Control) {
        match control {
            Control::Confirm(id, reply) => self.confirm_review(id, reply.into()).await,
            Control::Cancel(id, reply) => {
                let _ = reply.send(self.cancel_review(id).await);
            }
            Control::Status(reply) => {
                let _ = reply.send(Ok(self.status.clone()));
            }
            Control::Subscribe(reply) => {
                let _ = reply.send(Ok(self.events.subscribe()));
            }
            Control::Stop(reply) => {
                let _ = reply.send(self.interrupt(Terminated).await);
            }
            Control::BeginEdit(reply) => {
                let _ = reply.send(self.begin_edit().await);
            }
            Control::Resume(reply) => {
                let _ = reply.send(self.resume().await);
            }
            Control::InterruptSpeech(reply) => {
                // Immediately flush Gemini's spoken playback and return straight to Listening!
                let mut microphone = self.speech.take();
                let res = self.interrupt(Listening).await;
                if res.is_ok() {
                    let epoch = self.bump_epoch();
                    if let Some(mic) = &mut microphone {
                        mic.epoch = epoch;
                    }
                    self.speech = microphone;
                    if self.speech.is_none() {
                        self.listen();
                    } else if self.is_headless_voice()
                        && self.dialogue.is_none()
                        && self.job.is_none()
                    {
                        self.prepare_brain(BrainInput::Audio(Vec::new()), None);
                    }
                    if self.config.deadband_px >= 32.0 {
                        crate::session_log::record("manual_speech_interrupt", serde_json::json!({}));
                    }
                }
                let _ = reply.send(res);
            }
            Control::SetMuted(muted, reply) => {
                self.muted = muted;
                let epoch = self.bump_epoch();
                if let Some(brain) = &mut self.dialogue {
                    brain.epoch = epoch;
                }
                if muted {
                    self.mic_retry_at = None;
                    self.partial(String::new());
                    self.speech = None;
                    if self.status.state == Listening {
                        self.status.state = Ready;
                        let _ = self.present().await;
                    }
                } else {
                    if self.status.state == Paused {
                        let _ = self.resume().await;
                    } else if matches!(self.status.state, Ready | Listening | Running)
                        && self.speech.is_none()
                    {
                        self.listen();
                        let _ = self.present().await;
                    }
                }
                if self.config.deadband_px >= 32.0 {
                    crate::session_log::record(
                        "mic_mute_changed",
                        serde_json::json!({
                            "muted": self.muted,
                            "state": format!("{:?}", self.status.state),
                            "task_active": self.job.is_some()
                                || crate::models::brain::live_media::is_desktop_task_active(),
                        }),
                    );
                }
                let _ = reply.send(Ok(self.muted));
            }
            Control::SetKeepMouseFree(enabled, reply) => {
                self.config.keep_mouse_free = enabled;
                crate::models::brain::live_media::set_keep_mouse_free(enabled);
                let _ = reply.send(Ok(enabled));
            }
            Control::SetSilentReplies(enabled, reply) => {
                self.config.silent_replies = enabled;
                crate::models::brain::live_media::set_silent_replies(enabled);
                let _ = reply.send(Ok(enabled));
            }
            Control::SetAutoEscalate(enabled, reply) => {
                self.config.auto_escalate = enabled;
                crate::models::brain::live_media::set_auto_escalate(enabled);
                let _ = reply.send(Ok(enabled));
            }
            Control::Interrupt(envelope, update, reply) => {
                self.submit(envelope, update, reply.into()).await;
            }
            Control::Command(text, reply) => self.command(text, Some(reply)).await,
        }
    }

    async fn overlay_event(&mut self, event: OverlayEvent) {
        match event {
            OverlayEvent::StopClicked => {
                let _ = self.interrupt(Terminated).await;
            }
            OverlayEvent::BeginEdit => {
                let _ = self.begin_edit().await;
            }
            OverlayEvent::CancelEdit => {
                if self.status.state == Editing {
                    let _ = self.interrupt(Paused).await;
                }
            }
            OverlayEvent::ResumeClicked => {
                if matches!(self.status.state, Paused | Editing) {
                    let _ = self.resume().await;
                }
            }
            OverlayEvent::ConfirmClicked(id) => {
                self.confirm_review(id, Destination::default()).await
            }
            OverlayEvent::CancelClicked(id) => {
                let _ = self.cancel_review(id).await;
            }
            OverlayEvent::SubmitCommand(text) => {
                if self.status.state == Editing {
                    self.command(text, None).await;
                }
            }
        }
    }

    async fn input(&mut self, event: InputEvent) {
        if event.source == InputSource::Synthetic {
            return;
        }
        let relaxed_desktop_mode = self.config.deadband_px >= 32.0;
        // Physical events can queue while a local speech interruption drains.
        let running = self.status.state == Running
            || (self.status.state == Listening
                && self.takeover_until.is_some_and(|until| event.at <= until));
        let desktop_task_active = crate::models::brain::live_media::is_desktop_task_active();
        let active_mutating = if self.is_headless_voice() {
            // In headless persistent Gemini Live voice mode, `self.dialogue` is the always-open
            // audio socket — NEVER treat idle voice/camera chat as an active desktop mutation!
            self.job.is_some() || self.active_command.is_some() || desktop_task_active
        } else {
            self.job.is_some() || self.active_command.is_some() || self.dialogue.is_some()
        };
        let passive_relaxed = relaxed_desktop_mode
            && self.status.state != Reviewing
            && (!active_mutating || self.active_command_is_passive);
        // Restrict launch grace strictly to motion noise — never drop physical clicks or key presses.
        let in_motion_grace = relaxed_desktop_mode
            && self
                .command_grace_until
                .is_some_and(|until| event.at <= until);
        let takeover = match event.kind {
            InputKind::Key {
                ref key,
                pressed: true,
            }
                if key.eq_ignore_ascii_case("Escape") || key.eq_ignore_ascii_case("Esc") =>
            {
                self.motion_window_start = None;
                self.motion_acc = (0.0, 0.0);
                if self
                    .last_escape
                    .replace(event.at)
                    .and_then(|last| event.at.checked_duration_since(last))
                    .is_some_and(|gap| gap <= self.config.double_escape_window)
                {
                    self.last_escape = None;
                    let _ = self.interrupt(Terminated).await;
                    return;
                }
                self.status.state == Reviewing
            }
            // While reviewing, the user owns the pointer and must reach the Pill.
            InputKind::Motion { dx, dy } => {
                if !running || passive_relaxed || in_motion_grace {
                    self.motion_window_start = None;
                    self.motion_acc = (0.0, 0.0);
                    false
                } else {
                    let expired = self.motion_window_start.is_none_or(|start| {
                        event
                            .at
                            .checked_duration_since(start)
                            .is_none_or(|elapsed| elapsed > Duration::from_millis(220))
                    });
                    if expired {
                        self.motion_window_start = Some(event.at);
                        self.motion_acc = (dx, dy);
                    } else {
                        self.motion_acc.0 += dx;
                        self.motion_acc.1 += dy;
                    }
                    if self.motion_acc.0.hypot(self.motion_acc.1) > self.config.deadband_px {
                        self.motion_window_start = None;
                        self.motion_acc = (0.0, 0.0);
                        true
                    } else {
                        false
                    }
                }
            }
            InputKind::Key { pressed, .. } => {
                self.motion_window_start = None;
                self.motion_acc = (0.0, 0.0);
                !passive_relaxed && pressed
            }
            InputKind::Button {
                pressed,
                on_overlay,
                ..
            } => {
                self.motion_window_start = None;
                self.motion_acc = (0.0, 0.0);
                !passive_relaxed && pressed && !on_overlay
            }
            InputKind::Scroll { delta } => {
                self.motion_window_start = None;
                self.motion_acc = (0.0, 0.0);
                !passive_relaxed && delta != 0
            }
        };
        if takeover && (running || self.status.state == Reviewing) {
            if self.is_headless_voice() && self.status.state != Reviewing {
                if self.config.deadband_px >= 32.0 {
                    crate::session_log::record(
                        "takeover_cancel_to_listening",
                        serde_json::json!({
                            "kind": format!("{:?}", event.kind),
                            "state": format!("{:?}", self.status.state),
                        }),
                    );
                }
                // Cancel the active desktop action immediately, but return to Listening
                // instead of dead Paused so SkyIsland voice mode never becomes deaf/mute!
                let mut microphone = self.speech.take();
                if self.interrupt(Listening).await.is_ok() {
                    if let Some(mic) = &mut microphone {
                        mic.epoch = self.current_epoch();
                    }
                    self.speech = microphone;
                    if self.speech.is_none() {
                        self.listen();
                    } else if self.is_headless_voice()
                        && self.dialogue.is_none()
                        && self.job.is_none()
                    {
                        self.prepare_brain(BrainInput::Audio(Vec::new()), None);
                    }
                }
            } else {
                if self.config.deadband_px >= 32.0 {
                    crate::session_log::record(
                        "takeover_pause",
                        serde_json::json!({
                            "kind": format!("{:?}", event.kind),
                            "state": format!("{:?}", self.status.state),
                        }),
                    );
                }
                let _ = self.interrupt(Paused).await;
            }
        }
    }

    pub(super) fn is_headless_voice(&self) -> bool {
        self.models.capabilities.brain_audio_input && self.no_overlay
    }

    pub(super) async fn recover_headless_or_pause(
        &mut self,
        error: impl std::fmt::Display,
        prewarm: bool,
    ) {
        if self.is_headless_voice() {
            self.report_error(error);
            let mut microphone = self.speech.take();
            if self.interrupt(Listening).await.is_ok() {
                if let Some(mic) = &mut microphone {
                    mic.epoch = self.current_epoch();
                }
                self.speech = microphone;
                if self.speech.is_none() {
                    self.listen_with_prewarm(prewarm);
                } else if prewarm && self.dialogue.is_none() && self.job.is_none() {
                    self.prepare_brain(BrainInput::Audio(Vec::new()), None);
                }
            }
        } else {
            self.pause_with_error(error).await;
        }
    }

    fn current_window_key(&self) -> Option<String> {
        self.last
            .as_ref()
            .and_then(|o| o.active_window.as_ref())
            .map(|w| format!("{}|{}", w.id, w.title))
    }

    fn refresh_recent_typed_window(&mut self, cur_win: &Option<String>) {
        let now = Instant::now();
        let expired = self
            .recent_typed_at
            .is_some_and(|at| now.saturating_duration_since(at) > Duration::from_secs(5));
        if expired || self.recent_typed_window != *cur_win {
            self.recent_typed_text.clear();
            self.recent_typed_at = None;
            self.recent_typed_window = cur_win.clone();
        }
    }

    fn record_recent_typed(&mut self, text: &str, cur_win: Option<String>) {
        self.refresh_recent_typed_window(&cur_win);
        self.recent_typed_text.push_str(text);
        let count = self.recent_typed_text.chars().count();
        if count > 256 {
            let drop_chars = count - 256;
            if let Some((byte_idx, _)) = self.recent_typed_text.char_indices().nth(drop_chars) {
                self.recent_typed_text.drain(..byte_idx);
            }
        }
        self.recent_typed_at = Some(Instant::now());
        self.recent_typed_window = cur_win;
    }

    async fn begin_edit(&mut self) -> Result<(), ControlError> {
        if self.status.state == Terminated {
            return Err(ControlError::Blocked(Terminated));
        }
        self.interrupt(Editing).await
    }

    async fn resume(&mut self) -> Result<(), ControlError> {
        if self.status.state == Reviewing {
            return Err(ControlError::Blocked(Reviewing));
        }
        if matches!(self.status.state, Terminated | Paused | Editing) {
            self.last_escape = None;
            self.bump_epoch();
            self.status.state = Ready;
            self.listen();
            self.present().await?;
        }
        Ok(())
    }

    fn retire_generation(&mut self) {
        self.partial(String::new());
        self.repeats.reset();
        self.active_command = None;
        self.active_command_is_passive = false;
        self.hud_command = None;
        self.review_observation = None;
        self.instant_turn = false;
        self.instant_browser_only = true;
        self.instant_at_cursor = false;
        self.audio_queue.clear();
        self.takeover_until = None;
        self.command_grace_until = None;
        self.motion_window_start = None;
        self.motion_acc = (0.0, 0.0);
        self.vision_refresh = None;
        self.recent_typed_text.clear();
        self.recent_typed_at = None;
        self.recent_typed_window = None;
        self.token.cancel();
        self.dialogue = None;
        self.speech = None;
        self.playback = None;
        self.token = CancellationToken::new();
        self.status.generation_id += 1;
        self.bump_epoch();
    }

    fn report_error(&self, error: impl std::fmt::Display) {
        let _ = self.events.send(SessionEvent::Error(error.to_string()));
    }

    async fn pause_with_error(&mut self, error: impl std::fmt::Display) {
        self.report_error(error);
        let _ = self.interrupt(Paused).await;
    }

    async fn interrupt(&mut self, state: SessionState) -> Result<(), ControlError> {
        let leaving_running = self.status.state == Running && state == Listening;
        self.overlay.invalidate_feedback(self.status.generation_id);
        self.retire_generation();
        self.status.scene_revision += 1;
        self.status.state = state;
        self.status.review_id = None;
        self.pending = None;
        self.status.observation_id = None;
        self.last = None;
        self.shapes.clear();
        // Poll cancellation while releasing. An in-flight apply may still hold
        // the backend lock that release_all_inputs needs. A hidden HUD also
        // needs its paired restore before we present the new state.
        let job = self.job.take();
        let (drained, released, flushed) = tokio::join!(
            async move {
                match job {
                    Some(job) => Some(job.await.1),
                    None => None,
                }
            },
            self.desktop.release_all_inputs(),
            async {
                if let Some(audio) = &self.audio {
                    audio.flush_playback().await?;
                }
                Ok::<_, AudioError>(())
            }
        );
        if let Some(completion) = drained {
            let interrupted = if blocked(state) {
                ControlError::Blocked(state)
            } else {
                ModelError::Cancelled.into()
            };
            match completion {
                Completion::Proposed(reply, _)
                | Completion::Rechecked(reply, _)
                | Completion::Submitted(reply, _)
                | Completion::Annotated(reply, _, _) => {
                    self.respond(reply, Err(interrupted));
                }
                Completion::Prompt(reply, _) => {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(interrupted));
                    }
                }
                Completion::Observed(reply, _) => {
                    let _ = reply.send(Err(interrupted));
                }
            }
        }
        if let Err(error) = &released {
            self.report_error(error);
        }
        if let Err(error) = &flushed {
            self.report_error(error);
        }
        if (released.is_err() || flushed.is_err()) && state != Terminated {
            self.status.state = Paused;
        }
        // A replacement command draws Running in its cancellable capture job.
        if self.status.state != Running {
            self.present()
                .await
                .inspect_err(|error| self.report_error(error))?;
        }
        if leaving_running {
            self.takeover_until = Some(Instant::now());
        }
        released?;
        flushed?;
        Ok(())
    }

    pub(super) fn present(&self) -> BoxFuture<'_, Result<(), OverlayError>> {
        self.overlay.present_hud(self.scene(), self.hud_context())
    }

    fn hud_context(&self) -> HudContext {
        HudContext {
            generation_id: self.status.generation_id,
            command: self.hud_command.clone(),
            review_target: None,
        }
    }

    fn scene(&self) -> Scene {
        let pill = match self.status.state {
            Ready => PillState::Ready,
            Listening => PillState::Listening,
            Running => PillState::Running,
            Paused => PillState::Paused,
            Editing => PillState::Editing,
            Reviewing => PillState::Reviewing(self.pending.as_ref().unwrap().prompt.clone()),
            Terminated => PillState::Terminated,
        };
        // The reference rectangle is only used by canvas shapes after a capture.
        let bounds = self.last.as_ref().map(|o| o.bounds).unwrap_or(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        });
        Scene {
            revision: self.status.scene_revision,
            bounds,
            shapes: self.shapes.clone(),
            pill,
        }
    }

    async fn complete(&mut self, completion: Completion) {
        match completion {
            Completion::Prompt(reply, result) => {
                if let Ok(BrainInput::Text(text)) = &result {
                    let caps = self.desktop.capabilities();
                    let active = self.last.as_ref().and_then(|o| o.active_window.as_ref());
                    if caps.capture
                        && caps.input_injection
                        && let Some(action) = instant::parse_with_context(
                            text,
                            instant::InstantContext {
                                active_window: active,
                                last_scroll: self.last_scroll,
                                semantic_nodes: None,
                            },
                        )
                        && action.browser_only
                    {
                        self.submit_instant(action, reply).await;
                        return;
                    }
                }
                if let Err(error) = &result {
                    self.recover_headless_or_pause(error, false).await;
                }
                let result = result.map(|input| self.open_brain(input));
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            Completion::Proposed(reply, result) => {
                if let Err(error) = &result {
                    self.pause_with_error(error).await;
                }
                self.respond(
                    reply,
                    result.map(|()| self.nack("Awaiting confirmation on the desktop")),
                );
            }
            Completion::Rechecked(reply, result) => {
                if let Err(error) = &result {
                    self.report_error(error);
                }
                self.rechecked(reply, result).await;
            }
            Completion::Submitted(reply, result) => {
                if result.is_err() {
                    let _ = self.desktop.release_all_inputs().await;
                }
                let result = match result {
                    Err(ControlError::Desktop(DesktopError::StaleObservation(_))) => {
                        Ok(self.nack("Stale observation"))
                    }
                    result => result,
                };
                self.respond(reply, result);
            }
            Completion::Observed(reply, result) => {
                let _ = reply.send(result);
            }
            Completion::Annotated(reply, result, receipt) => {
                let result = result.map(|shapes| {
                    self.shapes = shapes;
                    self.status.scene_revision += 1;
                    receipt.unwrap_or_else(|| self.ack())
                });
                self.respond(reply, result);
            }
        }
    }

    fn context(&self, cancellation_token: CancellationToken) -> Ctx {
        Ctx {
            session_id: self.status.session_id.clone(),
            generation_id: self.status.generation_id,
            deadline: Instant::now() + self.config.model_timeout,
            cancellation_token,
        }
    }

    fn work(&self) -> Work {
        Work {
            ctx: self.context(self.token.child_token()),
            verify: self.models.verify.clone(),
            motor: self.models.motor.clone(),
            continuous: self.models.capabilities.continuous_motor,
            marker: None,
            desktop: self.desktop.clone(),
            overlay: self.overlay.clone(),
            capture_request: self.capture_request.clone(),
            last: self.last.clone(),
        }
    }

    fn ack(&self) -> ResultMsg {
        let now = Instant::now();
        work::executed(
            Receipt {
                observation_id: self.status.observation_id.unwrap_or_default(),
                started_at: now,
                completed_at: now,
            },
            None,
        )
    }

    fn nack(&self, reason: &str) -> ResultMsg {
        ResultMsg::Nack {
            reason: reason.into(),
            current_generation: self.status.generation_id,
            current_revision: self.status.scene_revision,
        }
    }

    fn reject(
        &self,
        envelope: &Envelope,
        update: &Update,
    ) -> Option<Result<ResultMsg, ControlError>> {
        let status = &self.status;
        if envelope.session_id != status.session_id
            || envelope.generation_id != status.generation_id
        {
            return Some(Ok(self.nack("Stale session or generation")));
        }
        if envelope.scene_revision != status.scene_revision
            || matches!(update, Update::SceneDelta { base_revision, .. } if *base_revision != status.scene_revision)
        {
            return Some(Ok(self.nack("Stale scene revision")));
        }
        // Confirmation captures a fresh frame. The tool can still be cancelled
        // against its original frame, but no other action gets this exception.
        let cancels_reviewed = matches!(update, Update::Cancelled(_))
            && self.active_command.as_ref() == Some(&envelope.command_id)
            && envelope.observation_id == self.review_observation;
        if envelope.observation_id.is_some()
            && envelope.observation_id != status.observation_id
            && !cancels_reviewed
        {
            return Some(Ok(self.nack("Stale observation")));
        }
        if blocked(status.state) && !matches!(update, Update::Ready(Action::Stop)) {
            return Some(Err(ControlError::Blocked(status.state)));
        }
        None
    }

    fn input_error(&self, update: &Update) -> Option<ControlError> {
        (!self.desktop.capabilities().input_injection && gate::acts_on_desktop(update)).then(|| {
            DesktopError::Unavailable(
                "Input control is not available on this desktop. It can be observed only".into(),
            )
            .into()
        })
    }

    async fn submit(&mut self, envelope: Envelope, update: Update, reply: Destination) {
        if let Some(rejected) = self.reject(&envelope, &update) {
            self.respond(reply, rejected);
            return;
        }
        if !self.desktop.capabilities().capture
            && !matches!(update, Update::Ready(Action::Stop) | Update::Cancelled(_))
        {
            self.respond(
                reply,
                Err(DesktopError::Unavailable("No display connected".into()).into()),
            );
            return;
        }
        // A capture-only desktop can be watched but not driven. This runs before
        // anything is proposed for review or handed to a motor or the launcher,
        // so no route to the desktop is left open, semantic actions included.
        if let Some(error) = self.input_error(&update) {
            self.respond(reply, Err(error));
            return;
        }
        self.status.next_seq += 1;
        if matches!(update, Update::Ready(Action::Stop) | Update::Cancelled(_)) {
            if matches!(update, Update::Cancelled(_)) && self.is_headless_voice() {
                let mut microphone = self.speech.take();
                let result = self.interrupt(Listening).await.map(|_| self.ack());
                if result.is_ok() {
                    if let Some(mic) = &mut microphone {
                        mic.epoch = self.current_epoch();
                    }
                    self.speech = microphone;
                    if self.speech.is_none() {
                        self.listen_with_prewarm(false);
                    }
                }
                self.respond(reply, result);
                return;
            }
            let state = if matches!(update, Update::Cancelled(_)) {
                Paused
            } else {
                Terminated
            };
            let result = self.interrupt(state).await.map(|_| self.ack());
            self.respond(reply, result);
            return;
        }
        let cur_win = self.current_window_key();
        self.refresh_recent_typed_window(&cur_win);
        let typed_payload: Option<String> = match &update {
            Update::Ready(Action::Text(t)) => Some(t.clone()),
            Update::SemanticAction { intent, target, .. }
                if intent.eq_ignore_ascii_case("clipboard_paste") && !target.is_empty() =>
            {
                Some(target.clone())
            }
            _ => None,
        };
        let split_shell_evasion = typed_payload.as_deref().is_some_and(|payload| {
            let mut combined = String::with_capacity(self.recent_typed_text.len() + payload.len());
            combined.push_str(&self.recent_typed_text);
            combined.push_str(payload);
            gate::shell(&combined)
        });
        let autonomy = crate::models::brain::agent_bridge::load_autonomy_mode();
        let is_turbo = autonomy == crate::models::brain::agent_bridge::AutonomyMode::Turbo;
        let targets_shell_window = !is_turbo
            && gate::is_shell_or_run_window(
                self.last.as_ref().and_then(|o| o.active_window.as_ref()),
            )
            && match &update {
                Update::Ready(Action::Text(_)) => true,
                Update::Ready(Action::Key { chord }) => gate::chord_tokens(chord)
                    .iter()
                    .any(|k| matches!(k.as_str(), "enter" | "return")),
                Update::Ready(
                    Action::Click {
                        target: Target::Point(_),
                        ..
                    }
                    | Action::Move {
                        target: Target::Point(_),
                    }
                    | Action::Scroll {
                        target: Target::Point(_),
                        ..
                    }
                    | Action::Drag {
                        from: Target::Point(_),
                        ..
                    }
                    | Action::Drag {
                        to: Target::Point(_),
                        ..
                    },
                ) => true,
                Update::SemanticAction { intent, .. }
                    if intent.eq_ignore_ascii_case("clipboard_paste") =>
                {
                    true
                }
                _ => false,
            };
        let mut gate = gate::classify(
            &update,
            self.status.next_seq - 1,
            self.config.review_timeout,
        );
        if matches!(gate, Gate::Allow) && (split_shell_evasion || targets_shell_window) {
            gate = Gate::Review {
                review_id: self.status.next_seq - 1,
                deadline: Instant::now() + self.config.review_timeout,
            };
        }
        if let Gate::Block(reason) = gate {
            self.respond(reply, Ok(ResultMsg::Failed(reason)));
            return;
        }
        if reply.command_id.is_some()
            && gate::acts_on_desktop(&update)
            && self.repeats.blocks(&update)
        {
            self.respond(
                reply,
                Ok(self.nack(
                    "Repeated identical desktop action blocked. Inspect the screen or try a different approach.",
                )),
            );
            return;
        }
        if let Gate::Review {
            deadline,
            review_id,
        } = gate
        {
            if self.is_headless_voice() {
                use crate::models::brain::agent_bridge::AutonomyMode;
                // In Turbo mode, the user explicitly opted into full unrestricted autonomy:
                // execute directly without headless gate blocks (2x Esc / mouse stop still works).
                if autonomy != AutonomyMode::Turbo {
                    // In Manual mode, block EVERY review-classified action in hands-free mode.
                    // In Safe / Auto mode, strictly block destructive keys, system chords,
                    // shell commands (including split-text & shell/Run-window targeting),
                    // shell interpreter launches, and English/German delete/purchase/financial actions.
                    let high_risk = if autonomy == AutonomyMode::Manual
                        || split_shell_evasion
                        || targets_shell_window
                    {
                        true
                    } else {
                        match &update {
                            Update::Ready(Action::Key { chord }) => {
                                let tokens = gate::chord_tokens(chord);
                                let has_delete = tokens
                                    .iter()
                                    .any(|k| matches!(k.as_str(), "delete" | "del"));
                                let has_mod_enter = tokens.len() > 1
                                    && tokens
                                        .iter()
                                        .any(|k| matches!(k.as_str(), "enter" | "return"));
                                has_delete
                                    || gate::is_dangerous_system_chord(&tokens)
                                    || (autonomy == AutonomyMode::Safe && has_mod_enter)
                            }
                            Update::Ready(Action::Text(t)) => {
                                gate::shell(t) || gate::high_risk_headless(t)
                            }
                            Update::Ready(Action::Click {
                                target: Target::Query(label),
                                ..
                            }) => gate::high_risk_headless(label),
                            Update::Ready(Action::Drag { from, to }) => {
                                matches!(from, Target::Query(label) if gate::high_risk_headless(label))
                                    || matches!(to, Target::Query(label) if gate::high_risk_headless(label))
                            }
                            Update::SemanticAction {
                                intent,
                                target,
                                expected_effect,
                            } => {
                                (intent.eq_ignore_ascii_case("launch_app")
                                    && gate::shell_interpreter_app(target))
                                    || gate::high_risk_headless(intent)
                                    || gate::high_risk_headless(target)
                                    || gate::high_risk_headless(expected_effect)
                            }
                            _ => true,
                        }
                    };
                    if high_risk {
                        let pw_focused = self.is_password_focused();
                        crate::session_log::record(
                            "gate_blocked_headless",
                            serde_json::json!({
                                "autonomy": autonomy.id(),
                                "summary": gate::summary_redacted(&update, pw_focused),
                            }),
                        );
                        self.respond(
                            reply,
                            Ok(ResultMsg::Failed(format!(
                                "Blocked in {} mode. Switch to Turbo mode or confirm manually.",
                                autonomy.display_name()
                            ))),
                        );
                        return;
                    }
                }
            } else {
                self.propose(update, reply, review_id, deadline);
                return;
            }
        }
        if let Some(payload) = typed_payload
            && !self.is_password_focused()
        {
            self.record_recent_typed(&payload, cur_win);
        }
        if let Update::Ready(Action::Scroll { delta, .. }) = &update {
            self.last_scroll = Some((Instant::now(), *delta));
        }
        self.execute(update, reply);
    }

    fn execute(&mut self, update: Update, reply: Destination) {
        self.vision_refresh = None;
        let entering = self.status.state != Running;
        self.status.state = Running;
        // Grant a short launch grace window when entering Running or launching an OS URL/app
        // so stray OS focus/keyboard events never cancel `open_url`/`launch_app` 9ms after start.
        if self.config.deadband_px >= 32.0
            && (entering || matches!(update, Update::SemanticAction { .. }))
        {
            self.command_grace_until = Some(Instant::now() + Duration::from_millis(650));
        }
        if let Some(changes) = canvas::changes(&update) {
            self.annotate(reply, changes, None);
            return;
        }
        let mut work = self.work();
        let instant = self.instant_turn;
        let instant_browser_only = self.instant_browser_only;
        let instant_at_cursor = self.instant_at_cursor;
        let presentation = (entering || instant).then(|| (self.scene(), self.hud_context()));
        let cues = self.feedback();
        let fragment = matches!(update, Update::Begin(_) | Update::Delta(_));
        let ack = self.ack();
        let is_burst_mid = self.is_headless_voice()
            && matches!(
                update,
                Update::Ready(
                    Action::Click { .. }
                        | Action::Text(_)
                        | Action::Key { .. }
                        | Action::Drag { .. }
                        | Action::Scroll { .. }
                        | Action::Move { .. }
                )
            )
            && self
                .dialogue
                .as_mut()
                .is_some_and(Dialogue::has_queued_update);
        self.active_command = reply.command_id.clone();
        self.active_command_is_passive = matches!(
            update,
            Update::Ready(Action::Wait(_) | Action::WaitFor { .. } | Action::Inspect { .. })
        );
        self.job = Some(Box::pin(async move {
            let result = async {
                if let Some((scene, context)) = presentation {
                    work.wait(work.overlay.present_hud(scene, context)).await?;
                }
                if fragment {
                    return Ok(ack);
                }
                ActionFeedback::attach(&mut work, cues.clone());
                if instant {
                    let result = instant::execute_action(
                        &mut work,
                        update,
                        instant_browser_only,
                        instant_at_cursor,
                    )
                    .await?;
                    // The foreground and scroll position may have changed.
                    work.last = None;
                    return Ok(result);
                }
                let feedback = !is_burst_mid
                    && reply.command_id.is_some()
                    && !matches!(
                        update,
                        Update::Ready(Action::Inspect { .. } | Action::Wait(_))
                    );
                let enter_settle_ms = match &update {
                    Update::Ready(Action::Key { chord }) => {
                        let tokens = gate::chord_tokens(chord);
                        let has_enter = tokens
                            .iter()
                            .any(|k| matches!(k.as_str(), "enter" | "return"));
                        let has_paste = tokens.iter().any(|k| k == "v")
                            && tokens.iter().any(|k| {
                                matches!(
                                    k.as_str(),
                                    "ctrl" | "control" | "meta" | "cmd" | "command"
                                )
                            });
                        // Give Gmail/Google/Lichess searches enough time after Enter to start
                        // rendering real results instead of capturing a blank loading frame.
                        if has_enter {
                            450
                        } else if has_paste {
                            220
                        } else {
                            45
                        }
                    }
                    // Give standalone UI clicks enough time for modals/menus/SPA state updates
                    // to paint before taking the post-click frame (prevents spurious double-clicks).
                    Update::Ready(Action::Click { .. }) => 180,
                    _ => 35,
                };
                let result = work.execute_with_capture(update, !is_burst_mid).await?;
                if is_burst_mid {
                    // Brief UI focus/input settle between chained batch actions without a 180ms
                    // throwaway 4K screen capture (~12x faster multi-action bursts!).
                    work.wait(async {
                        tokio::time::sleep(Duration::from_millis(22)).await;
                        Ok::<_, ModelError>(())
                    })
                    .await?;
                } else if feedback
                    && matches!(result, ResultMsg::Executed { .. })
                    && let Err(failure) = work.after_with_settle(enter_settle_ms).await
                {
                    return Ok(failure);
                }
                Ok(result)
            }
            .await;
            if !fragment {
                cues.send(HudCueKind::ActionFinished);
            }
            (work, Completion::Submitted(reply, result))
        }));
    }

    fn annotate(
        &mut self,
        reply: Destination,
        changes: Vec<OverlayShape>,
        receipt: Option<ResultMsg>,
    ) {
        if !changes.iter().all(canvas::valid) {
            self.respond(
                reply,
                Err(ControlError::InvalidRequest("Invalid canvas shape".into())),
            );
            return;
        }
        let mut scene = self.scene();
        let context = self.hud_context();
        scene.revision += 1;
        if changes.is_empty() {
            scene.shapes.clear();
        }
        scene.shapes.extend(changes);
        let mut work = self.work();
        self.active_command = reply.command_id.clone();
        self.active_command_is_passive = true;
        self.job = Some(Box::pin(async move {
            let result = async {
                if !scene.shapes.is_empty() {
                    scene.bounds = work.before().await?.bounds;
                }
                work.wait(work.overlay.present_hud(scene.clone(), context))
                    .await?;
                Ok(scene.shapes)
            }
            .await;
            (work, Completion::Annotated(reply, result, receipt))
        }));
    }
}
