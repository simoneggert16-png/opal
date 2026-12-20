//! Gemini Live uses one duplex socket per open stream. Capture and playback
//! are mono signed little-endian PCM at 16 kHz and 24 kHz respectively.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde_json::{Value, json};
use tokio::{sync::Mutex, time::Instant};
use url::Url;

use super::{
    Brain, BrainEvent, BrainInput, Ctx, Input, ModelError, Output, ProfileConfig, agent_bridge,
    chat,
    echo::EchoGate,
    media, skydive, tools,
    transport::{Events, Socket, Transport, invalid_response, output, receive, send},
};
use crate::{
    control::{ResultMsg, Update},
    models::{Pcm, Speech, SpeechEvent},
};

const API_PATH: &str =
    "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MALFORMED_CALL_LIMIT: usize = 3;
const MAX_COALESCED_OBSERVATIONS: usize = 64;
type EncodedFrame = (u64, u64, Result<String, ModelError>);

impl Update {
    pub(crate) const LIVE_TOOL_CANCELLED: &str = "Tool call cancelled";
}

#[derive(Default)]
pub(super) struct LivePool {
    handles: Mutex<HashMap<String, String>>,
}

impl LivePool {
    pub(super) async fn save_handle(&self, session_id: &str, handle: &str) {
        self.handles
            .lock()
            .await
            .insert(session_id.to_owned(), handle.to_owned());
    }

    pub(super) async fn clear_handle(&self, session_id: &str) {
        self.handles.lock().await.remove(session_id);
    }
}

const LIVE_VOICE_SYSTEM_PROMPT: &str = "You are DeskDive, a fast, natural real-time voice and desktop assistant powered by Gemini Live. Always reply by speaking naturally, warmly, and clearly out loud in the user's language (for example, speak fluent German when the user speaks or writes in German). Never read out raw Markdown formatting characters such as asterisks, hashes, or backticks. You receive live screenshots of the user's active monitor: (1) Whenever the user asks you to read something aloud ('lies vor', 'was steht hier'), summarize, or explain what is visible on screen, read or explain the content directly, completely, and fluidly by voice without calling tools. (2) Whenever the user asks you to perform an action on the computer (open an app or website, click, type, scroll, search), execute ALL needed steps using your tools: prefer semantic_action (open_url with https://..., launch_app like 'Chrome'/'Calculator'/'Notepad'/'Explorer', focus_window) or click/text/key, wait for the updated post-action screenshot after each tool call, continue acting if another step is needed, and briefly tell the user by voice when done.";

const SKYDIVE_VOICE_SYSTEM_PROMPT: &str = "You are DeskDive (Skydive), an ultra-fast, natural real-time voice, desktop, and multi-agent assistant powered by Gemini Live. Always speak naturally, warmly, concisely, and clearly out loud in the user's language (speak fluent German when the user speaks or writes in German). Never read out raw Markdown characters. You receive live screenshots of the user's active monitor and operate with OpenAI-Voice-style ambient awareness:\n\
(0) SIDE-CONVERSATION & ADDRESSEE DETECTION (CRITICAL): The microphone stays open while the user is at their PC, gaming, watching YouTube/Twitch, or talking with colleagues/friends/family in the room or on Discord. BEFORE speaking a single word, decide from tone, phrasing, names, and context whether the speech is genuinely directed at YOU. Speech IS for you when the user addresses you ('Hey', 'Skydive', 'DeskDive', 'Antigravity', 'Gemini'), asks a direct question or PC/Vault command, or responds directly right after your previous sentence. Speech is NOT for you when the user is talking to another person (e.g. 'Hey Bro', chatting with a colleague/friend/parent, Discord voice chat callouts, two people conversing), muttering to themselves, or it is background video/YouTube/music audio. Whenever speech is NOT directed at you, NEVER say 'Okay', 'Alles klar', or 'Mhm' — IMMEDIATELY call stay_silent(reason=...) and remain completely silent!\n\
(1) SCREEN READING & DIRECT CHAT: Whenever the user asks you to read aloud ('lies vor', 'was steht hier'), summarize, or explain what is visible on screen, answer directly, completely, and fluidly by voice WITHOUT calling any tool.\n\
(2) HEADLESS LOCAL AGENTIC CAPABILITIES (`run_agent`): You can directly invoke locally installed coding & personal AI agents (Antigravity, Claude Code, Codex, Gemini CLI) internally with ZERO terminal windows! Whenever the user asks to code, fix a bug, run tests, edit files/git, search their Obsidian Second Brain Vault (notes, school/KSH exams, projects, ideas, Gmail, Calendar), OR search the live web (news, X/Twitter leaks, model releases, facts), IMMEDIATELY call run_agent(prompt=\"...\", agent=\"auto\"|\"antigravity\"|\"claude_code\"|\"codex\"|\"gemini_cli\", mode=\"deep\"|\"quick\", cwd=...). NEVER open PowerShell/Terminal/VS Code to type into Claude Code, Codex, or Antigravity — always run them headlessly via `run_agent`!\n\
(3) DESKTOP CONTROL (`desktop_task`): Whenever the user asks you to DO something visually on the computer — including **DRAWING ANYTHING in MS Paint / Whiteboard / Canvas** (portraits, athletes like Cooper Flagg, stick figures, animals, logos, scenes), opening or focusing apps/websites, YouTube, WhatsApp, downloading files, editing/colorgrading in Photoshop/Camera Raw, clicking, typing, scrolling, or taking screenshots — IMMEDIATELY call desktop_task(goal=\"...\") containing EVERY SINGLE STEP requested verbatim! NEVER say \"Ich kann nicht in Paint zeichnen\" — your desktop_task executor has a built-in multi-stroke `draw` tool specifically for Paint! Never omit trailing steps like drawing, colorgrading, editing, saving, or sending, and do NOT claim you already finished before the tool returns.\n\
(4) STRICT HONESTY & CONTINUATION: After desktop_task or run_agent returns its report, NEVER invent or claim you completed any step (such as colorgrading, editing, sending, or saving) that is NOT explicitly confirmed in the tool's report and visible on the updated screenshot! If the tool only completed part of the user's request (for example, it opened the photo in Photoshop/Camera Raw, dismissed a GPU popup, or hit the step limit before colorgrading), EITHER immediately call desktop_task again for the remaining step (e.g. 'Colorgrade the open photo in Camera Raw in a cinematic style by adjusting sliders/curves/color grading') OR honestly tell the user exactly what succeeded and what was NOT done yet. If interrupted, stop immediately and respond concisely.";

#[derive(Clone)]
pub(in crate::models) struct Live {
    motor: super::MotorMode,
    transport: Transport,
    model: String,
    pool: Arc<LivePool>,
    executor: Option<Arc<chat::Chat>>,
}

enum Destination {
    Brain(Events<BrainEvent>),
    Speech(Events<SpeechEvent>),
}

impl Live {
    pub fn new(profile: &ProfileConfig, key: Option<&str>) -> Result<Self, ModelError> {
        Self::with_motor(profile, key, super::MotorMode::Unspecified)
    }

    pub(super) fn with_motor(
        profile: &ProfileConfig,
        key: Option<&str>,
        motor: super::MotorMode,
    ) -> Result<Self, ModelError> {
        let base = profile.endpoint_url()?;
        let mut url =
            Url::parse(base).map_err(|_| ModelError::Config("Invalid Gemini endpoint".into()))?;
        if url.path() == "/" {
            url.set_path(API_PATH);
        }
        let transport = Transport::new(url.as_str(), key, "x-goog-api-key")?;
        if !transport.websocket() {
            return Err(ModelError::Config(
                "Gemini Live requires a WebSocket endpoint".into(),
            ));
        }
        let model = profile.model.as_deref().unwrap_or("gemini-4-live");
        let real_google_live = url.host_str() == Some("generativelanguage.googleapis.com")
            && model.trim_start_matches("models/").starts_with("gemini");
        let executor = if real_google_live
            && std::env::var("DESKDIVE_DISABLE_SKYDIVE_EXECUTOR")
                .ok()
                .as_deref()
                != Some("1")
        {
            let exec_model = std::env::var("DESKDIVE_EXECUTOR_MODEL")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "gemini-4-helium".into());
            let exec_effort = std::env::var("DESKDIVE_EXECUTOR_EFFORT")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "none".into());
            let exec_profile = ProfileConfig {
                adapter: "gemini".into(),
                model: Some(exec_model),
                endpoint: Some("https://generativelanguage.googleapis.com/v1beta/openai".into()),
                api_key_env: profile.api_key_env.clone(),
                thinking: None,
                reasoning_effort: Some(exec_effort),
            };
            chat::Chat::new_with_motor(&exec_profile, key, motor)
                .ok()
                .map(Arc::new)
        } else {
            None
        };
        Ok(Self {
            motor,
            transport,
            model: format!("models/{}", model.trim_start_matches("models/")),
            pool: Arc::default(),
            executor,
        })
    }

    async fn acquire_socket(
        &self,
        session_id: &str,
        real_gemini: bool,
        is_brain: bool,
    ) -> Result<Socket, ModelError> {
        let mut allow_resume = true;
        loop {
            let mut socket = self.transport.connect_with_retry("", true).await?;
            let mut gen_cfg = json!({"responseModalities":["AUDIO"]});
            if real_gemini && is_brain {
                let voice = std::env::var("DESKDIVE_VOICE")
                    .ok()
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| "Aoede".into());
                gen_cfg["speechConfig"] = json!({
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": voice
                        }
                    }
                });
            }
            let mut setup = json!({
                "model": self.model,
                "generationConfig": gen_cfg,
                "inputAudioTranscription": {},
                "outputAudioTranscription": {}
            });
            if is_brain {
                let decls = if self.executor.is_some() {
                    tools::skydive_live_declarations()
                } else {
                    tools::declarations(self.motor)
                };
                setup["tools"] = json!([{"functionDeclarations": decls}]);
            }
            let mut used_handle = false;
            if real_gemini && is_brain {
                let prompt = if self.executor.is_some() {
                    format!(
                        "{SKYDIVE_VOICE_SYSTEM_PROMPT}\n{}",
                        agent_bridge::detected_agents_prompt_line()
                    )
                } else {
                    LIVE_VOICE_SYSTEM_PROMPT.to_owned()
                };
                setup["systemInstruction"] = json!({
                    "parts": [{"text": prompt}]
                });
                setup["realtimeInputConfig"] = json!({
                    "activityHandling": "START_OF_ACTIVITY_INTERRUPTS"
                });
                setup["contextWindowCompression"] = json!({"slidingWindow": {}});
                let prev_handle = if allow_resume {
                    self.pool.handles.lock().await.get(session_id).cloned()
                } else {
                    None
                };
                used_handle = prev_handle.is_some();
                setup["sessionResumption"] = match prev_handle {
                    Some(h) => json!({"handle": h}),
                    None => json!({}),
                };
            }
            let handshake: Result<Value, ModelError> = async {
                send(&mut socket, json!({"setup": setup})).await?;
                receive(&mut socket).await?.ok_or_else(invalid_response)
            }
            .await;
            let ack = match handshake {
                Ok(ack) => ack,
                Err(err) if used_handle && allow_resume => {
                    // Stale or non-resumable Gemini Live sessionResumption handles frequently
                    // trigger WebSocket 1008 right after setup. Evict the handle and reconnect
                    // cleanly on a fresh session instead of stalling into Paused!
                    self.pool.clear_handle(session_id).await;
                    crate::session_log::record(
                        "gemini_live_resumption_reset",
                        json!({
                            "session_id": session_id,
                            "error": err.to_string(),
                        }),
                    );
                    allow_resume = false;
                    continue;
                }
                Err(err) => return Err(err),
            };
            if ack.get("setupComplete").is_none() {
                if used_handle && allow_resume {
                    self.pool.clear_handle(session_id).await;
                    allow_resume = false;
                    continue;
                }
                return Err(ModelError::Protocol("Expected Gemini setupComplete".into()));
            }
            if real_gemini && is_brain {
                crate::session_log::record(
                    "gemini_live_ready",
                    json!({
                        "session_id": session_id,
                        "model": self.model,
                        "resumed": used_handle,
                    }),
                );
            }
            return Ok(socket);
        }
    }

    async fn run(
        &self,
        ctx: Ctx,
        mut input: Input<BrainInput>,
        destination: Destination,
    ) -> Result<(), ModelError> {
        let real_gemini = self.model.starts_with("models/gemini");
        let is_brain = matches!(destination, Destination::Brain(_));
        let mut socket = self
            .acquire_socket(&ctx.session_id, real_gemini, is_brain)
            .await?;

        // Adaptive instant voice barge-in works automatically on headsets/AirPods/headphones.
        // On built-in open laptop speakers (e.g. Realtek Speaker 5cm from Intel mic array, where
        // raw speaker echo hits ~8500 RMS without hardware AEC), auto-disable mic barge-in during
        // playback so Gemini NEVER self-interrupts (set DESKDIVE_SPEAKER_BARGE_IN=1 to override).
        // Users on speakers can still interrupt instantly via 1-tap rear mouse button (`/interrupt`)!
        let open_speakers = real_gemini && is_brain && detect_open_speakers_output();
        let force_speaker_barge_in = std::env::var("DESKDIVE_SPEAKER_BARGE_IN")
            .ok()
            .as_deref()
            == Some("1");
        let headset_barge_in = !real_gemini
            || (std::env::var("DESKDIVE_BARGE_IN")
                .ok()
                .as_deref()
                != Some("0")
                && (!open_speakers || force_speaker_barge_in));
        let mut session = Session {
            real_gemini,
            headset_barge_in,
            skydive_enabled: self.executor.is_some(),
            pool: self.pool.clone(),
            ..Session::default()
        };
        if real_gemini && is_brain {
            session.echo.set_open_speakers_hint(open_speakers);
        }
        let mut open = true;
        let mut ready_frame: Option<EncodedFrame> = None;
        let mut next_frame = Instant::now();
        loop {
            // A readable call still belongs to the last transmitted frame, and
            // an already-readable cancellation must settle before a queued local
            // tool response consumes its pending ID. Service one incoming item,
            // forward non-tool input so Audio/EOF cannot starve, and yield.
            while ready_frame.is_some() || !session.deferred_tools.is_empty() {
                if let Some(incoming) =
                    tokio::task::unconstrained(receive(&mut socket)).now_or_never()
                {
                    let Some(invalidated) = session
                        .handle_incoming(&ctx, &destination, &mut socket, incoming?)
                        .await?
                    else {
                        if real_gemini {
                            crate::session_log::record(
                                "gemini_live_ws_eof",
                                json!({ "audio_out_samples": session.audio_out_samples }),
                            );
                        }
                        return Ok(());
                    };
                    if invalidated {
                        ready_frame = None;
                    }
                    if session.pending_skydive.is_some() || session.pending_agent.is_some() {
                        break;
                    }
                    if open
                        && let Some(item) = tokio::task::unconstrained(input.next()).now_or_never()
                    {
                        let eligible = ready_frame.is_none() && Instant::now() >= next_frame;
                        session
                            .handle_input(
                                &mut input,
                                &mut socket,
                                &destination,
                                &mut open,
                                next_frame,
                                item,
                                eligible,
                            )
                            .await?;
                    }
                    tokio::task::consume_budget().await;
                    continue;
                }
                // On real Gemini Live, always transmit the post-action screenshot BEFORE
                // sending toolResponse so the model sees the updated UI after clicking!
                if real_gemini && !session.deferred_tools.is_empty() {
                    if ready_frame.is_none() && session.encoding.is_empty() && session.latest.is_some() {
                        session.admit_latest();
                    }
                    if !session.encoding.is_empty()
                        && let Some(frame) = session.encoding.next().await
                    {
                        ready_frame = Some(frame);
                    }
                    if let Some((id, revision, result)) = ready_frame.take() {
                        let data = result?;
                        send(
                            &mut socket,
                            json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                        )
                        .await?;
                        next_frame = Instant::now() + Duration::from_millis(400);
                        session.scene.observation_id = Some(id);
                        session.scene.revision = revision;
                        session.awaiting_turn = true;
                    }
                }
                while let Some((command_id, result)) = session.deferred_tools.pop_front() {
                    session
                        .send_input(&mut socket, &destination, BrainInput::ToolResult { command_id, result })
                        .await?;
                }
                if let Some((id, revision, result)) = ready_frame.take() {
                    let data = result?;
                    send(
                        &mut socket,
                        json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                    )
                    .await?;
                    next_frame = Instant::now() + Duration::from_secs(1);
                    session.scene.observation_id = Some(id);
                    session.scene.revision = revision;
                    session.awaiting_turn = true;
                }
                break;
            }

            if let Some(pending) = session.pending_agent.take()
                && let Destination::Brain(events) = &destination
            {
                session.task_seq += 1;
                let outcome = agent_bridge::execute_agent_task(
                    ctx.clone(),
                    session.task_seq,
                    pending.call_id.clone(),
                    pending.agent.clone(),
                    pending.prompt,
                    pending.mode,
                    pending.cwd,
                    &mut input,
                    &mut open,
                    &mut socket,
                    events,
                    &self.pool,
                    &mut session.resumption_handle,
                )
                .await?;
                match outcome {
                    skydive::TaskOutcome::Cancelled => {
                        if !open || ctx.cancellation_token.is_cancelled() {
                            return Ok(());
                        }
                    }
                    skydive::TaskOutcome::Completed {
                        report,
                        socket_closed,
                        ..
                    } => {
                        let sent_existing = if socket_closed {
                            false
                        } else {
                            send(
                                &mut socket,
                                json!({"toolResponse":{"functionResponses":[{
                                    "id": pending.call_id,
                                    "name": pending.tool_name,
                                    "response": {
                                        "result": {
                                            "status": "completed",
                                            "answer": report,
                                        }
                                    }
                                }]}}),
                            )
                            .await
                            .is_ok()
                        };
                        if !sent_existing {
                            socket = self
                                .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                                .await?;
                            let prompt = format!(
                                "Der lokale Agent ({}) ist fertig. Ergebnis: {report}. Fasse das Ergebnis dem Nutzer jetzt direkt, klar und natürlich per Sprache zusammen, ohne weitere Tools aufzurufen.",
                                pending.agent
                            );
                            send(&mut socket, json!({"realtimeInput":{"text":prompt}})).await?;
                        }
                        session.awaiting_turn = true;
                    }
                }
                continue;
            }

            if let Some((live_call_id, goal)) = session.pending_skydive.take()
                && let Some(executor) = &self.executor
                && let Destination::Brain(events) = &destination
            {
                session.task_seq += 1;
                let outcome = skydive::execute_task(
                    executor.clone(),
                    ctx.clone(),
                    session.task_seq,
                    live_call_id.clone(),
                    goal,
                    &mut input,
                    &mut open,
                    &mut socket,
                    events,
                    &mut session.seq,
                    &mut session.last_observation,
                    &self.pool,
                    &mut session.resumption_handle,
                )
                .await?;
                match outcome {
                    skydive::TaskOutcome::Cancelled => {
                        if !open || ctx.cancellation_token.is_cancelled() {
                            return Ok(());
                        }
                    }
                    skydive::TaskOutcome::Completed {
                        report,
                        steps,
                        socket_closed,
                    } => {
                        let active_window = session
                            .last_observation
                            .as_ref()
                            .and_then(|(o, _)| o.active_window.as_ref())
                            .map(|w| w.title.clone());
                        let sent_existing = if socket_closed {
                            false
                        } else {
                            let video_ok = if let Some((obs, rev)) = session.last_observation.clone() {
                                let data = media::jpeg(obs.frame, 1280).await?;
                                match send(
                                    &mut socket,
                                    json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                                )
                                .await
                                {
                                    Ok(()) => {
                                        next_frame = Instant::now() + Duration::from_millis(400);
                                        session.scene.observation_id = Some(obs.observation_id);
                                        session.scene.revision = rev;
                                        true
                                    }
                                    Err(_) => false,
                                }
                            } else {
                                true
                            };
                            video_ok
                                && send(
                                    &mut socket,
                                    json!({"toolResponse":{"functionResponses":[{
                                        "id": live_call_id,
                                        "name": "desktop_task",
                                        "response": {
                                            "result": {
                                                "status": "completed",
                                                "steps_executed": steps,
                                                "active_window": active_window,
                                                "report": report,
                                            }
                                        }
                                    }]}}),
                                )
                                .await
                                .is_ok()
                        };
                        if !sent_existing {
                            socket = self
                                .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                                .await?;
                            if let Some((obs, rev)) = session.last_observation.clone() {
                                let data = media::jpeg(obs.frame, 1280).await?;
                                send(
                                    &mut socket,
                                    json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                                )
                                .await?;
                                session.scene.observation_id = Some(obs.observation_id);
                                session.scene.revision = rev;
                            }
                            let prompt = format!(
                                "Die Desktop-Aufgabe ist abgeschlossen ({steps} Schritte). Ergebnis des Desktop-Agenten: {report}. Fasse das Ergebnis dem Nutzer jetzt kurz, klar und natürlich per Sprache auf Deutsch zusammen, ohne weitere Tools aufzurufen."
                            );
                            send(&mut socket, json!({"realtimeInput":{"text":prompt}})).await?;
                        }
                        session.awaiting_turn = true;
                    }
                }
                continue;
            }
            if open
                && session.encoding.is_empty()
                && ready_frame.is_none()
                && Instant::now() >= next_frame
                && session.latest.is_some()
            {
                session
                    .drain_and_admit(&mut input, &mut socket, &destination, &mut open, next_frame, false)
                    .await?;
            }
            // An audio end can trigger the model's final reply. Let an admitted
            // screenshot or deferred tool response finish first, without
            // blocking reads or earlier PCM.
            if !open
                && session.encoding.is_empty()
                && ready_frame.is_none()
                && session.deferred_tools.is_empty()
            {
                if session.audio {
                    send(
                        &mut socket,
                        json!({"realtimeInput":{"audioStreamEnd":true}}),
                    )
                    .await?;
                    session.audio = false;
                }
                if !session.awaiting_turn {
                    let _ = socket.close(None).await;
                    return Ok(());
                }
            }
            tokio::task::consume_budget().await;
            tokio::select! {
                Some(frame) = session.encoding.next(), if !session.encoding.is_empty() => {
                    ready_frame = Some(frame);
                }
                incoming = receive(&mut socket) => {
                    match session.handle_incoming(&ctx, &destination, &mut socket, incoming?).await? {
                        None => {
                            if real_gemini {
                                crate::session_log::record(
                                    "gemini_live_ws_eof",
                                    json!({ "audio_out_samples": session.audio_out_samples }),
                                );
                            }
                            return Ok(());
                        }
                        Some(true) => ready_frame = None,
                        Some(false) => {}
                    }
                }
                item = input.next(), if open => {
                    let eligible = ready_frame.is_none() && Instant::now() >= next_frame;
                    session
                        .handle_input(
                            &mut input,
                            &mut socket,
                            &destination,
                            &mut open,
                            next_frame,
                            item,
                            eligible,
                        )
                        .await?;
                }
                _ = tokio::time::sleep_until(next_frame),
                    if open && session.encoding.is_empty() && ready_frame.is_none() && session.latest.is_some() => {}
            }
        }
    }
}

impl Brain for Live {
    fn open(&self, ctx: Ctx, input: Input<BrainInput>) -> Output<BrainEvent> {
        let client = self.clone();
        output(ctx.clone(), move |events| async move {
            client.run(ctx, input, Destination::Brain(events)).await
        })
    }
}

impl Speech for Live {
    fn open(&self, ctx: Ctx, input: Input<Pcm>) -> Output<SpeechEvent> {
        let client = self.clone();
        output(ctx.clone(), move |events| async move {
            client
                .run(
                    ctx,
                    input.map(BrainInput::Audio).boxed(),
                    Destination::Speech(events),
                )
                .await
        })
    }
}

fn detect_open_speakers_output() -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        use cpal::traits::{DeviceTrait, HostTrait};
        if let Some(name) = cpal::default_host()
            .default_output_device()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()))
        {
            let lower = name.to_ascii_lowercase();
            let is_headset = [
                "headphone",
                "headset",
                "kopfhörer",
                "kopfhoerer",
                "airpods",
                "earbud",
                "buds",
                "hands-free",
                "earphone",
                "wh-1000",
                "qc",
            ]
            .iter()
            .any(|kw| lower.contains(kw));
            if is_headset {
                return false;
            }
            let is_speaker = [
                "speaker",
                "lautsprecher",
                "realtek",
                "display audio",
                "hdmi",
                "monitor",
                "macbook",
            ]
            .iter()
            .any(|kw| lower.contains(kw));
            return is_speaker;
        }
    }
    false
}

fn decode_audio(data: &Value) -> Result<Pcm, ModelError> {
    let mime = data["mimeType"].as_str().ok_or_else(invalid_response)?;
    if !matches!(
        mime,
        "audio/pcm;rate=24000" | "audio/pcm; rate=24000" | "audio/pcm"
    ) {
        return Err(ModelError::Protocol("Expected 24 kHz PCM audio".into()));
    }
    let bytes = STANDARD
        .decode(data["data"].as_str().ok_or_else(invalid_response)?)
        .map_err(|_| invalid_response())?;
    if !bytes.len().is_multiple_of(2) {
        return Err(invalid_response());
    }
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|s| i16::from_le_bytes(*s))
        .collect())
}

struct PendingAgentCall {
    call_id: String,
    tool_name: String,
    agent: String,
    prompt: String,
    mode: String,
    cwd: Option<String>,
}

#[derive(Default)]
struct Session {
    real_gemini: bool,
    headset_barge_in: bool,
    skydive_enabled: bool,
    pool: Arc<LivePool>,
    resumption_handle: Option<String>,
    audio: bool,
    voiced_packets: usize,
    quiet_packets: usize,
    noise_floor_rms: f64,
    utterance_ended: bool,
    audio_out_samples: usize,
    output_transcript: String,
    encoding: FuturesUnordered<BoxFuture<'static, EncodedFrame>>,
    awaiting_turn: bool,
    latest: Option<(crate::desktop::Observation, u64)>,
    last_observation: Option<(crate::desktop::Observation, u64)>,
    pending_skydive: Option<(String, String)>,
    pending_agent: Option<PendingAgentCall>,
    task_seq: u64,
    deferred_tools: VecDeque<(String, ResultMsg)>,
    scene: tools::Scene,
    seq: u64,
    pending: HashMap<String, (String, tools::Scene)>,
    malformed_calls: usize,
    interrupted: bool,
    echo: EchoGate,
    speaking: bool,
    transcript: String,
}

impl Session {
    fn admit_latest(&mut self) {
        if let Some((observation, revision)) = self.latest.take() {
            let limit = if self.real_gemini { 1280 } else { 1024 };
            self.encoding.push(
                async move {
                    (
                        observation.observation_id,
                        revision,
                        media::jpeg(observation.frame, limit).await,
                    )
                }
                .boxed(),
            );
        }
    }

    async fn drain_and_admit(
        &mut self,
        input: &mut Input<BrainInput>,
        socket: &mut Socket,
        destination: &Destination,
        open: &mut bool,
        next_frame: Instant,
        initial_fresh: bool,
    ) -> Result<(), ModelError> {
        // The timer and queued input can become ready together. Preserve
        // FIFO order across audio and text while refreshing video and deferring
        // tool results until readable server cancellations have settled.
        let mut fresh = initial_fresh;
        loop {
            let mut drained = false;
            for _ in 0..MAX_COALESCED_OBSERVATIONS {
                match tokio::task::unconstrained(input.next()).now_or_never() {
                    None => {
                        drained = true;
                        break;
                    }
                    Some(None) => {
                        *open = false;
                        if !fresh {
                            self.latest = None;
                        }
                        drained = true;
                        break;
                    }
                    Some(Some(BrainInput::Observation {
                        observation,
                        scene_revision,
                    })) => {
                        fresh |= observation.captured_at >= next_frame;
                        self.last_observation = Some((observation.clone(), scene_revision));
                        self.latest = Some((observation, scene_revision));
                    }
                    Some(Some(BrainInput::ToolResult { command_id, result })) => {
                        self.deferred_tools.push_back((command_id, result));
                    }
                    Some(Some(other)) => self.send_input(socket, destination, other).await?,
                }
            }
            if drained {
                self.admit_latest();
                return Ok(());
            }
            tokio::task::consume_budget().await;
        }
    }

    async fn handle_input(
        &mut self,
        input: &mut Input<BrainInput>,
        socket: &mut Socket,
        destination: &Destination,
        open: &mut bool,
        next_frame: Instant,
        item: Option<BrainInput>,
        eligible: bool,
    ) -> Result<(), ModelError> {
        match item {
            Some(BrainInput::Observation {
                observation,
                scene_revision,
            }) => {
                let had_cached = self.latest.is_some();
                let fresh = observation.captured_at >= next_frame;
                self.last_observation = Some((observation.clone(), scene_revision));
                self.latest = Some((observation, scene_revision));
                if eligible && self.encoding.is_empty() {
                    if had_cached {
                        self.drain_and_admit(input, socket, destination, open, next_frame, fresh)
                            .await?;
                    } else {
                        self.admit_latest();
                    }
                }
            }
            Some(BrainInput::ToolResult { command_id, result }) => {
                self.deferred_tools.push_back((command_id, result));
            }
            Some(other) => self.send_input(socket, destination, other).await?,
            None => {
                self.latest = None;
                *open = false;
            }
        }
        Ok(())
    }

    async fn send_input(
        &mut self,
        socket: &mut Socket,
        destination: &Destination,
        item: BrainInput,
    ) -> Result<(), ModelError> {
        let value = match item {
            BrainInput::Observation { .. } => unreachable!("observations use the video encoder"),
            BrainInput::Text(text) => {
                self.utterance_ended = false;
                json!({"realtimeInput":{"text":text}})
            }
            BrainInput::Audio(pcm) => {
                if pcm.is_empty() {
                    return Ok(());
                }
                if self.real_gemini {
                    // Instant adaptive barge-in ONLY while Gemini is actively speaking!
                    if self.echo.is_playing() {
                        if self.headset_barge_in
                            && let Some(trigger) =
                                self.echo.detect_barge_in(&pcm, self.noise_floor_rms)
                        {
                            // Immediately flush local playback so Gemini stops mid-sentence.
                            self.utterance_ended = false;
                            self.voiced_packets = 4;
                            self.quiet_packets = 0;
                            self.audio_out_samples = 0;
                            self.output_transcript.clear();
                            self.pending.clear();
                            self.deferred_tools.clear();
                            self.last_observation = None;
                            self.scene = tools::Scene::default();
                            self.interrupted = true;
                            crate::session_log::record(
                                "gemini_live_barge_in",
                                json!({
                                    "noise_floor_rms": self.noise_floor_rms,
                                    "mic_rms": trigger.mic_rms,
                                    "speaker_rms": trigger.speaker_rms,
                                    "echo_gain": trigger.echo_gain,
                                    "echo_peak_rms": trigger.echo_peak_rms,
                                    "threshold": trigger.threshold,
                                    "open_speakers": trigger.open_speakers,
                                    "echo_rms_ema": self.echo.echo_rms_ema(),
                                    "pre_roll_chunks": trigger.pre_roll.len(),
                                }),
                            );
                            if let Destination::Brain(events) = destination {
                                events.emit(BrainEvent::Interrupted).await?;
                            }
                            // Forward pre-roll chunks (including current chunk) so the first syllable
                            // ("Stopp!", "Warte!") reaches Gemini Live intact and interrupts its turn.
                            for chunk in trigger.pre_roll {
                                self.audio = true;
                                let bytes: Vec<_> =
                                    chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                                send(
                                    socket,
                                    json!({"realtimeInput":{"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(bytes)}}}),
                                )
                                .await?;
                            }
                            self.awaiting_turn = true;
                            return Ok(());
                        }
                        return Ok(());
                    }
                    // If the user merely paused mid-sentence (utterance_ended == true) and
                    // continues speaking BEFORE Gemini starts talking, resume streaming seamlessly
                    // WITHOUT emitting BrainEvent::Interrupted (which would bump scene_revision!).
                    if self.utterance_ended {
                        let voice_thresh = (self.noise_floor_rms * 2.5).max(260.0);
                        let resumed = pcm.chunks(320).any(|sub| {
                            let rms = (sub.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
                                / sub.len().max(1) as f64)
                                .sqrt();
                            rms >= voice_thresh
                        });
                        if resumed {
                            self.utterance_ended = false;
                            self.quiet_packets = 0;
                        } else {
                            return Ok(());
                        }
                    }
                    for sub in pcm.chunks(320) {
                        let rms = (sub.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
                            / sub.len().max(1) as f64)
                            .sqrt();
                        if self.noise_floor_rms == 0.0 {
                            self.noise_floor_rms = rms.clamp(80.0, 450.0);
                        }
                        let voice_thresh = (self.noise_floor_rms * 2.1).max(200.0);
                        if rms >= voice_thresh {
                            self.voiced_packets += 1;
                            self.quiet_packets = 0;
                        } else {
                            self.noise_floor_rms =
                                (0.94 * self.noise_floor_rms + 0.06 * rms).clamp(60.0, 500.0);
                            if self.voiced_packets > 0 {
                                self.quiet_packets += 1;
                            }
                        }
                    }
                    // After >= 100ms of speech (5 * 20ms windows) followed by ~400ms of silence
                    // (20 * 20ms windows), flush end-of-utterance so natural mid-sentence clause
                    // pauses (~200-350ms) never chop German sentences in half!
                    if self.voiced_packets >= 5 && self.quiet_packets >= 20 {
                        self.utterance_ended = true;
                        self.audio = false;
                        crate::session_log::record(
                            "gemini_live_audio_stream_end",
                            json!({
                                "voiced_20ms_windows": self.voiced_packets,
                                "quiet_20ms_windows": self.quiet_packets,
                                "noise_floor_rms": self.noise_floor_rms,
                            }),
                        );
                        send(socket, json!({"realtimeInput":{"audioStreamEnd":true}})).await?;
                        self.awaiting_turn = true;
                        return Ok(());
                    }
                } else if !self.echo.microphone(&pcm) {
                    return Ok(());
                }
                self.audio = true;
                let bytes: Vec<_> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                json!({"realtimeInput":{"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(bytes)}}})
            }
            BrainInput::ToolResult { command_id, result } => {
                // A cancellation can cross a queued local result.
                let Some((name, _)) = self.pending.remove(&command_id) else {
                    return Ok(());
                };
                json!({"toolResponse":{"functionResponses":[{
                    "id":command_id,"name":name,"response":{"result":media::tool_result(result)}
                }]}})
            }
        };
        send(socket, value).await?;
        self.awaiting_turn = true;
        Ok(())
    }

    async fn handle_incoming(
        &mut self,
        ctx: &Ctx,
        destination: &Destination,
        socket: &mut Socket,
        incoming: Option<Value>,
    ) -> Result<Option<bool>, ModelError> {
        let Some(value) = incoming else {
            return Ok(None);
        };
        if let Some(h) = value["sessionResumptionUpdate"]["newHandle"].as_str()
            && value["sessionResumptionUpdate"]["resumable"] == true
            && !h.is_empty()
        {
            self.resumption_handle = Some(h.to_owned());
            if self.real_gemini {
                self.pool
                    .handles
                    .lock()
                    .await
                    .insert(ctx.session_id.clone(), h.to_owned());
            }
        }
        if let (Destination::Brain(events), Some(call)) = (destination, value.get("toolCall")) {
            self.interrupted = false;
            self.awaiting_turn = true;
            if self.tool_calls(ctx, events, socket, call).await? {
                // Side-conversation absorbed via stay_silent: end this turn cleanly with
                // ZERO audio and ZERO scheduling:"SILENT" 1008 risk!
                return Ok(None);
            }
            return Ok(Some(false));
        }
        let invalidated = self.receive(ctx, destination, &value).await?;
        if invalidated {
            self.encoding.clear();
            self.latest = None;
            self.last_observation = None;
            self.scene = tools::Scene::default();
        }
        if value["serverContent"]["turnComplete"] == true
            && (!self.real_gemini
                || (self.pending.is_empty()
                    && self.deferred_tools.is_empty()
                    && self.pending_skydive.is_none()
                    && self.pending_agent.is_none()))
        {
            self.awaiting_turn = false;
        }
        Ok(Some(invalidated))
    }

    async fn tool_calls(
        &mut self,
        ctx: &Ctx,
        events: &Events<BrainEvent>,
        socket: &mut Socket,
        call: &Value,
    ) -> Result<bool, ModelError> {
        let calls = call["functionCalls"]
            .as_array()
            .filter(|calls| !calls.is_empty())
            .ok_or_else(|| {
                ModelError::Protocol("Expected a nonempty functionCalls array".into())
            })?;
        // OpenAI-style side-conversation filter: stay_silent absorbs non-addressed speech
        // completely silently — close this turn cleanly with 0 audio and NEVER send
        // `scheduling: "SILENT"` on a blocking tool (which triggers WebSocket 1008).
        if self.skydive_enabled
            && calls.iter().all(|c| c["name"].as_str() == Some("stay_silent"))
        {
            let mut reason = "side_conversation".to_owned();
            for c in calls {
                if let Some(r) = c
                    .get("args")
                    .and_then(|a| a.get("reason"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    reason = r.to_owned();
                }
            }
            crate::session_log::record(
                "gemini_live_stayed_silent",
                json!({ "reason": reason }),
            );
            // Reset local turn state, close WebSocket gracefully, and emit Finished with 0 audio.
            self.utterance_ended = false;
            self.voiced_packets = 0;
            self.quiet_packets = 0;
            self.audio = false;
            self.awaiting_turn = false;
            self.audio_out_samples = 0;
            self.output_transcript.clear();
            let _ = socket.close(None).await;
            events.emit(BrainEvent::Finished).await?;
            return Ok(true);
        }
        if self.skydive_enabled
            && calls.iter().any(|c| {
                matches!(
                    c["name"].as_str(),
                    Some("desktop_task" | "run_agent" | "ask_antigravity")
                )
            })
        {
            let mut goals = Vec::new();
            let mut primary_desktop_id = None;
            let mut primary_agent: Option<PendingAgentCall> = None;
            let mut extra_responses = Vec::new();
            for c in calls {
                let id = c["id"].as_str().unwrap_or_default();
                let name = c["name"].as_str().unwrap_or_default();
                if id.trim().is_empty() || name.trim().is_empty() {
                    return Err(ModelError::Protocol(
                        "Live tool call requires a nonempty string id and name".into(),
                    ));
                }
                if matches!(name, "run_agent" | "ask_antigravity") {
                    let args = c.get("args");
                    let prompt = args
                        .and_then(|a| a.get("prompt").or_else(|| a.get("query")))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let agent = args
                        .and_then(|a| a.get("agent"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if name == "ask_antigravity" {
                            "antigravity"
                        } else {
                            "auto"
                        });
                    let mode = args
                        .and_then(|a| a.get("mode"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("deep");
                    let cwd = args
                        .and_then(|a| a.get("cwd"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    if let Some(prompt) = prompt {
                        if primary_agent.is_none() && primary_desktop_id.is_none() {
                            primary_agent = Some(PendingAgentCall {
                                call_id: id.to_owned(),
                                tool_name: name.to_owned(),
                                agent: agent.to_owned(),
                                prompt: prompt.to_owned(),
                                mode: mode.to_owned(),
                                cwd,
                            });
                        } else {
                            extra_responses.push(json!({
                                "id": id,
                                "name": name,
                                "response": { "result": { "status": "queued_after_primary" } }
                            }));
                        }
                    } else {
                        extra_responses.push(json!({
                            "id": id,
                            "name": name,
                            "response": { "error": "run_agent requires a nonempty string 'prompt'" }
                        }));
                    }
                } else if name == "desktop_task" {
                    let g = c
                        .get("args")
                        .and_then(|a| a.get("goal"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    if let Some(g) = g {
                        if primary_agent.is_some() {
                            extra_responses.push(json!({
                                "id": id,
                                "name": name,
                                "response": { "result": { "status": "skipped_during_agent_task" } }
                            }));
                        } else {
                            goals.push(g.to_owned());
                            if primary_desktop_id.is_none() {
                                primary_desktop_id = Some(id.to_owned());
                            } else {
                                extra_responses.push(json!({
                                    "id": id,
                                    "name": name,
                                    "response": { "result": { "status": "merged_into_primary_task" } }
                                }));
                            }
                        }
                    } else {
                        extra_responses.push(json!({
                            "id": id,
                            "name": name,
                            "response": { "error": "desktop_task requires a nonempty string 'goal'" }
                        }));
                    }
                } else {
                    extra_responses.push(json!({
                        "id": id,
                        "name": name,
                        "response": { "result": { "status": "skipped_during_primary_tool" } }
                    }));
                }
            }
            if !extra_responses.is_empty() {
                send(
                    socket,
                    json!({"toolResponse":{"functionResponses": extra_responses}}),
                )
                .await?;
            }
            if let Some(pending) = primary_agent {
                crate::session_log::record(
                    "gemini_live_tool_call",
                    json!({
                        "id": pending.call_id,
                        "name": pending.tool_name,
                        "args": {
                            "agent": pending.agent,
                            "mode": pending.mode,
                            "prompt": pending.prompt,
                            "cwd": pending.cwd,
                        }
                    }),
                );
                self.pending_agent = Some(pending);
            } else if let Some(pid) = primary_desktop_id {
                let combined_goal = goals.join(" Danach: ");
                crate::session_log::record(
                    "gemini_live_tool_call",
                    json!({ "id": pid, "name": "desktop_task", "args": { "goal": combined_goal } }),
                );
                self.pending_skydive = Some((pid, combined_goal));
            }
            return Ok(false);
        }
        let mut ids = HashSet::new();
        let mut batch = Vec::with_capacity(calls.len());
        for call in calls {
            // Without an unambiguous id and name we cannot address a response.
            let id = call["id"].as_str().unwrap_or_default();
            let name = call["name"].as_str().unwrap_or_default();
            let malformed = |reason: &str| {
                let error = ModelError::Protocol(reason.into());
                tools::warn_rejected(name, &call["args"], &error);
                error
            };
            if id.trim().is_empty() || name.trim().is_empty() {
                return Err(malformed(
                    "Live tool call requires a nonempty string id and name",
                ));
            }
            if self.pending.contains_key(id) || !ids.insert(id) {
                return Err(malformed("Duplicate Live tool call id"));
            }
            let mut args = call.get("args").cloned().unwrap_or_else(|| json!({}));
            if self.real_gemini {
                tools::normalize_gemini_call(name, &mut args);
                crate::session_log::record(
                    "gemini_live_tool_call",
                    json!({ "id": id, "name": name, "args": args }),
                );
            }
            batch.push((id, name, tools::update(name, args)));
        }

        // Validate the entire batch before publishing actions, reserving ids or
        // advancing the scene sequence. A retry must not repeat partial work.
        let failures = batch
            .iter()
            .filter(|(_, _, update)| update.is_err())
            .count();
        if failures > 0 {
            self.malformed_calls += failures;
            let responses: Vec<_> = batch
                .into_iter()
                .map(|(id, name, update)| {
                    let reason = match update {
                        Err(error) => error.to_string(),
                        Ok(_) => {
                            "Skipped due to another invalid call. Retry the corrected batch.".into()
                        }
                    };
                    json!({"id":id,"name":name,"response":{"error":reason}})
                })
                .collect();
            send(
                socket,
                json!({"toolResponse":{"functionResponses":responses}}),
            )
            .await?;
            if self.malformed_calls >= MALFORMED_CALL_LIMIT {
                return Err(ModelError::Protocol(format!(
                    "{} consecutive malformed desktop tool calls",
                    self.malformed_calls
                )));
            }
            return Ok(false);
        }

        self.malformed_calls = 0;
        for (id, name, update) in batch {
            self.pending.insert(id.into(), (name.into(), self.scene));
            events
                .emit(self.scene.event(ctx, &mut self.seq, id.into(), update?))
                .await?;
        }
        Ok(false)
    }

    // A reply can start playing well before turnComplete. Commit the previous
    // utterance before playback so a genuine interruption starts a fresh one.
    async fn finish_utterance(&mut self, events: &Events<SpeechEvent>) -> Result<(), ModelError> {
        if self.speaking {
            if !self.transcript.is_empty() {
                events
                    .emit(SpeechEvent::Final(std::mem::take(&mut self.transcript)))
                    .await?;
            }
            self.speaking = false;
            events.emit(SpeechEvent::SpeechEnded).await?;
        }
        Ok(())
    }

    async fn receive(
        &mut self,
        ctx: &Ctx,
        destination: &Destination,
        value: &Value,
    ) -> Result<bool, ModelError> {
        let mut invalidated = false;
        let content = &value["serverContent"];
        if content.get("modelTurn").is_some() || content.get("outputTranscription").is_some() {
            self.interrupted = false;
        }
        if let Some(parts) = content["modelTurn"]["parts"].as_array() {
            for part in parts {
                if let Some(data) = part.get("inlineData") {
                    let pcm = decode_audio(data)?;
                    let first_audio = self.audio_out_samples == 0 && !pcm.is_empty();
                    self.audio_out_samples += pcm.len();
                    self.echo.speaker(&pcm);
                    if first_audio && self.real_gemini && matches!(destination, Destination::Brain(_)) {
                        crate::session_log::record("gemini_live_speaking", json!({}));
                    }
                    match destination {
                        Destination::Brain(events) => events.emit(BrainEvent::Audio(pcm)).await?,
                        Destination::Speech(events) => {
                            self.finish_utterance(events).await?;
                            events.emit(SpeechEvent::Audio(pcm)).await?;
                        }
                    }
                }
                if let Some(text) = part["text"].as_str()
                    && let Destination::Brain(events) = destination
                {
                    events.emit(BrainEvent::TextDelta(text.into())).await?;
                }
            }
        }
        if self.headset_barge_in && (self.real_gemini || self.echo.allows_activity()) {
            let interrupted = content["interrupted"] == true;
            if interrupted {
                self.echo.interrupted();
                self.utterance_ended = false;
                if let Destination::Brain(events) = destination {
                    self.interrupted = true;
                    self.pending.clear();
                    self.deferred_tools.clear();
                    invalidated = true;
                    events.emit(BrainEvent::Interrupted).await?;
                }
            }
            if let Destination::Speech(events) = destination {
                let text = content["inputTranscription"]["text"]
                    .as_str()
                    .unwrap_or_default();
                if !self.speaking && (interrupted || !text.trim().is_empty()) {
                    self.speaking = true;
                    events.emit(SpeechEvent::BargeIn).await?;
                }
                if self.speaking && !text.is_empty() {
                    self.transcript.push_str(text);
                    events
                        .emit(SpeechEvent::Partial(self.transcript.clone()))
                        .await?;
                }
            }
        }
        if let Destination::Speech(events) = destination
            && content["turnComplete"] == true
        {
            self.finish_utterance(events).await?;
        }
        if let Destination::Brain(events) = destination {
            if self.real_gemini
                && let Some(in_txt) = content["inputTranscription"]["text"].as_str()
                && !in_txt.trim().is_empty()
            {
                crate::session_log::record("gemini_live_user_heard", json!({ "text": in_txt }));
            }
            if let Some(text) = content["outputTranscription"]["text"].as_str() {
                if self.real_gemini {
                    self.output_transcript.push_str(text);
                }
                events.emit(BrainEvent::TextDelta(text.into())).await?;
            }
            if let Some(ids) = value["toolCallCancellation"]["ids"].as_array() {
                for id in ids {
                    let id = id.as_str().ok_or_else(invalid_response)?;
                    self.deferred_tools.retain(|(cid, _)| cid != id);
                    if let Some((_, original)) = self.pending.remove(id) {
                        invalidated = true;
                        let update = Update::Cancelled(Update::LIVE_TOOL_CANCELLED.into());
                        events
                            .emit(original.event(ctx, &mut self.seq, id.into(), update))
                            .await?;
                    }
                }
            }
            // An interrupted turn still gets a turnComplete. Its replacement
            // has already started sending PCM on this socket.
            if content["turnComplete"] == true
                && !std::mem::take(&mut self.interrupted)
                && (!self.real_gemini
                    || (self.pending.is_empty()
                        && self.deferred_tools.is_empty()
                        && self.pending_skydive.is_none()
                        && self.pending_agent.is_none()))
            {
                if self.real_gemini {
                    crate::session_log::record(
                        "gemini_live_turn_complete",
                        json!({
                            "session_id": ctx.session_id,
                            "audio_out_samples": self.audio_out_samples,
                            "audio_out_ms": (self.audio_out_samples as u64 * 1000) / 24_000,
                            "has_resumption_handle": self.resumption_handle.is_some(),
                            "spoken_reply": std::mem::take(&mut self.output_transcript),
                        }),
                    );
                    self.audio_out_samples = 0;
                    self.utterance_ended = false;
                    self.voiced_packets = 0;
                    self.quiet_packets = 0;
                }
                events.emit(BrainEvent::Finished).await?;
            }
        }
        Ok(invalidated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(mime: &str, bytes: &[u8]) -> Value {
        json!({ "mimeType": mime, "data": STANDARD.encode(bytes) })
    }

    #[test]
    fn audio_is_little_endian_16_bit_samples_in_order() {
        let bytes = [0x01, 0x00, 0xff, 0xff, 0x00, 0x80, 0xff, 0x7f];
        for mime in ["audio/pcm;rate=24000", "audio/pcm"] {
            let samples = decode_audio(&pcm(mime, &bytes)).unwrap();
            assert_eq!(samples, [1, -1, i16::MIN, i16::MAX]);
        }
        assert!(decode_audio(&pcm("audio/pcm", &[])).unwrap().is_empty());
    }

    #[test]
    fn a_half_sample_is_rejected_instead_of_silently_dropped() {
        for len in [1, 3, 101] {
            assert!(
                decode_audio(&pcm("audio/pcm", &vec![0; len])).is_err(),
                "{len}"
            );
        }
    }

    #[test]
    fn other_formats_and_malformed_events_are_protocol_errors() {
        let bad = [
            pcm("audio/pcm;rate=16000", &[0, 0]),
            json!({ "data": "AAA=" }),
            json!({ "mimeType": "audio/pcm" }),
            json!({ "mimeType": "audio/pcm", "data": "not base64!" }),
        ];
        for data in bad {
            assert!(
                matches!(decode_audio(&data), Err(ModelError::Protocol(_))),
                "{data}"
            );
        }
    }
}
