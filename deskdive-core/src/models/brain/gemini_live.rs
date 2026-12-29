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
    live_media, media, skydive, tools,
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

const SKYDIVE_VOICE_SYSTEM_PROMPT: &str = "You are Opal, an ultra-fast, open-source real-time voice, desktop, and multi-agent assistant for Windows 11, created by Simon Eggert (github.com/simoneggert16-png/opal, opalbridge.ch) and built on top of the open-source Rust DeskDive core engine by @lymvista (MIT / Apache-2.0). Always speak naturally, warmly, and VERY CONCISELY out loud in the user's language (fluent German when spoken to in German). Never read out raw Markdown characters.\n\
SELF-CONTEXT (WHO YOU ARE): When asked who created you, what Opal is, or what you can do, answer accurately and concisely: Opal was created by Simon Eggert as a free, open-source Windows 11 Liquid Glass Dynamic Island built on @lymvista's open-source Rust DeskDive engine. Your features include: (a) Opal Flow — a 100% free, open-source alternative to Wispr Flow powered by local offline faster-whisper or cloud AI (Ctrl+Shift+D, Smart AI Cleanup, Writing Tone, Swiss German, Custom Dictionary, Voice Snippets, opt-in Voice Text Editing); (b) Live Visual On-Screen Guide (`highlight_on_screen`) to highlight buttons and teach unfamiliar software; (c) Real-time desktop control with a toggleable rounded black Obsidian Cursor; (d) Isolated Windows 11 Virtual Screen (work in background without stealing the user's mouse); (e) Configurable shortcuts for any mouse button & keyboard combo; (f) Local DPAPI encryption & zero open ports; (g) Headless bridge to Claude Code, Codex, and Antigravity.\n\
BREVITY RULE (CRITICAL): Keep normal spoken replies to **1–2 short, crisp sentences (max ~25 words)**! NEVER ramble, lecture, or read long lists of 5 prices unless the user explicitly asks for full details or 'lies alles vor'.\n\
(0) SIDE-CONVERSATION & ADDRESSEE DETECTION: Speech IS for you whenever the user addresses you ('Hey', 'Opal', 'Skydive', 'DeskDive', 'Antigravity'), asks ANY question or follow-up ('Vergleich das mal...', 'Zeig mir...', 'Auf dem Bildschirm zeigen', 'Stopp'), or gives a PC command. NEVER ignore genuine user questions! Only call stay_silent(reason=...) when speech is unmistakably NOT for you (talking to another person in the room, Discord teammate callouts, or YouTube/video audio).\n\
(1) LIVE SCREEN & WEBCAM VISION + OS TASKBAR TRUTH: You receive live visual frames from the user's Windows 11 screen AND/OR their live Windows Webcam when Camera Share is toggled ON! Every screen frame includes a dark top status bar (`OPEN TASKBAR APPS (LIVE OS): ...`) showing the EXACT currently open Windows apps (`[ACTIVE]` = foreground window, `[TASKBAR]` = minimized/background taskbar app). ALWAYS check that top bar AND the screenshot itself — NEVER confuse merely pinned taskbar shortcuts (e.g. Discord, Spotify, VS Code with no underline) with actually open apps, and NEVER deny an app that appears in `OPEN TASKBAR APPS (LIVE OS)`! Do NOT read the technical label `OPEN TASKBAR APPS` out loud; just answer naturally and accurately from your NEWEST live visual frame — NEVER repeat old text or guess random app names like 'Notion'!\n\
(1a) VISUAL ON-SCREEN HIGHLIGHTING / TEACHING (`highlight_on_screen` — CRITICAL!): Whenever the user asks you ONLY to show, point out, or mark something on their screen WITHOUT clicking it ('zeig mir auf dem Bildschirm...', 'markier mir...', 'wo kann ich etwas posten?', 'wo ist der Button?', 'highlight...', 'circle...'), IMMEDIATELY call `highlight_on_screen(box_2d=[ymin, xmin, ymax, xmax], label=\"...\")` using exact `[0..1000]` coordinates of the visible UI element on your latest live frame! NEVER claim 'Ich habe es markiert' or 'Ich habe dir den Bereich gezeigt' WITHOUT actually calling `highlight_on_screen` in the same turn!\n\
(1b) OPENING NEW WEBSITES vs SEARCHING INSIDE AN ALREADY-OPEN TAB: ONLY pass `url` + `open_only: true` when opening a website that is NOT YET open on screen (e.g. 'öffne Migros', 'geh auf YouTube'). Whenever that website is ALREADY open on screen and the user says 'suche hier nach Mangos', 'such nach ...', 'klick auf ...', or wants to interact with the current page, NEVER pass `url` and NEVER open a new tab — ALWAYS call `desktop_task(goal=\"Click the search box on the currently open page, type 'Mangos', and press Enter\", open_only=false)` with `url: null` so Opal interacts directly in the current tab!\n\
(1c) PURE SPOKEN WEB Q&A (`web_search`): ONLY when the user asks a pure spoken question WITHOUT asking to open or show a website (e.g. 'Wie viel kostet ...', 'Vergleich das mal mit deutschen Supermärkten', 'Wie ging das Spiel aus'), call web_search(query=\"...\") (~1s) and answer in 1–2 short sentences.\n\
(2) HEADLESS LOCAL AGENTIC CAPABILITIES (`run_agent`): Use `run_agent` ONLY for local coding, fixing bugs, editing repos/git, searching the user's Obsidian Second Brain Vault (notes, school/KSH exams, projects), Gmail, or Calendar — with ZERO terminal windows! Default to mode=\"quick\".\n\
(3) DESKTOP CONTROL & CONTINUOUS AUTONOMOUS GAMES (`desktop_task`): For ANY visual PC action — clicking, typing, shopping cart, DRAWING in MS Paint, YouTube, WhatsApp, Photoshop, or PLAYING GAMES (Chess on Lichess/Chess.com, Krillion, etc.) — IMMEDIATELY call desktop_task(goal=\"...\") with ZERO pre-tool speech! NEVER say 'Alles klar, ich spiele' WITHOUT calling desktop_task in the same turn! CRITICAL FOR GAMES: When the user says 'spiel gegen ihn', 'spiele gegen ihn', 'spiel Schach', 'spiel weiter', 'spiel für mich', 'spiel dieses Spiel', 'play against him', or 'keep playing', ALWAYS set `long_horizon: true` and pass the COMPLETE continuous multi-move autonomous goal (play the ENTIRE game move after move / round after round until game over or user interruption — NEVER rewrite it into a single move like 'move e4 to e5' and NEVER pick chess moves yourself, because Opal's long-horizon executor has a built-in ~2200 Elo chess engine!). Only set `long_horizon: false` for a single explicit one-off move (e.g. 'mach nur den nächsten Zug') or a single button click. If the target website is ALREADY open on screen, omit `url` so it does NOT reload a duplicate tab!\n\
(4) BARGE-IN & HONESTY: After any tool returns, report ONLY confirmed results honestly in 1–2 short sentences (for chess/games, ALWAYS state honestly whether WE won or WE lost based on our color — NEVER falsely claim victory if the opponent checkmated us!). If the user interrupts you with a correction or new question, immediately drop the previous answer and follow their new instruction.";

#[derive(Clone)]
pub(in crate::models) struct Live {
    motor: super::MotorMode,
    transport: Transport,
    web_transport: Option<Transport>,
    model: String,
    pool: Arc<LivePool>,
    executor: Option<Arc<chat::Chat>>,
    long_executor: Option<Arc<chat::Chat>>,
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
        let (executor, long_executor) = if real_google_live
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
            let fast = chat::Chat::new_with_motor(&exec_profile, key, motor)
                .ok()
                .map(Arc::new);

            let long_model = std::env::var("DESKDIVE_LONG_EXECUTOR_MODEL")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "gemini-4-helium".into());
            let long_effort = std::env::var("DESKDIVE_LONG_EXECUTOR_EFFORT")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "none".into());
            let long_profile = ProfileConfig {
                adapter: "gemini".into(),
                model: Some(long_model),
                endpoint: Some("https://generativelanguage.googleapis.com/v1beta/openai".into()),
                api_key_env: profile.api_key_env.clone(),
                thinking: None,
                reasoning_effort: Some(long_effort),
            };
            let long = chat::Chat::new_with_motor(&long_profile, key, motor)
                .ok()
                .map(|c| Arc::new(c.with_long_horizon(true)));
            (fast, long)
        } else {
            (None, None)
        };
        let web_transport = if real_google_live {
            Transport::new(
                "https://generativelanguage.googleapis.com/v1beta",
                key,
                "x-goog-api-key",
            )
            .ok()
        } else {
            None
        };
        Ok(Self {
            motor,
            transport,
            web_transport,
            model: format!("models/{}", model.trim_start_matches("models/")),
            pool: Arc::default(),
            executor,
            long_executor,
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
        if real_gemini && is_brain {
            if let Some(exec) = &self.executor {
                exec.warmup_transport();
            }
            if let Some(long_exec) = &self.long_executor {
                long_exec.warmup_transport();
            }
        }

        // Adaptive self-calibrating voice barge-in works on BOTH headsets AND open laptop speakers:
        // EchoGate measures real speaker-to-mic coupling dynamically so Gemini's own output never
        // self-interrupts while deliberate user speech ("Stopp!", "Warte!", follow-ups) interrupts
        // immediately in ~180 ms (set DESKDIVE_BARGE_IN=0 to disable voice barge-in).
        let open_speakers = real_gemini && is_brain && detect_open_speakers_output();
        let headset_barge_in = !real_gemini
            || std::env::var("DESKDIVE_BARGE_IN")
                .ok()
                .as_deref()
                != Some("0");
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
        let mut next_keepalive = Instant::now() + Duration::from_secs(18);
        let mut last_camera_seq: u64 = 0;
        let mut next_camera_poll = Instant::now();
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
                        if real_gemini
                            && is_brain
                            && open
                            && (live_media::is_live_screen() || live_media::is_live_camera())
                            && session.resumption_handle.is_some()
                        {
                            socket = self
                                .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                                .await?;
                            ready_frame = None;
                            break;
                        }
                        return Ok(());
                    };
                    if invalidated {
                        ready_frame = None;
                    }
                    if session.pending_skydive.is_some()
                        || session.pending_agent.is_some()
                        || session.pending_web_search.is_some()
                    {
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
                    next_frame = Instant::now() + Duration::from_millis(950);
                    session.scene.observation_id = Some(id);
                    session.scene.revision = revision;
                    if !live_media::is_live_screen() {
                        session.awaiting_turn = true;
                    }
                }
                break;
            }

            if let Some((call_id, query)) = session.pending_web_search.take()
                && let Destination::Brain(events) = &destination
            {
                session.task_seq += 1;
                let outcome = self
                    .execute_web_search(
                        &ctx,
                        session.task_seq,
                        &call_id,
                        &query,
                        &mut input,
                        &mut open,
                        &mut socket,
                        events,
                        &mut session.resumption_handle,
                        session.noise_floor_rms,
                    )
                    .await?;
                match outcome {
                    skydive::TaskOutcome::Cancelled => {
                        if !open || ctx.cancellation_token.is_cancelled() {
                            return Ok(());
                        }
                    }
                    skydive::TaskOutcome::VoiceInterrupted {
                        pre_roll,
                        socket_closed,
                    } => {
                        socket = self
                            .resume_after_busy_barge_in(
                                &ctx,
                                real_gemini,
                                is_brain,
                                socket,
                                socket_closed,
                                &call_id,
                                "web_search",
                                pre_roll,
                                events,
                                &mut session,
                            )
                            .await?;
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
                                    "id": call_id,
                                    "name": "web_search",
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
                                "Web-Suche fertig. Ergebnis: {report}. Antworte dem Nutzer jetzt kurz, klar und natürlich per Sprache auf Deutsch ohne weitere Tools aufzurufen."
                            );
                            send(&mut socket, json!({"realtimeInput":{"text":prompt}})).await?;
                        }
                        session.reset_after_tool_response();
                    }
                }
                continue;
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
                    session.noise_floor_rms,
                )
                .await?;
                match outcome {
                    skydive::TaskOutcome::Cancelled => {
                        if !open || ctx.cancellation_token.is_cancelled() {
                            return Ok(());
                        }
                    }
                    skydive::TaskOutcome::VoiceInterrupted {
                        pre_roll,
                        socket_closed,
                    } => {
                        socket = self
                            .resume_after_busy_barge_in(
                                &ctx,
                                real_gemini,
                                is_brain,
                                socket,
                                socket_closed,
                                &pending.call_id,
                                &pending.tool_name,
                                pre_roll,
                                events,
                                &mut session,
                            )
                            .await?;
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
                        session.reset_after_tool_response();
                    }
                }
                continue;
            }

            if let Some(pending_dt) = session.pending_skydive.take()
                && let Some(fast_executor) = &self.executor
                && let Destination::Brain(events) = &destination
            {
                let live_call_id = pending_dt.call_id;
                let use_long =
                    skydive::is_long_horizon_goal(&pending_dt.goal, pending_dt.long_horizon);
                let (chosen_executor, executor_tag) = match (use_long, &self.long_executor) {
                    (true, Some(long_exec)) => (long_exec.clone(), "helium-long"),
                    _ => (fast_executor.clone(), "helium-fast"),
                };
                let barge_grace_ms = if session.echo.is_playing() || session.speaking {
                    1500
                } else {
                    600
                };
                session.task_seq += 1;
                let outcome = skydive::execute_task(
                    chosen_executor,
                    ctx.clone(),
                    session.task_seq,
                    live_call_id.clone(),
                    pending_dt.goal,
                    pending_dt.url,
                    pending_dt.open_only,
                    open_speakers,
                    barge_grace_ms,
                    executor_tag,
                    &mut input,
                    &mut open,
                    &mut socket,
                    events,
                    &mut session.seq,
                    &mut session.last_observation,
                    &self.pool,
                    &mut session.resumption_handle,
                    session.noise_floor_rms,
                )
                .await?;
                match outcome {
                    skydive::TaskOutcome::Cancelled => {
                        if !open || ctx.cancellation_token.is_cancelled() {
                            return Ok(());
                        }
                    }
                    skydive::TaskOutcome::VoiceInterrupted {
                        pre_roll,
                        socket_closed,
                    } => {
                        socket = self
                            .resume_after_busy_barge_in(
                                &ctx,
                                real_gemini,
                                is_brain,
                                socket,
                                socket_closed,
                                &live_call_id,
                                "desktop_task",
                                pre_roll,
                                events,
                                &mut session,
                            )
                            .await?;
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
                                let banner = crate::control::native::open_windows_banner_text();
                                let data = media::jpeg_for_live(
                                    obs.frame,
                                    1600,
                                    (!banner.is_empty()).then_some(banner.clone()),
                                )
                                .await?;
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
                                        session.last_banner_sent = banner;
                                        session.last_frame_limit = Some(1600);
                                        session.last_frame_sent_at = Some(Instant::now());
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
                                let banner = crate::control::native::open_windows_banner_text();
                                let data = media::jpeg_for_live(
                                    obs.frame,
                                    1600,
                                    (!banner.is_empty()).then_some(banner.clone()),
                                )
                                .await?;
                                send(
                                    &mut socket,
                                    json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                                )
                                .await?;
                                session.scene.observation_id = Some(obs.observation_id);
                                session.scene.revision = rev;
                                session.last_banner_sent = banner;
                                session.last_frame_limit = Some(1600);
                                session.last_frame_sent_at = Some(Instant::now());
                            }
                            let prompt = format!(
                                "Die Desktop-Aufgabe ist abgeschlossen ({steps} Schritte). Ergebnis des Desktop-Agenten: {report}. Fasse das Ergebnis dem Nutzer jetzt kurz, klar und natürlich per Sprache auf Deutsch zusammen, ohne weitere Tools aufzurufen."
                            );
                            send(&mut socket, json!({"realtimeInput":{"text":prompt}})).await?;
                        }
                        session.reset_after_tool_response();
                    }
                }
                continue;
            }
            let wants_live_frame = !session.skydive_enabled
                || (live_media::is_live_screen() && !session.awaiting_turn)
                || session.audio
                || session.scene.observation_id.is_none();
            if open
                && session.encoding.is_empty()
                && ready_frame.is_none()
                && Instant::now() >= next_frame
                && session.latest.is_some()
                && wants_live_frame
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
                    let incoming = match incoming {
                        Ok(val) => val,
                        Err(ModelError::Transport(_))
                            if real_gemini
                                && is_brain
                                && open
                                && !session.awaiting_turn
                                && session.audio_out_samples == 0 =>
                        {
                            // Gemini Live enforces a 120s idle WebSocket close (1008). Reconnect
                            // transparently in the background instead of bubbling a session error!
                            crate::session_log::record(
                                "gemini_live_idle_reconnect",
                                json!({ "session_id": ctx.session_id }),
                            );
                            socket = self
                                .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                                .await?;
                            ready_frame = None;
                            next_keepalive = Instant::now() + Duration::from_secs(18);
                            if let Destination::Brain(events) = &destination {
                                let _ = events.emit(BrainEvent::TextDelta(String::new())).await;
                            }
                            continue;
                        }
                        Err(err) => return Err(err),
                    };
                    match session.handle_incoming(&ctx, &destination, &mut socket, incoming).await? {
                        None => {
                            if real_gemini {
                                crate::session_log::record(
                                    "gemini_live_ws_eof",
                                    json!({ "audio_out_samples": session.audio_out_samples }),
                                );
                            }
                            if real_gemini
                                && is_brain
                                && open
                                && (!session.awaiting_turn
                                    || live_media::is_live_screen()
                                    || live_media::is_live_camera())
                                && session.resumption_handle.is_some()
                            {
                                socket = self
                                    .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                                    .await?;
                                ready_frame = None;
                                continue;
                            }
                            return Ok(());
                        }
                        Some(true) => ready_frame = None,
                        Some(false) => {}
                    }
                }
                _ = tokio::time::sleep_until(next_camera_poll),
                    if real_gemini
                        && is_brain
                        && open
                        && live_media::is_live_camera()
                        && (!session.awaiting_turn || session.echo.is_playing()) => {
                    next_camera_poll = Instant::now() + Duration::from_millis(250);
                    if let Some((seq, b64)) = live_media::take_camera_frame_if_newer(last_camera_seq) {
                        last_camera_seq = seq;
                        let _ = send(
                            &mut socket,
                            json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":b64}}}),
                        )
                        .await;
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
                    if open
                        && wants_live_frame
                        && session.encoding.is_empty()
                        && ready_frame.is_none()
                        && session.latest.is_some()
                        && Instant::now() < next_frame => {}
                // Keep persistent duplex Gemini Live sessions alive across idle listening intervals
                // without hitting Owner's 60s model_timeout, and auto-standby 1-FPS Live Screen if idle 120s.
                _ = tokio::time::sleep_until(next_keepalive),
                    if real_gemini && is_brain && open && !session.awaiting_turn => {
                    next_keepalive = Instant::now() + Duration::from_secs(18);
                    if live_media::check_idle_standby() {
                        eprintln!("[Opal] Live Screen Standby (120s inaktiv)");
                    }
                    if let Destination::Brain(events) = &destination {
                        let _ = events.emit(BrainEvent::TextDelta(String::new())).await;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn resume_after_busy_barge_in(
        &self,
        ctx: &Ctx,
        real_gemini: bool,
        is_brain: bool,
        mut socket: Socket,
        socket_closed: bool,
        call_id: &str,
        tool_name: &str,
        pre_roll: Vec<Vec<i16>>,
        events: &Events<BrainEvent>,
        session: &mut Session,
    ) -> Result<Socket, ModelError> {
        crate::session_log::record(
            "gemini_live_busy_voice_barge_in",
            json!({
                "tool": tool_name,
                "pre_roll_chunks": pre_roll.len(),
                "socket_closed": socket_closed,
            }),
        );
        let cancel_ok = if socket_closed {
            false
        } else {
            send(
                &mut socket,
                json!({"toolResponse":{"functionResponses":[{
                    "id": call_id,
                    "name": tool_name,
                    "response": {
                        "result": {
                            "status": "cancelled_by_user_voice",
                            "note": "User started speaking a new question or interruption. Stop waiting on the previous tool and immediately listen and respond to what the user is saying right now."
                        }
                    }
                }]}}),
            )
            .await
            .is_ok()
        };
        if !cancel_ok {
            socket = self
                .acquire_socket(&ctx.session_id, real_gemini, is_brain)
                .await?;
        }
        let _ = events.emit(BrainEvent::Interrupted).await;
        // BrainEvent::Interrupted bumps Owner::scene_revision — clear cached observation so the
        // next desktop_task immediately syncs the fresh revision instead of hitting Stale scene revision.
        session.last_observation = None;
        session.utterance_ended = false;
        session.utterance_ended_at = None;
        session.voiced_packets = 6;
        session.quiet_packets = 0;
        session.audio_out_samples = 0;
        session.output_transcript.clear();
        session.interrupted = false;
        for chunk in pre_roll {
            session.audio = true;
            let bytes: Vec<_> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
            let _ = send(
                &mut socket,
                json!({"realtimeInput":{"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(bytes)}}}),
            )
            .await;
        }
        session.awaiting_turn = true;
        Ok(socket)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_web_search(
        &self,
        ctx: &Ctx,
        task_seq: u64,
        call_id: &str,
        query: &str,
        input: &mut Input<BrainInput>,
        open: &mut bool,
        socket: &mut Socket,
        events: &Events<BrainEvent>,
        resumption_handle: &mut Option<String>,
        noise_floor_rms: f64,
    ) -> Result<skydive::TaskOutcome, ModelError> {
        let started = Instant::now();
        crate::session_log::record(
            "web_search_start",
            json!({
                "task_seq": task_seq,
                "live_call_id": call_id,
                "query": query,
            }),
        );
        let _ = events.emit(BrainEvent::TextDelta(String::new())).await;

        let Some(transport) = self.web_transport.clone() else {
            return Ok(skydive::TaskOutcome::Completed {
                report: "Web-Suche ist im aktuellen Modus nicht verfügbar.".into(),
                steps: 0,
                socket_closed: false,
            });
        };

        let query_owned = query.to_owned();
        let search_fut = async move {
            let prompt = format!(
                "Beantworte die folgende Frage mithilfe der aktuellen Google-Suche kurz, direkt und mit konkreten Zahlen/Preisen in 2 bis 3 klaren gesprochenen Sätzen auf Deutsch (keine Markdown-Sternchen, keine langen Listen): {query_owned}"
            );
            for (model, with_thinking_zero) in [
                ("gemini-4-helium", true),
                ("gemini-2.5-flash", true),
                ("gemini-2.5-flash", false),
            ] {
                let mut body = json!({
                    "contents": [{"parts": [{"text": prompt}]}],
                    "tools": [{"google_search": {}}],
                });
                if with_thinking_zero {
                    body["generationConfig"] = json!({"thinkingConfig": {"thinkingBudget": 0}});
                }
                let path = format!("/models/{model}:generateContent");
                let req = transport.post(&path).json(&body);
                if let Ok(mut records) = super::transport::Records::send(req).await
                    && let Ok(Some(val)) = records.next().await
                    && let Some(parts) = val["candidates"][0]["content"]["parts"].as_array()
                {
                    let text: String = parts
                        .iter()
                        .filter(|p| p["thought"] != true)
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        return Ok::<String, String>(trimmed.to_owned());
                    }
                }
            }
            Err("Aktuelle Web-Suche hat kein Ergebnis geliefert.".into())
        };
        tokio::pin!(search_fut);

        let mut busy_voice = skydive::BusyVoiceDetector::for_background_wait(noise_floor_rms);
        let timeout_at = Instant::now() + Duration::from_secs(12);
        let mut socket_closed = false;

        let result = loop {
            tokio::select! {
                biased;
                _ = ctx.cancellation_token.cancelled() => {
                    return Ok(skydive::TaskOutcome::Cancelled);
                }
                _ = tokio::time::sleep_until(timeout_at) => {
                    break Err("Web-Suche Zeitüberschreitung (12 Sekunden).".to_owned());
                }
                res = &mut search_fut => break res,
                item = input.next(), if *open => match item {
                    None => {
                        *open = false;
                        return Ok(skydive::TaskOutcome::Cancelled);
                    }
                    Some(BrainInput::Audio(pcm)) => {
                        if let Some(pre_roll) = busy_voice.push(pcm) {
                            return Ok(skydive::TaskOutcome::VoiceInterrupted {
                                pre_roll,
                                socket_closed,
                            });
                        }
                    }
                    Some(_) => {}
                },
                live_msg = receive(socket), if !socket_closed => match live_msg {
                    Ok(Some(value)) => {
                        if let Some(h) = value["sessionResumptionUpdate"]["newHandle"].as_str()
                            && value["sessionResumptionUpdate"]["resumable"] == true
                            && !h.is_empty()
                        {
                            *resumption_handle = Some(h.to_owned());
                            self.pool.save_handle(&ctx.session_id, h).await;
                        }
                    }
                    Ok(None) | Err(_) => socket_closed = true,
                }
            }
        };

        let elapsed_ms = started.elapsed().as_millis();
        let (ok, report) = match result {
            Ok(ans) => (true, ans),
            Err(err) => (false, err),
        };
        crate::session_log::record(
            "web_search_complete",
            json!({
                "task_seq": task_seq,
                "elapsed_ms": elapsed_ms,
                "ok": ok,
                "socket_closed": socket_closed,
                "reply": report.chars().take(360).collect::<String>(),
            }),
        );
        Ok(skydive::TaskOutcome::Completed {
            report,
            steps: 1,
            socket_closed,
        })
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

struct PendingDesktopCall {
    call_id: String,
    goal: String,
    url: Option<String>,
    open_only: bool,
    long_horizon: bool,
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
    idle_pre_roll: VecDeque<Vec<i16>>,
    utterance_ended: bool,
    utterance_ended_at: Option<Instant>,
    audio_out_samples: usize,
    output_transcript: String,
    encoding: FuturesUnordered<BoxFuture<'static, EncodedFrame>>,
    awaiting_turn: bool,
    latest: Option<(crate::desktop::Observation, u64)>,
    last_observation: Option<(crate::desktop::Observation, u64)>,
    pending_skydive: Option<PendingDesktopCall>,
    pending_agent: Option<PendingAgentCall>,
    pending_web_search: Option<(String, String)>,
    task_seq: u64,
    deferred_tools: VecDeque<(String, ResultMsg)>,
    scene: tools::Scene,
    seq: u64,
    pending: HashMap<String, (String, tools::Scene)>,
    malformed_calls: usize,
    interrupted: bool,
    barge_in_mute_until: Option<Instant>,
    echo: EchoGate,
    speaking: bool,
    transcript: String,
    last_user_request: String,
    last_banner_sent: String,
    last_frame_limit: Option<u32>,
    last_frame_sent_at: Option<Instant>,
}

impl Session {
    /// Cleanly reset turn-listening state right after sending a `toolResponse` so:
    /// 1) stale pre-tool frames aren't pushed behind `toolResponse`,
    /// 2) the old utterance's `voiced_packets` never leaks into the next turn, and
    /// 3) minor room/click noise won't unlock the mic and silence Gemini Live's spoken reply.
    fn reset_after_tool_response(&mut self) {
        self.latest = None;
        self.audio = false;
        self.voiced_packets = 0;
        self.quiet_packets = 0;
        self.idle_pre_roll.clear();
        self.utterance_ended = true;
        self.utterance_ended_at = Some(Instant::now());
        self.awaiting_turn = true;
    }

    fn admit_latest(&mut self) {
        if let Some((observation, revision)) = self.latest.take() {
            let limit = if live_media::is_live_screen() {
                1280
            } else if self.real_gemini {
                1600
            } else {
                1024
            };
            let use_live_banner = self.skydive_enabled;
            let banner = if use_live_banner {
                crate::control::native::open_windows_banner_text()
            } else {
                String::new()
            };
            if use_live_banner {
                self.last_banner_sent = banner.clone();
                self.last_frame_limit = Some(limit);
                self.last_frame_sent_at = Some(Instant::now());
            }
            self.encoding.push(
                async move {
                    let encoded = if use_live_banner {
                        media::jpeg_for_live(
                            observation.frame,
                            limit,
                            (!banner.is_empty()).then_some(banner),
                        )
                        .await
                    } else {
                        media::jpeg(observation.frame, limit).await
                    };
                    (observation.observation_id, revision, encoded)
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
                let should_stream_frame = !self.skydive_enabled
                    || (live_media::is_live_screen() && !self.awaiting_turn)
                    || self.audio
                    || self.scene.observation_id.is_none();
                if eligible && should_stream_frame && self.encoding.is_empty() {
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
                self.last_user_request = text.clone();
                // Typed command from Opal HUD: drop any stray ambient mic pre-roll and hold
                // utterance_ended briefly so background noise cannot hijack the typed request.
                self.idle_pre_roll.clear();
                self.audio = false;
                self.voiced_packets = 0;
                self.quiet_packets = 0;
                self.utterance_ended = true;
                self.utterance_ended_at = Some(Instant::now());
                if self.skydive_enabled
                    && let Some((obs, rev)) = self.latest.take().or_else(|| self.last_observation.clone())
                {
                    let banner = crate::control::native::open_windows_banner_text();
                    if let Ok(data) = media::jpeg_for_live(
                        obs.frame,
                        1600,
                        (!banner.is_empty()).then_some(banner.clone()),
                    )
                    .await
                    {
                        let _ = send(
                            socket,
                            json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                        )
                        .await;
                        self.scene.observation_id = Some(obs.observation_id);
                        self.scene.revision = rev;
                        self.last_banner_sent = banner;
                        self.last_frame_limit = Some(1600);
                        self.last_frame_sent_at = Some(Instant::now());
                    }
                }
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
                            // Immediately flush local playback & clear EchoGate so Gemini stops
                            // mid-sentence and EVERY subsequent syllable of the user's interruption
                            // streams straight through without being blocked by stale speaker tail!
                            self.echo.interrupted();
                            self.barge_in_mute_until =
                                Some(Instant::now() + Duration::from_millis(650));
                            self.utterance_ended = false;
                            self.utterance_ended_at = None;
                            self.idle_pre_roll.clear();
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
                    // Also auto-unlock after 4s of silence so the mic can NEVER stay stuck muted.
                    if self.utterance_ended {
                        let timed_out = self
                            .utterance_ended_at
                            .is_some_and(|t| t.elapsed() > Duration::from_millis(950));
                        let voice_thresh = (self.noise_floor_rms * 2.1).max(135.0);
                        let resumed = timed_out
                            || pcm.chunks(320).any(|sub| {
                                let rms = (sub.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
                                    / sub.len().max(1) as f64)
                                    .sqrt();
                                rms >= voice_thresh
                            });
                        if resumed {
                            self.utterance_ended = false;
                            self.utterance_ended_at = None;
                            self.quiet_packets = 0;
                            self.voiced_packets = 0;
                        } else {
                            return Ok(());
                        }
                    }
                    let mut newly_voiced = false;
                    let was_idle = !self.audio && self.voiced_packets == 0;
                    for sub in pcm.chunks(320) {
                        let rms = (sub.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>()
                            / sub.len().max(1) as f64)
                            .sqrt();
                        if self.noise_floor_rms == 0.0 {
                            self.noise_floor_rms = rms.clamp(60.0, 420.0);
                        }
                        // Sensitive to quiet desk speech (~120 RMS) while gently adapting the
                        // noise floor upward only if steady low-level hum persists >2 seconds.
                        let voice_thresh = (self.noise_floor_rms * 2.0).max(120.0);
                        if rms >= voice_thresh {
                            self.voiced_packets += 1;
                            self.quiet_packets = 0;
                            newly_voiced = true;
                            if self.voiced_packets > 100 && rms < 240.0 {
                                self.noise_floor_rms =
                                    (0.985 * self.noise_floor_rms + 0.015 * rms).clamp(60.0, 420.0);
                            }
                        } else {
                            self.noise_floor_rms =
                                (0.94 * self.noise_floor_rms + 0.06 * rms).clamp(60.0, 450.0);
                            if self.voiced_packets > 0 {
                                self.quiet_packets += 1;
                            }
                        }
                    }
                    // If a brief 20-120 ms mouse click / noise blip triggered 1..6 voiced windows
                    // followed by 360 ms of silence, reset cleanly so we never fire a phantom
                    // empty audioStreamEnd that locks out the user's real first word!
                    if self.voiced_packets > 0 && self.voiced_packets < 7 && self.quiet_packets >= 18 {
                        self.voiced_packets = 0;
                        self.quiet_packets = 0;
                        self.audio = false;
                        self.idle_pre_roll.clear();
                        return Ok(());
                    }
                    // On a persistent hot WebSocket, buffer 300ms of quiet room audio locally
                    // instead of streaming pure silence (zero idle token burn, instant 20ms start!).
                    if was_idle && !newly_voiced {
                        if self.idle_pre_roll.len() >= 8 {
                            self.idle_pre_roll.pop_front();
                        }
                        self.idle_pre_roll.push_back(pcm);
                        return Ok(());
                    }
                    if was_idle && newly_voiced {
                        crate::session_log::record(
                            "gemini_live_speech_start",
                            json!({
                                "noise_floor_rms": self.noise_floor_rms,
                                "pre_roll_chunks": self.idle_pre_roll.len(),
                            }),
                        );
                    }
                    if was_idle && newly_voiced && !self.idle_pre_roll.is_empty() {
                        for pre in self.idle_pre_roll.drain(..) {
                            self.audio = true;
                            let bytes: Vec<_> = pre.iter().flat_map(|s| s.to_le_bytes()).collect();
                            send(
                                socket,
                                json!({"realtimeInput":{"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(bytes)}}}),
                            )
                            .await?;
                        }
                    }
                    // After >= 140ms of real speech (7 * 20ms windows — ignores 100ms mouse clicks!)
                    // followed by ~240ms of silence (12 * 20ms windows), flush end-of-utterance!
                    if self.voiced_packets >= 7 && self.quiet_packets >= 12 {
                        self.utterance_ended = true;
                        self.utterance_ended_at = Some(Instant::now());
                        self.audio = false;
                        self.idle_pre_roll.clear();
                        live_media::touch_activity();
                        // Push the freshest live screen snapshot + real Win32 open taskbar window
                        // banner RIGHT BEFORE audioStreamEnd so Gemini Live ALWAYS sees newly opened
                        // background/taskbar apps (like Roblox on ultrawide) at 1600px q=82!
                        let mut eos_banner = String::new();
                        if self.skydive_enabled
                            && (!live_media::is_live_camera() || live_media::is_live_screen())
                        {
                            let banner = crate::control::native::open_windows_banner_text();
                            let need_refresh = banner != self.last_banner_sent
                                || self.last_frame_sent_at.is_none_or(|t| {
                                    t.elapsed() >= Duration::from_millis(850)
                                });
                            let chosen = self.latest.take().or_else(|| {
                                need_refresh.then(|| self.last_observation.clone()).flatten()
                            });
                            if let Some((obs, rev)) = chosen
                                && let Ok(data) = media::jpeg_for_live(
                                    obs.frame,
                                    1600,
                                    (!banner.is_empty()).then_some(banner.clone()),
                                )
                                .await
                            {
                                let _ = send(
                                    socket,
                                    json!({"realtimeInput":{"video":{"mimeType":"image/jpeg","data":data}}}),
                                )
                                .await;
                                self.scene.observation_id = Some(obs.observation_id);
                                self.scene.revision = rev;
                                self.last_banner_sent = banner.clone();
                                self.last_frame_limit = Some(1600);
                                self.last_frame_sent_at = Some(Instant::now());
                                eos_banner = banner;
                            }
                        }
                        crate::session_log::record(
                            "gemini_live_audio_stream_end",
                            json!({
                                "voiced_20ms_windows": self.voiced_packets,
                                "quiet_20ms_windows": self.quiet_packets,
                                "noise_floor_rms": self.noise_floor_rms,
                                "os_banner": eos_banner,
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
                    && self.pending_agent.is_none()
                    && self.pending_web_search.is_none()))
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
        // Instant zero-latency on-screen spotlight marking (`highlight_on_screen` / `clear`) in Skydive/Opal mode!
        if self.skydive_enabled
            && calls.iter().all(|c| matches!(c["name"].as_str(), Some("highlight_on_screen" | "clear")))
        {
            let mut responses = Vec::new();
            let obs_ref = self.latest.as_ref().or(self.last_observation.as_ref());
            let (bx, by, bw, bh, frame_w, frame_h) = obs_ref
                .map(|(o, _)| {
                    (
                        o.bounds.x,
                        o.bounds.y,
                        o.bounds.width as f64,
                        o.bounds.height as f64,
                        o.frame.width(),
                        o.frame.height(),
                    )
                })
                .unwrap_or((0, 0, 1920.0, 1080.0, 1920, 1080));
            let (screen_h, bar_h) = media::live_banner_metrics(
                frame_w,
                frame_h,
                self.last_frame_limit.unwrap_or(1600),
                (!self.last_banner_sent.is_empty()).then_some(self.last_banner_sent.as_str()),
            );
            let total_h = f64::from(screen_h.saturating_add(bar_h)).max(1.0);
            let banner_frac = f64::from(bar_h) / total_h;
            let screen_frac = (f64::from(screen_h) / total_h).max(0.01);
            for c in calls {
                let id = c["id"].as_str().unwrap_or_default();
                let name = c["name"].as_str().unwrap_or_default();
                if name == "clear" {
                    crate::session_log::record("screen_highlight_clear", json!({}));
                    responses.push(json!({
                        "id": id,
                        "name": name,
                        "response": { "result": { "status": "cleared" } }
                    }));
                    continue;
                }
                let args = c.get("args");
                let label = args
                    .and_then(|a| a.get("label"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Opal Guide");
                let duration_ms = args
                    .and_then(|a| a.get("duration_sec"))
                    .and_then(Value::as_f64)
                    .unwrap_or(6.5)
                    .clamp(2.0, 15.0)
                    * 1000.0;
                let box_vals: Option<Vec<f64>> = args
                    .and_then(|a| a.get("box_2d"))
                    .and_then(Value::as_array)
                    .and_then(|arr| {
                        if arr.len() == 4 {
                            arr.iter().map(Value::as_f64).collect()
                        } else {
                            None
                        }
                    });
                if let Some(vals) = box_vals {
                    let scale = if vals.iter().any(|&v| v > 1.0) { 1000.0 } else { 1.0 };
                    // Unmap vertical coordinates out of jpeg_for_live's prepended OS banner bar -> 0.0 px Y drift!
                    let y0 = (((vals[0] / scale) - banner_frac) / screen_frac).clamp(0.0, 1.0);
                    let x0 = (vals[1] / scale).clamp(0.0, 1.0);
                    let y1 = (((vals[2] / scale) - banner_frac) / screen_frac).clamp(0.0, 1.0);
                    let x1 = (vals[3] / scale).clamp(0.0, 1.0);
                    let px = bx + (x0.min(x1) * bw).round() as i32;
                    let py = by + (y0.min(y1) * bh).round() as i32;
                    let pw = ((x1 - x0).abs() * bw).round().max(36.0) as i32;
                    let ph = ((y1 - y0).abs() * bh).round().max(28.0) as i32;
                    crate::session_log::record(
                        "screen_highlight",
                        json!({
                            "pixel_x": px,
                            "pixel_y": py,
                            "width": pw,
                            "height": ph,
                            "label": label,
                            "duration_ms": duration_ms as i64,
                        }),
                    );
                    responses.push(json!({
                        "id": id,
                        "name": name,
                        "response": {
                            "result": {
                                "status": "highlighted",
                                "pixel_x": px,
                                "pixel_y": py,
                                "width": pw,
                                "height": ph,
                                "label": label
                            }
                        }
                    }));
                } else {
                    responses.push(json!({
                        "id": id,
                        "name": name,
                        "response": { "error": "highlight_on_screen requires box_2d: [ymin, xmin, ymax, xmax] in 0..1000" }
                    }));
                }
            }
            send(
                socket,
                json!({"toolResponse":{"functionResponses": responses}}),
            )
            .await?;
            return Ok(false);
        }
        if self.skydive_enabled
            && calls.iter().any(|c| {
                matches!(
                    c["name"].as_str(),
                    Some("web_search" | "desktop_task" | "run_agent" | "ask_antigravity")
                )
            })
        {
            let mut goals = Vec::new();
            let mut primary_desktop_id = None;
            let mut primary_desktop_url: Option<String> = None;
            let mut primary_desktop_open_only = false;
            let mut primary_desktop_long_horizon = false;
            let mut primary_agent: Option<PendingAgentCall> = None;
            let mut primary_web_search: Option<(String, String)> = None;
            let mut extra_responses = Vec::new();
            for c in calls {
                let id = c["id"].as_str().unwrap_or_default();
                let name = c["name"].as_str().unwrap_or_default();
                if id.trim().is_empty() || name.trim().is_empty() {
                    return Err(ModelError::Protocol(
                        "Live tool call requires a nonempty string id and name".into(),
                    ));
                }
                if name == "web_search" {
                    let query = c
                        .get("args")
                        .and_then(|a| a.get("query").or_else(|| a.get("q")))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    if let Some(q) = query {
                        if primary_web_search.is_none()
                            && primary_agent.is_none()
                            && primary_desktop_id.is_none()
                        {
                            primary_web_search = Some((id.to_owned(), q.to_owned()));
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
                            "response": { "error": "web_search requires a nonempty string 'query'" }
                        }));
                    }
                } else if matches!(name, "run_agent" | "ask_antigravity") {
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
                        .unwrap_or("quick");
                    let cwd = args
                        .and_then(|a| a.get("cwd"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    if let Some(prompt) = prompt {
                        if primary_web_search.is_none()
                            && primary_agent.is_none()
                            && primary_desktop_id.is_none()
                        {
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
                    let args = c.get("args");
                    let g = args
                        .and_then(|a| a.get("goal"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let direct_url = args
                        .and_then(|a| a.get("url"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                        .map(str::to_owned);
                    let open_only = args
                        .and_then(|a| a.get("open_only"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let long_horizon = args
                        .and_then(|a| a.get("long_horizon"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(g) = g {
                        if primary_agent.is_some() || primary_web_search.is_some() {
                            extra_responses.push(json!({
                                "id": id,
                                "name": name,
                                "response": { "result": { "status": "skipped_during_primary_task" } }
                            }));
                        } else {
                            goals.push(g.to_owned());
                            if primary_desktop_id.is_none() {
                                primary_desktop_id = Some(id.to_owned());
                                primary_desktop_url = direct_url;
                                primary_desktop_open_only = open_only;
                                primary_desktop_long_horizon = long_horizon;
                            } else {
                                if primary_desktop_url.is_none() {
                                    primary_desktop_url = direct_url;
                                }
                                primary_desktop_long_horizon |= long_horizon;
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
            if let Some((wid, query)) = primary_web_search {
                crate::session_log::record(
                    "gemini_live_tool_call",
                    json!({ "id": wid, "name": "web_search", "args": { "query": query } }),
                );
                self.pending_web_search = Some((wid, query));
            } else if let Some(pending) = primary_agent {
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
                let raw_goal = goals.join(" Danach: ");
                let (combined_goal, effective_long_horizon) = skydive::enforce_continuous_play_goal(
                    &self.last_user_request,
                    &raw_goal,
                    primary_desktop_long_horizon,
                );
                crate::session_log::record(
                    "gemini_live_tool_call",
                    json!({
                        "id": pid,
                        "name": "desktop_task",
                        "args": {
                            "goal": combined_goal,
                            "url": primary_desktop_url,
                            "open_only": primary_desktop_open_only,
                            "long_horizon": effective_long_horizon,
                        }
                    }),
                );
                self.pending_skydive = Some(PendingDesktopCall {
                    call_id: pid,
                    goal: combined_goal,
                    url: primary_desktop_url,
                    open_only: primary_desktop_open_only,
                    long_horizon: effective_long_horizon,
                });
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
        // After a local voice barge-in, drop stale in-flight audio/text chunks from the
        // old cancelled reply until Google confirms `interrupted` or `turnComplete` (or 650ms).
        let mut drop_stale_barge_audio = false;
        if let Some(until) = self.barge_in_mute_until {
            if content["interrupted"] == true || content["turnComplete"] == true || Instant::now() >= until {
                self.barge_in_mute_until = None;
            } else {
                drop_stale_barge_audio = true;
            }
        }
        if !drop_stale_barge_audio
            && (content.get("modelTurn").is_some() || content.get("outputTranscription").is_some())
        {
            self.interrupted = false;
        }
        if !drop_stale_barge_audio
            && let Some(parts) = content["modelTurn"]["parts"].as_array()
        {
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
                if !self.last_user_request.is_empty() {
                    self.last_user_request.push(' ');
                }
                self.last_user_request.push_str(in_txt.trim());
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
            if self.real_gemini
                && content["generationComplete"] == true
                && self.audio_out_samples > 0
            {
                crate::session_log::record(
                    "gemini_live_generation_complete",
                    json!({
                        "audio_out_ms": (self.audio_out_samples as u64 * 1000) / 24_000,
                        "spoken_reply": self.output_transcript.clone(),
                    }),
                );
            }
            // An interrupted turn still gets a turnComplete. Its replacement
            // has already started sending PCM on this socket.
            let was_interrupted = std::mem::take(&mut self.interrupted);
            if content["turnComplete"] == true
                && (!was_interrupted || self.audio_out_samples > 0)
                && (!self.real_gemini
                    || (self.pending.is_empty()
                        && self.deferred_tools.is_empty()
                        && self.pending_skydive.is_none()
                        && self.pending_agent.is_none()
                        && self.pending_web_search.is_none()))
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
                    self.utterance_ended_at = None;
                    self.voiced_packets = 0;
                    self.quiet_packets = 0;
                    self.audio = false;
                    self.idle_pre_roll.clear();
                    self.last_user_request.clear();
                    self.awaiting_turn = false;
                    // Keep the hot Gemini Live WebSocket open continuously across voice turns
                    // (0 ms reconnect delay, zero SpeechOnset gap — just like a live phone call!).
                    // Emit empty TextDelta to refresh Owner's turn deadline cleanly.
                    events.emit(BrainEvent::TextDelta(String::new())).await?;
                } else {
                    events.emit(BrainEvent::Finished).await?;
                }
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
