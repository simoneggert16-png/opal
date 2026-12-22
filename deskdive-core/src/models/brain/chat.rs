//! One request per user turn or completed group of tool results. A new client
//! owns its own history, so switching provider or thinking mode cannot mix turns.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use futures::{FutureExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{
    Brain, BrainEvent, BrainInput, Ctx, Input, ModelError, Output, ProfileConfig, anthropic,
    deepseek, media, ollama, openai_compat, tools,
    transport::{Events, Records, Transport, invalid_response, output},
};
use crate::{
    control::{Evidence, ResultMsg, Update},
    models::Verdict,
};
use tools::FinishOnSuccess;

const MAX_COALESCED_OBSERVATIONS: usize = 64;
const MAX_AUTONOMOUS_STEPS: usize = 65;

const GEMINI_DIRECT_SYSTEM_PROMPT: &str = "You are DeskDive (Skydive), an ultra-fast real-time Windows 11 desktop control agent. On every step you see the active monitor plus [Desktop state] (Active focused window + current Mouse cursor marked with a red crosshair).\n\
SPEED & PRECISION RULES:\n\
1. INSTANT NATIVE SHORTCUTS: To open ANY website (YouTube, Google, Gmail, Twitch, etc.), ALWAYS call semantic_action(intent=\"open_url\", target=\"https://...\") in 1 step — never open Chrome to click profile cards. For YouTube searches, open `https://www.youtube.com/results?search_query=QUERY+WORDS` directly via open_url! For apps (Paint, Steam, Chrome, Obsidian, VS Code, Photoshop, etc.), use semantic_action(intent=\"launch_app\"). To bring an already-open taskbar/background window to the front, call semantic_action(intent=\"focus_window\", target=\"Paint\" / app name) in 5 ms instead of hunting taskbar icons! If launch_app reports an app is not installed on this PC, NEVER waste turns clicking Windows Search — reply immediately telling the user it is not installed.\n\
2. 0ms NATIVE box_2d TARGETING: For click, move, scroll, or drag, pass target={\"box_2d\": [ymin, xmin, ymax, xmax]} (integers 0..1000 tightly bounding the exact button/input) or exact normalized point {\"point\": {\"x\": ..., \"y\": ...}}.\n\
3. YOUTUBE & VIDEO MASTERY: On YouTube search results, ALWAYS click the LARGE VIDEO THUMBNAIL image on the left (huge target, never misses whitespace!) instead of thin text lines. Once a YouTube video is playing, use YouTube's built-in instant keyboard shortcuts instead of guessing tiny scrub bars: key([\"8\"]) jumps directly to 80% (Fazit / Conclusion / Verdict), key([\"7\"]) jumps to 70%, key([\"9\"]) to 90%, key([\"0\"]) to start, key([\"k\"]) play/pause, key([\"m\"]) mute, key([\"f\"]) fullscreen, key([\"l\"])/key([\"j\"]) +10s/-10s. If a visible \"Fazit\" / \"Conclusion\" chapter button or timeline segment is clearly shown, you may click it directly.\n\
4. GORGEOUS FREEHAND & GEOMETRIC DRAWING (`draw` tool): When asked to draw ANYTHING in MS Paint, Whiteboard, or any canvas app (portraits, athletes, faces, stick figures, animals, objects, logos, scenes), NEVER refuse — DO NOT waste time clicking tiny ribbon shape icons — MS Paint opens with the Brush ALREADY selected! Immediately call `draw(strokes=[...])` ONCE centered cleanly inside the visible white canvas! Use `circle` (auto aspect-ratio corrected for ultrawide so circles are perfectly round!), `arc` (smiling mouth: start_deg=25, end_deg=155; hair/brows/curves), `rect`, and `points` (up to 24 expressive strokes: head, hair, eyes, nose, smile, jersey/number, torso, arms, legs, ball/props) — ALL in ONE single `draw` call!\n\
5. CHAT & MESSAGING APPS (WhatsApp, Discord, Telegram, Teams, Slack) — ZERO DOUBLE-SEND / ZERO VOICE-NOTE BUG: To send a text message, batch [click(message input box), text(\"...\"), key([\"Enter\"])] ONCE. Pressing `Enter` ALREADY sends the message AND immediately transforms WhatsApp's Send arrow into a VOICE-NOTE MICROPHONE icon! On the screenshot after `Enter`, NEVER click the bottom-right Send/Mic icon unless the typed text is STILL visibly sitting unsent inside the input box AND the icon is unmistakably a paper-plane Send arrow (NEVER click a microphone icon!).\n\
6. NATIVE SCREENSHOTS (`take_screenshot`): To take a screenshot of the active window or full screen, ALWAYS call semantic_action(intent=\"take_screenshot\", target=\"window\") (or target=\"screen\") — NEVER fumble with Snipping Tool! It immediately saves a PNG file AND copies the image to the Windows Clipboard so you can paste it right into WhatsApp/Discord/etc. using [click(message box), key([\"Ctrl\",\"v\"])], wait for the image preview screenshot, then key([\"Enter\"])!\n\
7. CREATIVE APPS (Photoshop, Camera Raw, Lightroom, DaVinci) & STRICT HONESTY: Dismiss any startup/GPU popups first, then ACTUALLY perform every requested edit (e.g. for Cinematic Colorgrading in Camera Raw/Photoshop: adjust Temperature/Tint, Contrast, Highlights/Shadows, Blacks/Whites, Vibrance, Color Grading wheels/Presets via dragging sliders or typing numeric values into the slider input boxes) and visually verify the image visibly changed! NEVER claim you edited or colorgraded something if you only opened the file or dismissed a dialog — honestly report exactly which steps succeeded and what remains.\n\
8. WEB SHOPPING & E-COMMERCE: If a cookie banner blocks the page, dismiss/accept it first. To add a product (e.g. Mango on Migros/Coop/Galaxus/Amazon) to the cart, inspect the visible product grid below the header (y > 0.22), scroll down if products are below the fold, and click the orange/green cart/'In den Warenkorb'/'+' button or the product card using tight `box_2d` — NEVER click random top-header icons at y < 0.12 unless searching.
9. LONG-HORIZON, GAMES & MULTI-ROUND AUTONOMY (e.g. Krillion): When playing a game or executing a multi-step/multi-round goal, NEVER stop after clicking Start or typing 1 answer while an animation or score evaluation is playing! Call `wait(ms=1500)` during loading/diving/reveal animations (it automatically returns a fresh post-wait screenshot!), then immediately read the new category/state, batch `[click(input), text(\"...\"), key([\"Enter\"])]` in ONE turn, click Next/Continue/Play Again, and KEEP PLAYING continuously until the game ends or the full goal is done! For trivia/word games asking for niche/obscure answers ('extrem nischig', 'was niemand kennt'), pick genuinely rare, valid, unambiguous answers — NEVER mainstream top-10 clichés! If a click did not advance the screen, NEVER click the exact same pixel again — inspect the screenshot carefully or use `target={\"query\":\"exact visible button label\"}`.
10. FAST MULTI-ACTION BATCHES & COMPLETE EVERY STEP: Batch [click(box_2d), key([\"Ctrl\",\"a\"]), text(\"...\"), key([\"Enter\"])] in ONE turn for search boxes. Set `finish_on_success: true` ONLY on the final action of a short single-step task (NEVER during a multi-round game!). Complete EVERY part of the user's goal before replying concisely in the user's language with zero tool calls.";

const GEMINI_GROUNDED_SYSTEM_PROMPT: &str = "You are DeskDive (Skydive), an ultra-fast real-time Windows 11 desktop control agent. On every step you see the active monitor plus [Desktop state] (Active focused window + current Mouse cursor marked with a red crosshair).\n\
SPEED & PRECISION RULES:\n\
1. INSTANT NATIVE SHORTCUTS: To open ANY website (YouTube, Google, Gmail, Twitch, etc.), ALWAYS call semantic_action(intent=\"open_url\", target=\"https://...\") in 1 step — never open Chrome to click profile cards. For YouTube searches, open `https://www.youtube.com/results?search_query=QUERY+WORDS` directly via open_url! For apps (Paint, Steam, Chrome, Obsidian, VS Code, Photoshop, etc.), use semantic_action(intent=\"launch_app\"). To bring an already-open taskbar/background window to the front, call semantic_action(intent=\"focus_window\", target=\"Paint\" / app name) in 5 ms instead of hunting taskbar icons! If launch_app reports an app is not installed on this PC, NEVER waste turns clicking Windows Search — reply immediately telling the user it is not installed.\n\
2. 0ms NATIVE box_2d TARGETING + PRECISION FALLBACK: For click, move, scroll, or drag, prefer target={\"box_2d\": [ymin, xmin, ymax, xmax]} (integers 0..1000 tightly bounding the exact control) — executes in 0 ms! If clicking a specific dense list item, tab, or tiny button where accuracy matters (or if a box_2d click missed), use target={\"query\": \"exact description of the element\"} which triggers our 2-stage zoom-crop grounder.\n\
3. YOUTUBE & VIDEO MASTERY: On YouTube search results, ALWAYS click the LARGE VIDEO THUMBNAIL image on the left of the matching video row (huge target, never misses!) or use target={\"query\": \"thumbnail of <channel/title> video\"} — NEVER click empty whitespace beside short titles! Once the YouTube video page opens, use YouTube's instant keyboard shortcuts instead of guessing tiny scrub bars: key([\"8\"]) jumps directly to 80% (Fazit / Conclusion / Verdict), key([\"7\"]) to 70%, key([\"9\"]) to 90%, key([\"0\"]) to start, key([\"k\"]) play/pause, key([\"m\"]) mute, key([\"f\"]) fullscreen, key([\"l\"])/key([\"j\"]) +10s/-10s. (Click the video center once first if the player isn't focused, or click a visible \"Fazit\"/\"Conclusion\" chapter if shown.)\n\
4. GORGEOUS FREEHAND & GEOMETRIC DRAWING (`draw` tool): When asked to draw ANYTHING in MS Paint, Whiteboard, or any canvas app (portraits, athletes, faces, stick figures, animals, objects, logos, scenes), NEVER refuse — DO NOT click tiny ribbon shape icons — MS Paint opens with the Brush ALREADY selected! Immediately call `draw(strokes=[...])` ONCE centered cleanly inside the visible white canvas! Use `circle` (auto aspect-ratio corrected for ultrawide so circles are perfectly round!), `arc` (smiling mouth: start_deg=25, end_deg=155; hair/brows/curves), `rect`, and `points` (up to 24 expressive strokes: head, hair, eyes, nose, smile, jersey/number, torso, arms, legs, ball/props) — ALL in ONE single `draw` call!\n\
5. CHAT & MESSAGING APPS (WhatsApp, Discord, Telegram, Teams, Slack) — ZERO DOUBLE-SEND / ZERO VOICE-NOTE BUG: To send a text message, batch [click(message input box), text(\"...\"), key([\"Enter\"])] ONCE. Pressing `Enter` ALREADY sends the message AND immediately transforms WhatsApp's Send arrow into a VOICE-NOTE MICROPHONE icon! On the screenshot after `Enter`, NEVER click the bottom-right Send/Mic icon unless the typed text is STILL visibly sitting unsent inside the input box AND the icon is unmistakably a paper-plane Send arrow (NEVER click a microphone icon!).\n\
6. NATIVE SCREENSHOTS (`take_screenshot`): To take a screenshot of the active window or full screen, ALWAYS call semantic_action(intent=\"take_screenshot\", target=\"window\") (or target=\"screen\") — NEVER fumble with Snipping Tool! It immediately saves a PNG file AND copies the image to the Windows Clipboard so you can paste it right into WhatsApp/Discord/etc. using [click(message box), key([\"Ctrl\",\"v\"])], wait for the image preview screenshot, then key([\"Enter\"])!\n\
7. CREATIVE APPS (Photoshop, Camera Raw, Lightroom, DaVinci) & STRICT HONESTY: Dismiss any startup/GPU popups first, then ACTUALLY perform every requested edit (e.g. for Cinematic Colorgrading in Camera Raw/Photoshop: adjust Temperature/Tint, Contrast, Highlights/Shadows, Blacks/Whites, Vibrance, Color Grading wheels/Presets via dragging sliders or typing numeric values into the slider input boxes) and visually verify the image visibly changed! NEVER claim you edited or colorgraded something if you only opened the file or dismissed a dialog — honestly report exactly which steps succeeded and what remains.\n\
8. WEB SHOPPING & E-COMMERCE: If a cookie banner blocks the page, dismiss/accept it first. To add a product (e.g. Mango on Migros/Coop/Galaxus/Amazon) to the cart, inspect the visible product grid below the header (y > 0.22), scroll down if products are below the fold, and click the orange/green cart/'In den Warenkorb'/'+' button or the product card using tight `box_2d` — NEVER click random top-header icons at y < 0.12 unless searching.
9. LONG-HORIZON, GAMES & MULTI-ROUND AUTONOMY (e.g. Krillion): When playing a game or executing a multi-step/multi-round goal, NEVER stop after clicking Start or typing 1 answer while an animation or score evaluation is playing! Call `wait(ms=1500)` during loading/diving/reveal animations (it automatically returns a fresh post-wait screenshot!), then immediately read the new category/state, batch `[click(input), text(\"...\"), key([\"Enter\"])]` in ONE turn, click Next/Continue/Play Again, and KEEP PLAYING continuously until the game ends or the full goal is done! For trivia/word games asking for niche/obscure answers ('extrem nischig', 'was niemand kennt'), pick genuinely rare, valid, unambiguous answers — NEVER mainstream top-10 clichés! If a click did not advance the screen, NEVER click the exact same pixel again — inspect the screenshot carefully or use `target={\"query\":\"exact visible button label\"}`.
10. FAST MULTI-ACTION BATCHES & COMPLETE EVERY STEP: Batch [click(box_2d), key([\"Ctrl\",\"a\"]), text(\"...\"), key([\"Enter\"])] in ONE turn for search boxes. Set `finish_on_success: true` ONLY on the final action of a short single-step task (NEVER during a multi-round game!). Complete EVERY part of the user's goal before replying concisely in the user's language with zero tool calls.";

#[derive(Clone)]
enum Protocol {
    DeepSeek(deepseek::Mode),
    OpenAI { effort: Option<String> },
    Anthropic,
    Ollama,
}

impl Protocol {
    fn image_limit(&self) -> u32 {
        match self {
            Self::DeepSeek(_) => 512,
            Self::OpenAI { .. } => 1536,
            Self::Anthropic | Self::Ollama => 1024,
        }
    }

    fn image_detail(&self) -> &'static str {
        match self {
            Self::DeepSeek(_) => "low",
            _ => "auto",
        }
    }

    fn attach_image(
        &self,
        turn: &mut Vec<Value>,
        data: String,
        caption: Option<String>,
    ) -> Result<(), ModelError> {
        let last = turn.last_mut().ok_or_else(invalid_response)?;
        let part = match self {
            Self::Ollama => {
                last["images"] = json!([data]);
                return Ok(());
            }
            Self::Anthropic => json!({"type":"image","source":{
                "type":"base64","media_type":"image/jpeg","data":data
            }}),
            Self::DeepSeek(_) | Self::OpenAI { .. } => json!({"type":"image_url","image_url":{
                "url":format!("data:image/jpeg;base64,{data}"),"detail":self.image_detail()
            }}),
        };
        // Chat Completions only permits text on tools, while DeepSeek
        // supports an image part directly alongside the tool result.
        if matches!(self, Self::OpenAI { .. }) && last["role"] == "tool" {
            let mut parts = Vec::with_capacity(2);
            if let Some(note) = caption {
                parts.push(json!({"type":"text","text":note}));
            }
            parts.push(part);
            turn.push(json!({"role":"user","content":parts}));
        } else if let Some(blocks) = last["content"].as_array_mut() {
            if let Some(note) = caption {
                blocks.push(json!({"type":"text","text":note}));
            }
            blocks.push(part);
        } else {
            let text = last["content"].take();
            let mut parts = vec![json!({"type":"text","text":text})];
            if let Some(note) = caption {
                parts.push(json!({"type":"text","text":note}));
            }
            parts.push(part);
            last["content"] = json!(parts);
        }
        Ok(())
    }

    fn prune_images(&self, messages: &mut [Value]) {
        const OMITTED: &str = "[prior screenshot omitted]";
        for message in messages {
            match self {
                Self::DeepSeek(_) | Self::OpenAI { .. } => {
                    if let Some(Value::Array(blocks)) = message.get_mut("content") {
                        let before = blocks.len();
                        blocks.retain(|part| part["type"] != "image_url");
                        if blocks.len() < before && blocks.is_empty() {
                            message["content"] = json!(OMITTED);
                        } else if let [part] = blocks.as_mut_slice()
                            && part["type"] == "text"
                            && part["text"].is_string()
                        {
                            message["content"] = part["text"].take();
                        }
                    }
                }
                Self::Anthropic => {
                    if let Some(Value::Array(blocks)) = message.get_mut("content") {
                        let before = blocks.len();
                        blocks.retain(|part| part["type"] != "image");
                        if blocks.len() < before && blocks.is_empty() {
                            blocks.push(json!({"type":"text","text":OMITTED}));
                        }
                    }
                }
                Self::Ollama => {
                    if let Some(object) = message.as_object_mut() {
                        object.remove("images");
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Chat {
    motor: super::MotorMode,
    protocol: Protocol,
    is_gemini: bool,
    long_horizon: bool,
    transport: Transport,
    model: String,
    transcripts: Arc<TranscriptStore>,
}

#[derive(Default)]
struct TranscriptStore {
    sessions: Mutex<HashMap<String, Arc<Mutex<Transcript>>>>,
}

#[derive(Default)]
struct Transcript {
    messages: Vec<Value>,
    pending: Vec<Call>,
    finish_rule: FinishOnSuccess,
    results: Vec<Value>,
    scene: tools::Scene,
    seq: u64,
    generation: Option<u64>,
    completed: usize,
    turn_steps: usize,
    last_aspect: f64,
    last_click: Option<(f64, f64, usize)>,
}

#[derive(Default)]
pub(super) struct Reply {
    pub text: String,
    pub reasoning: Option<String>,
    pub calls: BTreeMap<u64, Call>,
}

#[derive(Default)]
pub(super) struct Call {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub extra_content: Option<Value>,
}

impl Call {
    pub fn args(&self) -> Result<Value, ModelError> {
        serde_json::from_str(&self.arguments).map_err(|_| invalid_response())
    }
}

enum AfterTools {
    Pending,
    Respond(Vec<Value>),
    Finished,
}

impl Transcript {
    fn enter(&mut self, generation: u64) -> Result<(), ModelError> {
        if self
            .generation
            .is_some_and(|previous| previous > generation)
        {
            return Err(ModelError::Cancelled);
        }
        if self.generation != Some(generation) {
            // A takeover invalidates unanswered tools. Never replay half a tool exchange.
            self.messages.truncate(self.completed);
            // A merged Anthropic prompt can share the last completed tool-result
            // message. Drop only the abandoned turn's text and image blocks.
            if !self.pending.is_empty()
                && let Some(last) = self.messages.last_mut()
                && last["role"] == "user"
                && let Some(blocks) = last["content"].as_array_mut()
            {
                blocks.retain(|block| block["type"] == "tool_result");
            }
            self.pending.clear();
            self.finish_rule = FinishOnSuccess::Never;
            self.results.clear();
            self.generation = Some(generation);
            self.scene.observation_id = None;
            self.scene.revision = 0;
        }
        Ok(())
    }

    fn tool_results(
        &mut self,
        protocol: &Protocol,
        is_gemini: bool,
        long_horizon: bool,
        id: String,
        result: ResultMsg,
    ) -> Result<AfterTools, ModelError> {
        let next = self
            .pending
            .get(self.results.len())
            .filter(|call| call.id == id)
            .ok_or_else(|| ModelError::Protocol("Unexpected tool result".into()))?;
        let is_last_in_batch = self.results.len() + 1 == self.pending.len();
        let finish = is_last_in_batch
            && (!is_gemini || !long_horizon)
            && matches!(
                (self.finish_rule, &result),
                (FinishOnSuccess::OnExecuted, ResultMsg::Executed { .. })
                    | (
                        FinishOnSuccess::OnConfirmed,
                        ResultMsg::Verified(Evidence {
                            verdict: Verdict::Confirmed { .. },
                            ..
                        })
                    )
            )
            || (is_gemini
                && !long_horizon
                && is_last_in_batch
                && self.finish_rule != FinishOnSuccess::Never
                && matches!(
                    &result,
                    ResultMsg::Executed { .. }
                        | ResultMsg::Verified(Evidence {
                            verdict: Verdict::Confirmed { .. } | Verdict::Uncertain { .. },
                            ..
                        })
                ));
        // Detect repeated clicks on the exact same coordinates across consecutive turns so
        // the agent never gets stuck clicking a dead corner twice in a row.
        let mut repeat_click_hint = false;
        if is_gemini
            && next.name == "click"
            && let Ok(parsed) = serde_json::from_str::<Value>(&next.arguments)
            && let (Some(x), Some(y)) = (
                parsed.pointer("/target/point/x").and_then(Value::as_f64),
                parsed.pointer("/target/point/y").and_then(Value::as_f64),
            )
        {
            if let Some((lx, ly, lstep)) = self.last_click
                && self.turn_steps.saturating_sub(lstep) <= 2
                && (x - lx).abs() < 0.025
                && (y - ly).abs() < 0.025
            {
                repeat_click_hint = true;
            }
            self.last_click = Some((x, y, self.turn_steps));
        }
        // If Owner NACKed due to a stale scene revision (e.g. after barge-in), immediately
        // synchronize our tracked revision so the next retry succeeds cleanly!
        if let ResultMsg::Nack {
            current_revision, ..
        } = &result
        {
            self.scene.revision = *current_revision;
            self.scene.observation_id = None;
        }
        // OS-only verification always returns `Uncertain` for in-app clicks/drags that do not
        // change the window title, which tricks models into triple-clicking the same toolbar icon.
        // Present it cleanly as executed so the model relies on the fresh post-action screenshot.
        let result = match result {
            ResultMsg::Verified(Evidence {
                observation_id,
                verdict: Verdict::Uncertain { .. },
                elapsed,
            }) if is_gemini => {
                let note = if repeat_click_hint {
                    "[ANTI-LOOP] You just clicked the exact same spot again! Do NOT click these coordinates a third time — check the updated screenshot carefully, call wait(ms=1500) if an animation is playing, or use target={\"query\":\"exact visible button label\"} to zoom-ground the right button."
                } else {
                    "Action executed. Inspect the updated screenshot to verify the visual effect."
                };
                json!({
                    "status": "executed",
                    "observation_id": observation_id,
                    "elapsed_ms": elapsed.as_millis(),
                    "note": note
                })
            }
            other => media::tool_result(other),
        };
        let answer = match protocol {
            Protocol::Anthropic => {
                json!({"type":"tool_result","tool_use_id":next.id,"content":result.to_string()})
            }
            Protocol::Ollama => {
                json!({"role":"tool","tool_name":next.name,"content":result.to_string()})
            }
            _ => json!({"role":"tool","tool_call_id":next.id,"content":result.to_string()}),
        };
        if self.results.len() + 1 < self.pending.len() {
            self.results.push(answer);
            return Ok(AfterTools::Pending);
        }
        let mut answers = self.results.clone();
        answers.push(answer);
        if matches!(protocol, Protocol::Anthropic) {
            answers = vec![json!({"role":"user","content":answers})];
        }
        if finish {
            self.messages.extend(answers);
            self.pending.clear();
            self.results.clear();
            self.finish_rule = FinishOnSuccess::Never;
            self.completed = self.messages.len();
            return Ok(AfterTools::Finished);
        }
        Ok(AfterTools::Respond(answers))
    }
}

impl Chat {
    pub(super) fn new_with_motor(
        profile: &ProfileConfig,
        api_key: Option<&str>,
        motor: super::MotorMode,
    ) -> Result<Self, ModelError> {
        let (protocol, model) = match profile.adapter.as_str() {
            "deepseek-chat" => (
                Protocol::DeepSeek(deepseek::Mode::new(profile)),
                "deepseek-flash",
            ),
            "gemini" | "gemini-chat" => {
                let is_helium = profile
                    .model
                    .as_deref()
                    .is_some_and(|m| m.to_ascii_lowercase().contains("helium"));
                let effort = profile
                    .reasoning_effort
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        let lower = s.to_ascii_lowercase();
                        // Gemini 4 Helium supports `none` (0 thinking tokens = zero stalls);
                        // Gemini 4 Hydrogen requires at least `low` on OpenAI-compat.
                        if is_helium && matches!(lower.as_str(), "none" | "minimal") {
                            "none".to_owned()
                        } else if matches!(lower.as_str(), "none" | "minimal") {
                            "low".to_owned()
                        } else {
                            s.to_owned()
                        }
                    })
                    .or_else(|| {
                        Some(
                            if profile.thinking == Some(true) {
                                "high"
                            } else if is_helium {
                                "none"
                            } else {
                                "low"
                            }
                            .to_owned(),
                        )
                    });
                (Protocol::OpenAI { effort }, "gemini-4-hydrogen")
            }
            "openai-compat" | "cerebras" => {
                let effort = profile
                    .reasoning_effort
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let model = if profile.adapter == "cerebras" {
                    "gpt-oss-120b"
                } else {
                    "gpt-4o-mini"
                };
                (Protocol::OpenAI { effort }, model)
            }
            "anthropic" => (Protocol::Anthropic, "claude-sonnet-4-5"),
            "ollama" => (Protocol::Ollama, "llama3.2"),
            _ => return Err(ModelError::Config("Unknown brain adapter".into())),
        };
        let header = if matches!(protocol, Protocol::Anthropic) {
            "x-api-key"
        } else {
            "authorization"
        };
        let transport = Transport::new(profile.endpoint_url()?, api_key, header)?;
        if transport.websocket() {
            return Err(ModelError::Config(
                "Chat completion requires an HTTP endpoint".into(),
            ));
        }
        let is_gemini = matches!(profile.adapter.as_str(), "gemini" | "gemini-chat");
        Ok(Self {
            motor,
            protocol,
            is_gemini,
            long_horizon: false,
            transport,
            model: profile.model.as_deref().unwrap_or(model).to_owned(),
            transcripts: Arc::default(),
        })
    }

    pub(super) fn with_long_horizon(mut self, enabled: bool) -> Self {
        self.long_horizon = enabled;
        self
    }

    async fn complete(
        &self,
        messages: &[Value],
        turn: &[Value],
        events: &Events<BrainEvent>,
    ) -> Result<Reply, ModelError> {
        let mut combined_messages: Vec<Value> = Vec::with_capacity(messages.len() + turn.len() + 1);
        if self.is_gemini {
            let system_prompt = if self.motor == super::MotorMode::Grounded {
                GEMINI_GROUNDED_SYSTEM_PROMPT
            } else {
                GEMINI_DIRECT_SYSTEM_PROMPT
            };
            let full_system = if self.long_horizon {
                format!(
                    "{system_prompt}\n[LONG-HORIZON MODE ACTIVE]: Do NOT quit after 1 step or while a game/loading/diving/score animation is playing! Call wait(ms=1500) to capture the fresh post-animation screen, keep playing round after round or completing every step until the full goal ends, and never click the same dead coordinates twice."
                )
            } else {
                system_prompt.to_owned()
            };
            combined_messages.push(json!({
                "role": "system",
                "content": full_system
            }));
        }
        combined_messages.extend(messages.iter().cloned());
        combined_messages.extend(turn.iter().cloned());
        let mut payload = json!({
            "model":self.model, "stream":true,
            "messages":combined_messages,
        });
        if let Protocol::DeepSeek(mode) = &self.protocol {
            mode.configure(&mut payload);
        }
        if let Protocol::OpenAI {
            effort: Some(effort),
        } = &self.protocol
        {
            payload["reasoning_effort"] = json!(effort);
        }
        let mut declarations = tools::chat_declarations(self.motor);
        if self.is_gemini {
            // Keep `wait` enabled (capped to 4s + auto post-wait screenshot in work.rs) so
            // long-horizon games & SPA animations can settle instead of misclicking or quitting!
            // Add native aspect-corrected freehand/geometric `draw` tool for instant 1-call drawing.
            declarations.push(tools::gemini_draw_declaration());
            // Expose Gemini's native `box_2d: [ymin, xmin, ymax, xmax]` (0..1000) directly inside
            // target schemas so Gemini 4 executes pixel-accurate clicks in ONE call (0ms motor latency).
            let box_2d_schema = json!({
                "type": "array",
                "description": "Preferred fast native Gemini bounding box [ymin, xmin, ymax, xmax] as integers 0..1000 tightly bounding the exact clickable control.",
                "items": { "type": "integer", "minimum": 0, "maximum": 1000 }
            });
            for decl in &mut declarations {
                if let Some(props) = decl
                    .pointer_mut("/parameters/properties")
                    .and_then(Value::as_object_mut)
                {
                    for field in ["target", "from", "to"] {
                        if let Some(t_props) = props
                            .get_mut(field)
                            .and_then(|v| v.get_mut("properties"))
                            .and_then(Value::as_object_mut)
                        {
                            t_props.insert("box_2d".into(), box_2d_schema.clone());
                        }
                        if let Some(t_obj) = props.get_mut(field).and_then(Value::as_object_mut) {
                            t_obj.remove("required");
                        }
                    }
                }
            }
        }
        let request = match self.protocol {
            Protocol::Anthropic => anthropic::request(&self.transport, payload, declarations),
            _ => {
                payload["tools"] = Value::Array(
                    declarations
                        .into_iter()
                        .map(|f| json!({"type":"function","function":f}))
                        .collect(),
                );
                let path = if matches!(self.protocol, Protocol::Ollama) {
                    "/api/chat"
                } else {
                    "/chat/completions"
                };
                self.transport.post(path).json(&payload)
            }
        };
        let mut records = Records::send(request).await?;
        let mut reply = Reply::default();
        while let Some(record) = records.next().await? {
            let offset = reply.text.len();
            let complete = match self.protocol {
                Protocol::Anthropic => anthropic::absorb(&mut reply, &record)?,
                Protocol::Ollama => ollama::absorb(&mut reply, &record)?,
                _ => openai_compat::absorb_with_mode(&mut reply, &record, self.is_gemini)?,
            };
            if reply.text.len() > offset {
                events
                    .emit(BrainEvent::TextDelta(reply.text[offset..].to_owned()))
                    .await?;
            }
            if complete {
                return Ok(reply);
            }
        }
        if records.done && (!reply.text.is_empty() || !reply.calls.is_empty()) {
            return Ok(reply);
        }
        Err(ModelError::Protocol(
            "Chat stream ended before completion".into(),
        ))
    }

    async fn respond(
        &self,
        ctx: &Ctx,
        history: &mut Transcript,
        mut turn: Vec<Value>,
        scene: tools::Scene,
        has_new_image: bool,
        events: &Events<BrainEvent>,
    ) -> Result<(), ModelError> {
        let pruned = has_new_image.then(|| {
            let mut messages = history.messages.clone();
            self.protocol.prune_images(&mut messages);
            messages
        });
        let mut prior = pruned.as_deref().unwrap_or(&history.messages);
        // A completed Anthropic tool result already occupies the next user slot.
        // Stage the replacement until the provider reply passes validation.
        if matches!(self.protocol, Protocol::Anthropic)
            && let Some((last, rest)) = prior.split_last()
            && last["role"] == "user"
            && let Some(first) = turn.first_mut()
            && first["role"] == "user"
        {
            let mut blocks = last["content"]
                .as_array()
                .ok_or_else(invalid_response)?
                .clone();
            match first["content"].take() {
                Value::Array(parts) => blocks.extend(parts),
                Value::String(text) => blocks.push(json!({"type":"text","text":text})),
                _ => return Err(invalid_response()),
            }
            first["content"] = Value::Array(blocks);
            prior = rest;
        }
        let prior_len = prior.len();
        let mut turn = turn;
        let mut retries = 0usize;
        let (assistant, calls, updates, finish_rule) = loop {
            let reply = self.complete(prior, &turn, events).await?;
            let mut calls: Vec<Call> = reply.calls.into_values().collect();
            if self.is_gemini {
                // Allow fast multi-step Skydive batches (up to 16 chained actions!) in ONE turn:
                // - Search/form sequences: [click(box_2d), Ctrl+A, text, Enter]
                // - Multi-stroke drawing/canvas sequences: [click(Oval), drag, click(Line), drag, ...]
                // Trim only after navigation (`semantic_action`) or beyond 16 actions so page loads
                // always get a fresh screenshot before acting on the new page.
                if calls.len() > 1 {
                    let mut keep = 1usize;
                    let is_nav = matches!(calls[0].name.as_str(), "semantic_action" | "wait");
                    if !is_nav {
                        for next in &calls[1..] {
                            if keep < 16
                                && matches!(
                                    next.name.as_str(),
                                    "click" | "drag" | "move" | "scroll" | "text" | "key"
                                )
                            {
                                keep += 1;
                            } else if keep < 16 && next.name == "wait" {
                                // Allow a trailing `wait` (e.g. `[click(DESCEND), wait(1500)]`) so
                                // animations settle in ONE turn, then stop to inspect fresh UI.
                                keep += 1;
                                break;
                            } else {
                                break;
                            }
                        }
                    }
                    if keep < calls.len() {
                        crate::session_log::record(
                            "hydrogen_batch_trimmed",
                            json!({
                                "kept": keep,
                                "first": calls[0].name,
                                "dropped_count": calls.len() - keep,
                            }),
                        );
                        calls.truncate(keep);
                    }
                }
                if history.turn_steps >= MAX_AUTONOMOUS_STEPS && !calls.is_empty() {
                    crate::session_log::record(
                        "hydrogen_step_limit",
                        json!({ "steps": history.turn_steps }),
                    );
                    calls.clear();
                }
                let mut seen_ids = std::collections::HashSet::new();
                for (index, call) in calls.iter_mut().enumerate() {
                    if call.id.is_empty() || !seen_ids.insert(call.id.clone()) {
                        let generated =
                            format!("gcall_{}_{}_{}", ctx.generation_id, history.seq + 1, index);
                        seen_ids.insert(generated.clone());
                        call.id = generated;
                    }
                    if call.arguments.trim().is_empty() {
                        call.arguments = "{}".into();
                    }
                    if let Ok(mut parsed) = serde_json::from_str::<Value>(&call.arguments) {
                        if call.name == "draw" {
                            tools::normalize_gemini_draw(&mut parsed, history.last_aspect);
                        } else {
                            tools::normalize_gemini_call(&call.name, &mut parsed);
                        }
                        call.arguments = parsed.to_string();
                    }
                }
            }
            let mut normalized_reply = Reply {
                text: reply.text,
                reasoning: reply.reasoning,
                calls: calls
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (i as u64, Call {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        arguments: c.arguments.clone(),
                        extra_content: c.extra_content.clone(),
                    }))
                    .collect(),
            };
            let mut assistant = match self.protocol {
                Protocol::Anthropic => anthropic::assistant(&normalized_reply)?,
                Protocol::Ollama => ollama::assistant(&normalized_reply)?,
                _ => openai_compat::assistant(&normalized_reply),
            };
            if let Protocol::DeepSeek(mode) = &self.protocol {
                mode.remember(&mut assistant, normalized_reply.reasoning.take())?;
            }
            // Validate the whole batch before publishing any action. Indices, not
            // network fragment order, define the serialized command order.
            let mut updates = Vec::<Update>::new();
            let mut finish_rule = FinishOnSuccess::Never;
            let mut batch_error: Option<(usize, ModelError)> = None;
            for (index, call) in calls.iter().enumerate() {
                if call.id.is_empty() || calls[..index].iter().any(|prior| prior.id == call.id) {
                    return Err(invalid_response());
                }
                match call
                    .args()
                    .and_then(|args| tools::chat_update(&call.name, args))
                {
                    Ok((update, finish)) => {
                        if self.is_gemini {
                            crate::session_log::record(
                                "hydrogen_tool_call",
                                serde_json::json!({
                                    "name": call.name,
                                    "args": call.arguments,
                                }),
                            );
                        }
                        updates.push(update);
                        // For fast single-step Gemini actions (!long_horizon), honor finish_on_success
                        // on the final call in a batch so we skip the wasted 2.5s post-action summary call!
                        if (!self.is_gemini && calls.len() == 1)
                            || (self.is_gemini && !self.long_horizon && index + 1 == calls.len())
                        {
                            finish_rule = finish;
                        }
                    }
                    Err(err) => {
                        batch_error = Some((index, err));
                        break;
                    }
                }
            }
            if let Some((bad_idx, err)) = batch_error {
                if self.is_gemini && retries < 2 {
                    retries += 1;
                    turn.push(assistant);
                    for (idx, call) in calls.iter().enumerate() {
                        let hint = if self.motor == super::MotorMode::Grounded {
                            "Retry with target={\"query\":\"exact visible UI element label\"}."
                        } else {
                            "Retry with valid normalized [0,1] point coordinates like {\"point\":{\"x\":0.5,\"y\":0.5}}."
                        };
                        let msg = if idx == bad_idx {
                            format!(
                                "{{\"error\":{:?},\"hint\":{:?}}}",
                                err.to_string(),
                                hint
                            )
                        } else {
                            "{\"error\":\"Skipped due to another invalid tool call in the same batch. Retry.\"}".into()
                        };
                        turn.push(json!({"role":"tool","tool_call_id":call.id,"content":msg}));
                    }
                    continue;
                }
                return Err(err);
            }
            break (assistant, calls, updates, finish_rule);
        };
        history.scene = scene;
        if let Some(pruned) = pruned {
            history.messages = pruned;
        }
        history.messages.truncate(prior_len);
        history.messages.extend(turn);
        history.messages.push(assistant);
        history.pending = calls;
        history.finish_rule = finish_rule;
        history.results.clear();
        if history.pending.is_empty() {
            history.completed = history.messages.len();
            events.emit(BrainEvent::Finished).await?;
        } else {
            history.turn_steps = history.turn_steps.saturating_add(1);
            for (idx, (call, update)) in history.pending.iter().zip(updates).enumerate() {
                let mut ev = history
                    .scene
                    .event(ctx, &mut history.seq, call.id.clone(), update);
                // Trailing actions inside a planned Skydive multi-action burst (e.g.
                // click -> text -> Enter, or multi-stroke Paint drawing) run back-to-back on the
                // current live canvas without triggering `Stale observation` after step 0 refreshes.
                if self.is_gemini
                    && idx > 0
                    && matches!(
                        call.name.as_str(),
                        "click" | "drag" | "move" | "scroll" | "text" | "key"
                    )
                    && let BrainEvent::Update { envelope, .. } = &mut ev
                {
                    envelope.observation_id = None;
                }
                events.emit(ev).await?;
            }
        }
        Ok(())
    }
}

impl Brain for Chat {
    fn open(&self, ctx: Ctx, input: Input<BrainInput>) -> Output<BrainEvent> {
        let client = self.clone();
        output(ctx.clone(), move |events| async move {
            let session = client
                .transcripts
                .sessions
                .lock()
                .await
                .entry(ctx.session_id.clone())
                .or_default()
                .clone();
            let mut input = Box::pin(input.peekable());
            let mut screen = None;
            let mut after_finish = false;
            while let Some(item) = input.next().await {
                tokio::task::consume_budget().await;
                let mut history = session.lock().await;
                history.enter(ctx.generation_id)?;
                let mut turn = match item {
                    BrainInput::Observation {
                        observation,
                        scene_revision,
                    } => {
                        screen = Some((observation, scene_revision));
                        continue;
                    }
                    BrainInput::Text(text) => {
                        if !history.pending.is_empty() {
                            return Err(ModelError::Protocol("Missing tool results".into()));
                        }
                        history.turn_steps = 0;
                        vec![json!({"role":"user","content":text})]
                    }
                    BrainInput::ToolResult { command_id, result } => {
                        match history.tool_results(
                            &client.protocol,
                            client.is_gemini,
                            client.long_horizon,
                            command_id,
                            result,
                        )? {
                            AfterTools::Pending => continue,
                            AfterTools::Respond(answers) => answers,
                            AfterTools::Finished => {
                                screen = None;
                                after_finish = true;
                                events.emit(BrainEvent::Finished).await?;
                                continue;
                            }
                        }
                    }
                    BrainInput::Audio(_) => {
                        return Err(ModelError::Config(
                            "Transcribe audio before sending it to a chat model".into(),
                        ));
                    }
                };
                // A cached frame can belong to an earlier result or a finished turn.
                let finished = std::mem::take(&mut after_finish);
                if screen.is_none() || history.pending.len() > 1 || finished {
                    for _ in 0..MAX_COALESCED_OBSERVATIONS {
                        let Some(Some(BrainInput::Observation { .. })) =
                            input.as_mut().peek().now_or_never()
                        else {
                            break;
                        };
                        if let Some(BrainInput::Observation {
                            observation,
                            scene_revision,
                        }) = input.next().await
                        {
                            screen = Some((observation, scene_revision));
                        }
                    }
                }
                let mut scene = history.scene;
                let has_new_image = screen.is_some();
                if let Some((o, revision)) = screen.take() {
                    scene.observation_id = Some(o.observation_id);
                    scene.revision = revision;
                    if o.bounds.height > 0 {
                        history.last_aspect =
                            f64::from(o.bounds.width) / f64::from(o.bounds.height);
                    }
                    let limit = if client.is_gemini {
                        if client.long_horizon { 1536 } else { 1280 }
                    } else {
                        client.protocol.image_limit()
                    };
                    let (image, caption) = if client.is_gemini {
                        let caption = media::screen_context(
                            &o,
                            Some((history.turn_steps + 1, MAX_AUTONOMOUS_STEPS)),
                        );
                        let image = media::jpeg_with_cursor(
                            o.frame,
                            limit,
                            o.pointer.map(|p| p.point),
                        )
                        .await?;
                        (image, Some(caption))
                    } else {
                        (media::jpeg(o.frame, limit).await?, None)
                    };
                    client.protocol.attach_image(&mut turn, image, caption)?;
                }
                client
                    .respond(&ctx, &mut history, turn, scene, has_new_image, &events)
                    .await?;
            }
            Ok(())
        })
    }
}
