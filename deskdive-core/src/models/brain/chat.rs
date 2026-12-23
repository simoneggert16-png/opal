//! One request per user turn or completed group of tool results. A new client
//! owns its own history, so switching provider or thinking mode cannot mix turns.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};

use futures::{FutureExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{
    Brain, BrainEvent, BrainInput, Ctx, Input, ModelError, Output, ProfileConfig, anthropic,
    chess_engine, deepseek, media, ollama, openai_compat, tools,
    transport::{Events, Records, Transport, invalid_response, output},
};
use crate::{
    control::{Action, Evidence, ResultMsg, Update},
    desktop::NormPoint,
    models::{Target, Verdict},
};
use tools::FinishOnSuccess;

const MAX_COALESCED_OBSERVATIONS: usize = 64;
const MAX_AUTONOMOUS_STEPS: usize = 180;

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
9. LONG-HORIZON, GAMES & MULTI-ROUND AUTONOMY (Chess, Krillion, etc.): When playing a game or executing a multi-step/multi-round goal, NEVER stop after 1 move or while an animation/opponent think is running! KEEP PLAYING continuously move after move / round after round until the game actually ends (checkmate/draw/game over) or the user interrupts!
   - CHESS MASTERY (`chess_play`): On ANY chess site (Lichess, Chess.com, etc.), ALWAYS call `[chess_play(moves=\"...\", board_box=[ymin, xmin, ymax, xmax], bottom_color=\"white\"|\"black\"), wait(ms=1200)]` in the SAME turn instead of guessing moves manually! `chess_play` runs Opal's built-in ~2200 Elo PeSTO + Alpha-Beta + Quiescence chess engine and drags the exact piece pixel-perfectly. Read the move list from the right notation panel (English `Nf6`, German `Sf6`, or figurine `♞f6` all work — or pass `append: true` with just the opponent's newest reply move, or `fen` if move 1 scrolled off!). Measure `board_box` tightly around ONLY the 8x8 board squares! After `wait(ms=1200)`, inspect the fresh screenshot, read the opponent's reply, and IMMEDIATELY call `[chess_play(...), wait(ms=1200)]` again until checkmate/draw/resignation!
   - TRIVIA / WORD GAMES (e.g. Krillion): Play ALL rounds (e.g. all 5 dives of Krillion) continuously until the final score/results summary screen appears — NEVER stop after round 1 or 2! Call `wait(ms=1500)` during loading/diving/reveal animations, read the new category carefully, batch `[click(input), text(\"...\"), key([\"Enter\"]), wait(ms=2200)]` in ONE turn, pick genuinely rare but 100% real, valid, well-documented answers (never made-up names, never mainstream top-10 clichés!). If an answer is rejected, immediately clear and submit another valid rare answer via `[click(input), key([\"Ctrl\",\"a\"]), text(\"...\"), key([\"Enter\"]), wait(ms=2000)]`. After the score reveal, click Next/Continue/Dive Deeper + `wait(ms=1500)` and KEEP PLAYING until the game truly ends! If a click did not advance the screen, never click the exact same pixel again — inspect carefully or use `target={\"query\":\"exact visible button label\"}`.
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
9. LONG-HORIZON, GAMES & MULTI-ROUND AUTONOMY (Chess, Krillion, etc.): When playing a game or executing a multi-step/multi-round goal, NEVER stop after 1 move or while an animation/opponent think is running! KEEP PLAYING continuously move after move / round after round until the game actually ends (checkmate/draw/game over) or the user interrupts!
   - CHESS MASTERY (`chess_play`): On ANY chess site (Lichess, Chess.com, etc.), ALWAYS call `[chess_play(moves=\"...\", board_box=[ymin, xmin, ymax, xmax], bottom_color=\"white\"|\"black\"), wait(ms=1200)]` in the SAME turn instead of guessing moves manually! `chess_play` runs Opal's built-in ~2200 Elo PeSTO + Alpha-Beta + Quiescence chess engine and drags the exact piece pixel-perfectly. Read the move list from the right notation panel (English `Nf6`, German `Sf6`, or figurine `♞f6` all work — or pass `append: true` with just the opponent's newest reply move, or `fen` if move 1 scrolled off!). Measure `board_box` tightly around ONLY the 8x8 board squares! After `wait(ms=1200)`, inspect the fresh screenshot, read the opponent's reply, and IMMEDIATELY call `[chess_play(...), wait(ms=1200)]` again until checkmate/draw/resignation!
   - TRIVIA / WORD GAMES (e.g. Krillion): Play ALL rounds (e.g. all 5 dives of Krillion) continuously until the final score/results summary screen appears — NEVER stop after round 1 or 2! Call `wait(ms=1500)` during loading/diving/reveal animations, read the new category carefully, batch `[click(input), text(\"...\"), key([\"Enter\"]), wait(ms=2200)]` in ONE turn, pick genuinely rare but 100% real, valid, well-documented answers (never made-up names, never mainstream top-10 clichés!). If an answer is rejected, immediately clear and submit another valid rare answer via `[click(input), key([\"Ctrl\",\"a\"]), text(\"...\"), key([\"Enter\"]), wait(ms=2000)]`. After the score reveal, click Next/Continue/Dive Deeper + `wait(ms=1500)` and KEEP PLAYING until the game truly ends! If a click did not advance the screen, never click the exact same pixel again — inspect carefully or use `target={\"query\":\"exact visible button label\"}`.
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
    chess_pos: Option<super::chess_engine::Position>,
    chess_moves_san: Vec<String>,
    chess_notes: HashMap<String, Value>,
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
        let extra_chess_note = self.chess_notes.remove(&id);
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
                let mut obj = json!({
                    "status": "executed",
                    "observation_id": observation_id,
                    "elapsed_ms": elapsed.as_millis(),
                    "note": note
                });
                if let Some(chess) = extra_chess_note {
                    obj["chess_engine"] = chess;
                }
                obj
            }
            other => {
                let mut val = media::tool_result(other);
                if let Some(chess) = extra_chess_note
                    && let Some(map) = val.as_object_mut()
                {
                    map.insert("chess_engine".into(), chess);
                }
                val
            }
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
                    "{system_prompt}\n[LONG-HORIZON AUTONOMOUS MODE ACTIVE]: NEVER quit after 1 move or while an opponent/game/animation is running! Keep playing continuously move after move / round after round until the game truly finishes (checkmate, draw, resignation, or game over) or the user interrupts! For chess (Lichess/Chess.com), ALWAYS pair `[chess_play(...), wait(ms=1200)]` in ONE turn so Opal's ~2200 Elo engine plays strong moves continuously and automatically waits for the opponent's reply. Never click the same dead coordinates twice."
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
            declarations.push(tools::gemini_chess_play_declaration());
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
                                    "click" | "drag" | "move" | "scroll" | "text" | "key" | "chess_play"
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
            let mut batch_chess_notes: Vec<(String, Value)> = Vec::new();
            let mut next_chess_state: Option<(super::chess_engine::Position, Vec<String>)> = None;
            for (index, call) in calls.iter().enumerate() {
                if call.id.is_empty() || calls[..index].iter().any(|prior| prior.id == call.id) {
                    return Err(invalid_response());
                }
                if self.is_gemini && call.name == "chess_play" {
                    let prev_pos = next_chess_state
                        .as_ref()
                        .map(|(p, _)| *p)
                        .or(history.chess_pos);
                    let prev_sans = next_chess_state
                        .as_ref()
                        .map(|(_, s)| s.clone())
                        .unwrap_or_else(|| history.chess_moves_san.clone());
                    match call
                        .args()
                        .and_then(|args| resolve_chess_play_args(args, prev_pos, prev_sans))
                    {
                        Ok(resolved) => match execute_chess_play(resolved).await {
                            Ok((update, note, updated_state)) => {
                                if let Some(st) = updated_state {
                                    next_chess_state = Some(st);
                                }
                                batch_chess_notes.push((call.id.clone(), note));
                                updates.push(update);
                                continue;
                            }
                            Err(err) => {
                                batch_error = Some((index, err));
                                break;
                            }
                        },
                        Err(err) => {
                            batch_error = Some((index, err));
                            break;
                        }
                    }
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
                        let hint = if call.name == "chess_play" {
                            "Re-read the exact visible move list on screen carefully (e.g. '1. e4 Nf6 2. e5 Nd5'), or pass `append: true` with just the opponent's latest move, or pass a valid `fen` string, and retry chess_play."
                        } else if self.motor == super::MotorMode::Grounded {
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
            if let Some((pos, sans)) = next_chess_state {
                history.chess_pos = Some(pos);
                history.chess_moves_san = sans;
            }
            for (cid, note) in batch_chess_notes {
                history.chess_notes.insert(cid, note);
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
                        "click" | "drag" | "move" | "scroll" | "text" | "key" | "wait" | "chess_play"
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
                        history.chess_pos = None;
                        history.chess_moves_san.clear();
                        history.chess_notes.clear();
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

struct ChessPlayRequest {
    pos: chess_engine::Position,
    sans: Vec<String>,
    board_box: [f64; 4],
    white_at_bottom: bool,
    our_side: i8,
}

fn resolve_chess_play_args(
    args: Value,
    prev_pos: Option<chess_engine::Position>,
    prev_sans: Vec<String>,
) -> Result<ChessPlayRequest, ModelError> {
    let invalid = |msg: String| ModelError::Protocol(format!("chess_play: {msg}"));
    let bbox_arr = args
        .get("board_box")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 4)
        .ok_or_else(|| invalid("board_box must be [ymin, xmin, ymax, xmax]".into()))?;
    let mut board_box = [0.0f64; 4];
    for (i, v) in bbox_arr.iter().enumerate() {
        board_box[i] = v
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| invalid(format!("board_box[{i}] must be a number")))?;
    }
    if board_box[2] <= board_box[0] || board_box[3] <= board_box[1] {
        return Err(invalid(
            "board_box must have ymax > ymin and xmax > xmin".into(),
        ));
    }

    let bottom_color = args
        .get("bottom_color")
        .and_then(Value::as_str)
        .unwrap_or("white")
        .to_ascii_lowercase();
    let white_at_bottom = bottom_color != "black";
    let our_color = args
        .get("our_color")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| bottom_color.clone());
    let our_side = if our_color == "black" { -1 } else { 1 };

    let append = args.get("append").and_then(Value::as_bool).unwrap_or(false);
    let fen = args
        .get("fen")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let moves_str = args
        .get("moves")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    let (pos, sans) = if let Some(fen_str) = fen {
        let mut p = chess_engine::Position::from_fen(fen_str).map_err(invalid)?;
        let applied = if moves_str.is_empty() {
            Vec::new()
        } else {
            p.apply_moves_str(moves_str).map_err(invalid)?
        };
        (p, applied)
    } else if append && let Some(mut p) = prev_pos {
        let mut s = prev_sans;
        if !moves_str.is_empty() {
            let applied = p.apply_moves_str(moves_str).map_err(invalid)?;
            s.extend(applied);
        }
        (p, s)
    } else {
        let mut fresh = chess_engine::Position::startpos();
        match fresh.apply_moves_str(moves_str) {
            Ok(applied) => (fresh, applied),
            Err(first_err) => {
                // Smart fallback: if the model passed only the opponent's newest move(s)
                // without setting `append: true`, continue seamlessly from our tracked position.
                if let Some(mut p) = prev_pos {
                    let mut s = prev_sans;
                    match p.apply_moves_str(moves_str) {
                        Ok(applied) => {
                            s.extend(applied);
                            (p, s)
                        }
                        Err(_) => return Err(invalid(first_err)),
                    }
                } else {
                    return Err(invalid(first_err));
                }
            }
        }
    };

    Ok(ChessPlayRequest {
        pos,
        sans,
        board_box,
        white_at_bottom,
        our_side,
    })
}

async fn execute_chess_play(
    req: ChessPlayRequest,
) -> Result<
    (
        Update,
        Value,
        Option<(chess_engine::Position, Vec<String>)>,
    ),
    ModelError,
> {
    let moves_so_far = req.sans.join(" ");
    let our_color = if req.our_side == 1 { "white" } else { "black" };
    match req.pos.status() {
        chess_engine::GameStatus::Ongoing => {}
        chess_engine::GameStatus::Checkmate { winner } => {
            let we_won = winner == our_color;
            let outcome_for_us = if we_won {
                format!("WE ({our_color}) WON by checkmate!")
            } else {
                format!("WE ({our_color}) LOST — {winner} checkmated us!")
            };
            return Ok((
                Update::Ready(Action::Inspect { target: None }),
                json!({
                    "game_over": true,
                    "our_color": our_color,
                    "winner": winner,
                    "we_won": we_won,
                    "outcome_for_us": outcome_for_us,
                    "moves_so_far": moves_so_far,
                    "next_instruction": format!("{outcome_for_us} Stop calling tools and report this EXACT outcome honestly to the user (NEVER claim we won if we_won is false!).")
                }),
                Some((req.pos, req.sans)),
            ));
        }
        other => {
            let status_str = format!("{other:?}");
            return Ok((
                Update::Ready(Action::Inspect { target: None }),
                json!({
                    "game_over": true,
                    "our_color": our_color,
                    "we_won": false,
                    "outcome_for_us": format!("DRAW ({status_str})"),
                    "status": status_str,
                    "moves_so_far": moves_so_far,
                    "next_instruction": "The chess game ended in a DRAW! Stop calling tools and announce the draw honestly to the user."
                }),
                Some((req.pos, req.sans)),
            ));
        }
    }

    if req.pos.side != req.our_side {
        return Ok((
            Update::Ready(Action::Wait(Duration::from_millis(1200))),
            json!({
                "status": "waiting_for_opponent",
                "side_to_move": req.pos.side_name(),
                "moves_so_far": moves_so_far,
                "next_instruction": "It is still the opponent's turn — waited 1200ms. Read the opponent's new move on the fresh screenshot and immediately call [chess_play(...), wait(ms=1200)]!"
            }),
            Some((req.pos, req.sans)),
        ));
    }

    let pos_for_search = req.pos;
    let search = tokio::task::spawn_blocking(move || chess_engine::search_best_move(&pos_for_search, 950))
        .await
        .map_err(|e| ModelError::Protocol(format!("chess_play worker failed: {e}")))?
        .map_err(|e| ModelError::Protocol(format!("chess_play search failed: {e}")))?;

    let (fx, fy) = chess_engine::square_to_norm(search.best_move.from, req.board_box, req.white_at_bottom);
    let (tx, ty) = chess_engine::square_to_norm(search.best_move.to, req.board_box, req.white_at_bottom);

    let next_pos = req.pos.make_move(search.best_move);
    let mut next_sans = req.sans;
    next_sans.push(search.san.clone());
    let next_moves_str = next_sans.join(" ");
    let post_status = next_pos.status();
    let game_over_after = post_status != chess_engine::GameStatus::Ongoing;

    crate::session_log::record(
        "chess_engine_move",
        json!({
            "uci": search.uci,
            "san": search.san,
            "score_cp": search.score_cp,
            "depth": search.depth,
            "nodes": search.nodes,
            "elapsed_ms": search.elapsed_ms,
            "from": { "x": fx, "y": fy },
            "to": { "x": tx, "y": ty },
            "game_over_after": game_over_after,
        }),
    );

    let mut note = json!({
        "played_uci": search.uci,
        "played_san": search.san,
        "our_color": our_color,
        "eval_cp": search.score_cp,
        "depth": search.depth,
        "nodes": search.nodes,
        "elapsed_ms": search.elapsed_ms,
        "moves_so_far": next_moves_str,
        "game_over_after_move": game_over_after,
    });
    if game_over_after {
        let outcome_for_us = match post_status {
            chess_engine::GameStatus::Checkmate { winner } if winner == our_color => {
                format!("WE ({our_color}) WON by checkmate!")
            }
            chess_engine::GameStatus::Checkmate { winner } => {
                format!("WE ({our_color}) LOST — {winner} won!")
            }
            _ => format!("DRAW ({post_status:?})"),
        };
        note["post_status"] = json!(format!("{post_status:?}"));
        note["outcome_for_us"] = json!(outcome_for_us);
        note["next_instruction"] = json!(format!(
            "{outcome_for_us} Confirm on the screenshot, then stop calling tools and announce this exact result honestly to the user."
        ));
    } else if search.best_move.promo != 0 {
        note["promotion_target"] = json!({ "x": tx, "y": ty });
        note["next_instruction"] = json!(
            "A pawn promotion drag was executed! On the next screenshot, if a promotion popup is open, click the Queen at promotion_target, then read the opponent's reply and continue calling [chess_play(...), wait(ms=1200)]!"
        );
    } else {
        note["next_instruction"] = json!(
            "Piece dragged cleanly. Look at the fresh screenshot to read the opponent's reply move, then IMMEDIATELY call [chess_play(moves=\"<moves_so_far> <opponent_reply>\", board_box=..., bottom_color=...), wait(ms=1200)] to keep playing autonomously until the game ends! Do NOT stop!"
        );
    }

    let update = Update::Ready(Action::Drag {
        from: Target::Point(NormPoint { x: fx, y: fy }),
        to: Target::Point(NormPoint { x: tx, y: ty }),
    });
    Ok((update, note, Some((next_pos, next_sans))))
}
