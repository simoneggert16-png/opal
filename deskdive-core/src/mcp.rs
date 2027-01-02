//! Line-delimited JSON-RPC. Only the transport writes to stdout.
use std::collections::VecDeque;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{self, AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use crate::{
    control::{
        self, Action, ControlError, ControlHandle, ControlStatus, Envelope, ResultMsg,
        SessionState, Update,
    },
    desktop::{CaptureRequest, NormPoint, Observation},
    models::Target,
    overlay::OverlayShape,
    ui_copy::ERR_MCP_BLOCKED,
};

const MAX_FRAME_BYTES: usize = 1_048_576;
const MAX_SHAPES: usize = 64;
const MAX_LABEL_BYTES: usize = 512;
const MAX_TEXT_BYTES: usize = 4096;
const MAX_RADIUS_PX: f64 = 10_000.0;
const MAX_CLICK_COUNT: u8 = 5;
const MAX_WAIT_DURATION: Duration = Duration::from_millis(10_000);
const MAX_KEY_CHORD_LEN: usize = 8;
const MAX_KEY_NAME_BYTES: usize = 64;
const MAX_QUERY_BYTES: usize = 512;
const MAX_WAIT_FOR_TIMEOUT_MS: u64 = 10_000;
const MAX_PRESS_HOLD_MS: u64 = 3_000;
const MAX_SEMANTIC_TARGET_BYTES: usize = 2048;
const MAX_SEMANTIC_EFFECT_BYTES: usize = 512;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP is unavailable")]
    Unavailable,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Control(#[from] ControlError),
}

/// All desktop requests go through the owner. Stdout is reserved for JSON-RPC.
pub async fn serve_stdio(control: ControlHandle) -> Result<(), McpError> {
    serve_rw(control, BufReader::new(io::stdin()), io::stdout()).await
}

enum Packet {
    Request(Value),
    Response(Value),
}

impl Packet {
    fn calls(&self, tool: &str) -> bool {
        matches!(self, Packet::Request(value)
            if value["method"] == "tools/call" && value["params"]["name"] == tool)
    }
}

enum ReadOutcome {
    Eof,
    Frame,
    TooLarge,
}

/// Cancel-safe bounded line reader. Preserves partial line bytes and overflow
/// state across `tokio::select!` cancellations so mid-line preemption never
/// corrupts frame boundaries or allocates unbounded memory.
async fn read_bounded_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    oversized: &mut bool,
) -> io::Result<ReadOutcome> {
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            if *oversized {
                *oversized = false;
                line.clear();
                return Ok(ReadOutcome::TooLarge);
            }
            if line.is_empty() {
                return Ok(ReadOutcome::Eof);
            }
            return Ok(ReadOutcome::Frame);
        }
        if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            let take = nl + 1;
            if *oversized || line.len().saturating_add(take) > MAX_FRAME_BYTES {
                reader.consume(take);
                line.clear();
                *oversized = false;
                return Ok(ReadOutcome::TooLarge);
            }
            line.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(ReadOutcome::Frame);
        }
        let len = buf.len();
        if *oversized || line.len().saturating_add(len) > MAX_FRAME_BYTES {
            *oversized = true;
            line.clear();
        } else {
            line.extend_from_slice(buf);
        }
        reader.consume(len);
    }
}

fn frame_too_large_packet() -> Packet {
    Packet::Response(json!({
        "jsonrpc": "2.0",
        "id": null,
        "error": error(-32600, "Request frame too large"),
    }))
}

/// Run the stdio protocol on any pair of asynchronous streams.
pub async fn serve_rw(
    control: ControlHandle,
    mut reader: impl AsyncBufRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
) -> Result<(), McpError> {
    let mut line = Vec::new();
    let mut oversized = false;
    let mut queued = VecDeque::<Packet>::new();
    let mut eof = false;
    loop {
        let packet = match queued.pop_front() {
            Some(packet) => packet,
            None if eof => break,
            None => match read_bounded_line(&mut reader, &mut line, &mut oversized).await? {
                ReadOutcome::Eof => break,
                ReadOutcome::Frame => decode(&mut line),
                ReadOutcome::TooLarge => frame_too_large_packet(),
            },
        };
        // Keep ordinary requests and responses ordered. A stop must still reach
        // the owner while a slow action or capture is waiting on the same pipe.
        let active = frame(&control, packet);
        tokio::pin!(active);
        let response = loop {
            tokio::select! {
                biased;
                response = &mut active => break response,
                read = read_bounded_line(&mut reader, &mut line, &mut oversized), if !eof && queued.len() < 32 => {
                    let mut next = match read? {
                        ReadOutcome::Eof => { eof = true; continue; }
                        ReadOutcome::Frame => decode(&mut line),
                        ReadOutcome::TooLarge => frame_too_large_packet(),
                    };
                    if next.calls("session_stop")
                        && !matches!(control.status().await?.state, SessionState::Paused | SessionState::Terminated | SessionState::Editing)
                        && !queued.iter().any(|r| r.calls("session_resume")) {
                        let Some(reply) = frame(&control, next).await else { continue; };
                        next = Packet::Response(reply);
                    }
                    queued.push_back(next);
                }
            }
        };
        if let Some(response) = response {
            let mut encoded = serde_json::to_vec(&response)?;
            encoded.push(b'\n');
            writer.write_all(&encoded).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

fn decode(line: &mut Vec<u8>) -> Packet {
    let request = match serde_json::from_slice(line) {
        Ok(value) => Packet::Request(value),
        Err(_) => {
            Packet::Response(json!({"jsonrpc":"2.0","id":null,"error":error(-32700,"Parse error")}))
        }
    };
    line.clear();
    request
}

fn error(code: i32, message: impl Into<String>) -> Value {
    json!({"code": code, "message": message.into()})
}

async fn frame(control: &ControlHandle, packet: Packet) -> Option<Value> {
    let request = match packet {
        Packet::Request(request) => request,
        Packet::Response(response) => return Some(response),
    };
    let id = request.get("id");
    let method = request.get("method").and_then(Value::as_str);
    if request["jsonrpc"] != "2.0"
        || method.is_none()
        || id.is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_u64())
    {
        return Some(json!({"jsonrpc":"2.0","id":null,"error":error(-32600,"Invalid Request")}));
    }
    // Notifications carry no id. In particular, never run a fire-and-forget mutation.
    let id = id?;
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let response = match dispatch(control, method?, params).await {
        Ok(result) => json!({"jsonrpc":"2.0", "id":id, "result":result}),
        Err(error) => json!({"jsonrpc":"2.0", "id":id, "error":error}),
    };
    Some(response)
}

async fn dispatch(control: &ControlHandle, method: &str, params: Value) -> Result<Value, Value> {
    if !params.is_object() {
        return Err(error(-32602, "Invalid params"));
    }
    match method {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2024-11-05" | "2025-03-26" | "2025-06-18"))
                .unwrap_or("2025-11-25");
            Ok(json!({
                "protocolVersion":version,
                "capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"deskdive","version":env!("CARGO_PKG_VERSION")}
            }))
        }
        "ping" => Ok(json!({})),
        "tools/call" => call(control, params).await,
        "tools/list" => Ok(json!({"tools":tools()})),
        _ => Err(error(-32601, "Method not found")),
    }
}

fn tools() -> Value {
    let number = json!({"type":"integer","minimum":0});
    let positive = json!({"type":"integer","minimum":1});
    let text = json!({"type":"string"});
    let point = json!({
        "type":"object","required":["x","y"],
        "properties":{"x":{"type":"number","minimum":0,"maximum":1},"y":{"type":"number","minimum":0,"maximum":1}}
    });
    let target = json!({"type":"object","minProperties":1,"maxProperties":1,"additionalProperties":false,
        "properties":{"point":point,"query":{"type":"string","maxLength":MAX_QUERY_BYTES},"node":positive}});
    let rect = json!({"type":"object","required":["x","y","width","height"],
        "properties":{"x":{"type":"integer"},"y":{"type":"integer"},"width":positive,"height":positive}});
    let wait_condition = json!({
        "description":"Either \"change\" or an object with one of text_appears, text_gone, title_contains.",
        "type":["string","object"]
    });
    let envelope = json!({
        "type":"object","required":["session_id","generation_id","seq","command_id","scene_revision"],
        "properties":{"session_id":text,"generation_id":number,"seq":number,"command_id":text,
            "observation_id":{"type":["integer","null"]},"scene_revision":number}
    });
    let circle = json!({"type":"object","required":["center","radius_px"],"properties":{"center":point,"radius_px":{"type":"number","exclusiveMinimum":0,"maximum":MAX_RADIUS_PX}}});
    let box_shape = json!({"type":"object","required":["bounds"],"properties":{"bounds":rect}});
    let arrow =
        json!({"type":"object","required":["from","to"],"properties":{"from":point,"to":point}});
    let label = json!({"type":"object","required":["at","text"],"properties":{"at":point,"text":{"type":"string","maxLength":MAX_LABEL_BYTES}}});
    let shape = json!({"type":"object","minProperties":1,"maxProperties":1,"additionalProperties":false,"properties":{
        "circle":circle,
        "box":box_shape,
        "arrow":arrow,
        "label":label
    }});
    let action = json!({
        "type":"object",
        "description":"Exactly one action key (for stopping or clearing overlays, use session_stop or overlay_annotate with shapes: []).",
        "minProperties":1,
        "maxProperties":1,
        "additionalProperties":false,
        "properties":{
            "text":{"type":"string","maxLength":MAX_TEXT_BYTES,"description":"Type literal text via Unicode injection; this is not a physical key press, so pages may see an empty KeyboardEvent.code. For a real key press (games, shortcut handlers), use key with a single-character chord instead."},
            "key":{"type":"object","description":"Press a real key chord, e.g. {\"chord\":[\"Down\"]} or {\"chord\":[\"s\"]} for a single printable character as a virtual-key press.","required":["chord"],"properties":{"chord":{"type":"array","items":{"type":"string","maxLength":MAX_KEY_NAME_BYTES},"minItems":1,"maxItems":MAX_KEY_CHORD_LEN}}},
            "press_hold":{"type":"object","description":"Hold a single key down for up to 3000ms (cancel-safe release).","required":["key","duration_ms"],"properties":{"key":{"type":"string","minLength":1,"maxLength":MAX_KEY_NAME_BYTES},"duration_ms":{"type":"integer","minimum":1,"maximum":MAX_PRESS_HOLD_MS}}},
            "click":{"type":"object","required":["target","button","count"],"properties":{"target":target,"button":{"type":"string","enum":["left","right","middle"]},"count":{"type":"integer","minimum":1,"maximum":MAX_CLICK_COUNT}}},
            "move":{"type":"object","required":["target"],"properties":{"target":target}},
            "drag":{"type":"object","required":["from","to"],"properties":{"from":target,"to":target}},
            "scroll":{"type":"object","required":["target","delta"],"properties":{"target":target,"delta":{"type":"integer"}}},
            "inspect":{"type":"object","properties":{"target":target}},
            "wait":{"type":"object","required":["secs","nanos"],"properties":{"secs":{"type":"integer","minimum":0,"maximum":10},"nanos":number}},
            "wait_for":{"type":"object","description":"Zero-LLM local watcher for screen change, UIA text, or foreground title.","required":["condition","timeout_ms"],"properties":{"condition":wait_condition,"timeout_ms":{"type":"integer","minimum":1,"maximum":MAX_WAIT_FOR_TIMEOUT_MS},"poll_ms":{"type":"integer","minimum":40,"maximum":250},"roi":rect,"min_change_fraction":{"type":"number","exclusiveMinimum":0,"maximum":1}}},
            "circle":circle,
            "box":box_shape,
            "arrow":arrow,
            "label":label
        }
    });
    let update = json!({"type":"object","minProperties":1,"maxProperties":1,"additionalProperties":false,
        "properties":{"ready":action,"semantic_action":{"type":"object","required":["intent","target","expected_effect"],
            "properties":{"intent":{"type":"string","enum":["open_url","launch_app","focus_window","clipboard_paste","clipboard_paste_files","search_url","ui_interact"],"description":"Native desktop semantic operations."},"target":{"type":"string","maxLength":MAX_SEMANTIC_TARGET_BYTES},"expected_effect":{"type":"string","maxLength":MAX_SEMANTIC_EFFECT_BYTES}}}}});
    let empty = json!({"type":"object","properties":{},"additionalProperties":false});
    json!([
        {"name":"desktop_observe","description":"Capture a PNG and source display geometry without the HUD.","inputSchema":{
            "type":"object","additionalProperties":false,"properties":{"monitor_id":{"type":"string","minLength":1},"max_size":{"type":"array","items":{"type":"integer","minimum":1},"minItems":2,"maxItems":2}}}},
        {"name":"desktop_act","description":"Submit one action or semantic update (provide either action or update, not both). Pass the observed envelope to fence stale actions. Destructive actions require local confirmation.","inputSchema":{
            "type":"object","properties":{"envelope":envelope,"action":action,"update":update},"additionalProperties":false}},
        {"name":"desktop_batch","description":"Execute a fast sequential burst of 1-25 desktop actions in a single roundtrip (~10x faster than single desktop_act calls) and optionally return a fresh post-batch screenshot in the same response.","inputSchema":{
            "type":"object","required":["actions"],"properties":{"envelope":envelope,"actions":{"type":"array","minItems":1,"maxItems":25,"items":action},"observe_after":{"type":"object","additionalProperties":false,"properties":{"monitor_id":{"type":"string","minLength":1},"max_size":{"type":"array","items":{"type":"integer","minimum":1},"minItems":2,"maxItems":2}}}},"additionalProperties":false}},
        {"name":"overlay_annotate","description":"Append shapes on the captured desktop. An empty list clears the canvas.","inputSchema":{
            "type":"object","properties":{"envelope":envelope,"base_revision":number,"shapes":{"type":"array","maxItems":MAX_SHAPES,"items":shape}},"required":["shapes"],"additionalProperties":false}},
        {"name":"session_status","description":"Read the current session state and revision counters.","inputSchema":empty},
        {"name":"session_resume","description":"Explicitly resume a paused or stopped session.","inputSchema":empty},
        {"name":"session_stop","description":"Stop automation, release held input and flush audio.","inputSchema":empty}
    ])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Act {
    envelope: Option<Envelope>,
    action: Option<Action>,
    update: Option<Update>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchAct {
    envelope: Option<Envelope>,
    actions: Vec<Action>,
    observe_after: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotate {
    envelope: Option<Envelope>,
    base_revision: Option<u64>,
    shapes: Vec<OverlayShape>,
}

fn validate_point(p: NormPoint) -> Result<(), Value> {
    if !p.x.is_finite() || !p.y.is_finite() || !(0.0..=1.0).contains(&p.x) || !(0.0..=1.0).contains(&p.y) {
        return Err(error(-32602, "Point coordinates must be finite values in 0..=1"));
    }
    Ok(())
}

fn validate_target(target: &Target) -> Result<(), Value> {
    match target {
        Target::Point(p) => validate_point(*p),
        Target::Query(q) => {
            if q.len() > MAX_QUERY_BYTES {
                return Err(error(-32602, "Target query exceeds maximum length"));
            }
            Ok(())
        }
        Target::Node(id) => {
            if *id == 0 {
                return Err(error(-32602, "Target node ID must be >= 1"));
            }
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SemanticSelection {
    has_node_target: bool,
    has_point_target: bool,
    node_ids: Vec<u64>,
}

fn inspect_semantic_selection(action: &Action) -> SemanticSelection {
    let mut sel = SemanticSelection {
        has_node_target: false,
        has_point_target: false,
        node_ids: Vec::new(),
    };
    let mut record = |t: &Target| match t {
        Target::Node(id) => {
            sel.has_node_target = true;
            sel.node_ids.push(*id);
        }
        Target::Point(_) => sel.has_point_target = true,
        Target::Query(_) => {}
    };
    match action {
        Action::Click { target, .. }
        | Action::Move { target }
        | Action::Scroll { target, .. } => record(target),
        Action::Drag { from, to } => {
            record(from);
            record(to);
        }
        Action::Inspect {
            target: Some(target),
        } => record(target),
        _ => {}
    }
    sel
}

#[cfg(test)]
fn resolve_node_targets_and_rect(
    action: &Action,
    nodes: &[crate::desktop::SemanticNode],
    screen: crate::desktop::Rect,
    has_last_view: bool,
) -> Result<(SemanticSelection, Option<crate::desktop::Rect>), Value> {
    let sel = inspect_semantic_selection(action);
    if !has_last_view && sel.has_point_target && !sel.has_node_target {
        return Err(error(
            -32602,
            "Capture a screenshot before using normalized point targets",
        ));
    }
    let mut first_rect = None;
    for node_id in &sel.node_ids {
        let node = nodes
            .iter()
            .find(|n| n.node_id == *node_id)
            .ok_or_else(|| error(-32602, format!("Semantic node {node_id} not found")))?;
        if let Some(bounds) = node.bounds
            && bounds.width > 0
            && bounds.height > 0
        {
            let right = bounds.x.saturating_add(bounds.width as i32);
            let bottom = bounds.y.saturating_add(bounds.height as i32);
            let s_right = screen.x.saturating_add(screen.width as i32);
            let s_bottom = screen.y.saturating_add(screen.height as i32);
            let inter_w = right.min(s_right) - bounds.x.max(screen.x);
            let inter_h = bottom.min(s_bottom) - bounds.y.max(screen.y);
            if inter_w > 0 && inter_h > 0 && first_rect.is_none() {
                first_rect = Some(crate::desktop::Rect {
                    x: bounds.x.max(screen.x),
                    y: bounds.y.max(screen.y),
                    width: inter_w as u32,
                    height: inter_h as u32,
                });
            }
        }
    }
    Ok((sel, first_rect))
}

fn validate_shape(shape: &OverlayShape) -> Result<(), Value> {
    match shape {
        OverlayShape::Circle { center, radius_px } => {
            validate_point(*center)?;
            if !radius_px.is_finite() || *radius_px <= 0.0 || *radius_px > MAX_RADIUS_PX {
                return Err(error(-32602, "Circle radius_px must be finite in (0, 10000]"));
            }
            Ok(())
        }
        OverlayShape::Box { bounds } => {
            if bounds.width == 0 || bounds.height == 0 {
                return Err(error(-32602, "Box bounds width and height must be >= 1"));
            }
            Ok(())
        }
        OverlayShape::Arrow { from, to } => {
            validate_point(*from)?;
            validate_point(*to)
        }
        OverlayShape::Label { at, text } => {
            validate_point(*at)?;
            if text.len() > MAX_LABEL_BYTES {
                return Err(error(-32602, "Label text exceeds 512 bytes"));
            }
            Ok(())
        }
    }
}

fn validate_action(action: &Action, in_batch: bool) -> Result<(), Value> {
    match action {
        Action::Stop if in_batch => Err(error(
            -32602,
            "Action::Stop is not allowed inside desktop_batch; use session_stop",
        )),
        Action::Draw { .. } => Err(error(-32602, "Action::Draw is not supported over MCP")),
        Action::Text(text) => {
            if text.len() > MAX_TEXT_BYTES {
                return Err(error(-32602, "Action::Text exceeds 4096 bytes"));
            }
            Ok(())
        }
        Action::Key { chord } => {
            if chord.is_empty() || chord.len() > MAX_KEY_CHORD_LEN {
                return Err(error(-32602, "Key chord must contain 1..=8 keys"));
            }
            if chord.iter().any(|k| k.trim().is_empty() || k.len() > MAX_KEY_NAME_BYTES) {
                return Err(error(-32602, "Invalid key name in chord"));
            }
            Ok(())
        }
        Action::PressHold { key, duration_ms } => {
            if key.trim().is_empty() || key.len() > MAX_KEY_NAME_BYTES {
                return Err(error(-32602, "Invalid key name for press_hold"));
            }
            if *duration_ms == 0 || *duration_ms > MAX_PRESS_HOLD_MS {
                return Err(error(
                    -32602,
                    "press_hold duration_ms must be between 1 and 3000",
                ));
            }
            Ok(())
        }
        Action::Click { target, count, .. } => {
            validate_target(target)?;
            if *count == 0 || *count > MAX_CLICK_COUNT {
                return Err(error(-32602, "Click count must be between 1 and 5"));
            }
            Ok(())
        }
        Action::Move { target } | Action::Scroll { target, .. } => validate_target(target),
        Action::Drag { from, to } => {
            validate_target(from)?;
            validate_target(to)
        }
        Action::Inspect { target } => {
            if let Some(target) = target {
                validate_target(target)?;
            }
            Ok(())
        }
        Action::Wait(duration) => {
            if *duration > MAX_WAIT_DURATION {
                return Err(error(-32602, "Wait duration exceeds 10000ms"));
            }
            Ok(())
        }
        Action::WaitFor {
            condition,
            timeout_ms,
            poll_ms,
            roi,
            min_change_fraction,
        } => {
            if *timeout_ms == 0 || *timeout_ms > MAX_WAIT_FOR_TIMEOUT_MS {
                return Err(error(
                    -32602,
                    "wait_for timeout_ms must be between 1 and 10000",
                ));
            }
            if let Some(poll) = poll_ms
                && !(40..=250).contains(poll)
            {
                return Err(error(-32602, "wait_for poll_ms must be between 40 and 250"));
            }
            if let Some(r) = roi
                && (r.width == 0 || r.height == 0)
            {
                return Err(error(-32602, "wait_for roi dimensions must be >= 1"));
            }
            if let Some(frac) = min_change_fraction
                && (!frac.is_finite() || *frac <= 0.0 || *frac > 1.0)
            {
                return Err(error(
                    -32602,
                    "wait_for min_change_fraction must be in (0, 1]",
                ));
            }
            match condition {
                control::WaitCondition::Change => {}
                control::WaitCondition::TextAppears(s)
                | control::WaitCondition::TextGone(s)
                | control::WaitCondition::TitleContains(s) => {
                    if s.trim().is_empty() || s.len() > 256 {
                        return Err(error(
                            -32602,
                            "wait_for text needle must be 1..=256 bytes",
                        ));
                    }
                }
            }
            Ok(())
        }
        Action::Circle { center, radius_px } => validate_shape(&OverlayShape::Circle {
            center: *center,
            radius_px: *radius_px,
        }),
        Action::Box { bounds } => validate_shape(&OverlayShape::Box { bounds: *bounds }),
        Action::Arrow { from, to } => validate_shape(&OverlayShape::Arrow {
            from: *from,
            to: *to,
        }),
        Action::Label { at, text } => {
            validate_point(*at)?;
            if text.len() > MAX_LABEL_BYTES {
                return Err(error(-32602, "Label text exceeds 512 bytes"));
            }
            Ok(())
        }
        Action::Stop | Action::Clear => Ok(()),
    }
}

fn validate_semantic_action(intent: &str, target: &str, expected_effect: &str) -> Result<(), Value> {
    if !matches!(
        intent,
        "open_url"
            | "launch_app"
            | "focus_window"
            | "clipboard_paste"
            | "clipboard_paste_files"
            | "search_url"
            | "ui_interact"
    ) {
        return Err(error(
            -32602,
            "Unsupported semantic_action intent; allowed: open_url, launch_app, focus_window, clipboard_paste, clipboard_paste_files, search_url, ui_interact",
        ));
    }
    if target.len() > MAX_SEMANTIC_TARGET_BYTES {
        return Err(error(-32602, "semantic_action target exceeds maximum length"));
    }
    if expected_effect.len() > MAX_SEMANTIC_EFFECT_BYTES {
        return Err(error(
            -32602,
            "semantic_action expected_effect exceeds maximum length",
        ));
    }
    if intent == "launch_app" && target.contains(['*', '?']) {
        return Err(error(
            -32602,
            "Wildcard characters are not allowed in launch_app target",
        ));
    }
    if intent == "search_url" {
        crate::control::native::parse_and_build_search_url(target)
            .map_err(|msg| error(-32602, sanitize_mcp_message(&msg)))?;
    }
    if intent == "clipboard_paste_files" && target.trim().is_empty() {
        return Err(error(
            -32602,
            "clipboard_paste_files requires a non-empty JSON array or newline paths",
        ));
    }
    if intent == "ui_interact" && !target.trim_start().starts_with('{') {
        return Err(error(
            -32602,
            "ui_interact target must be a JSON object",
        ));
    }
    Ok(())
}

fn check_batch_split_shell(actions: &[Action]) -> Result<(), Value> {
    let mut combined = String::new();
    let mut text_steps = 0usize;
    for action in actions {
        match action {
            Action::Text(text) => {
                combined.push_str(text);
                text_steps += 1;
            }
            Action::Wait(_) | Action::WaitFor { .. } if text_steps > 0 => {}
            _ => {
                if text_steps >= 2 && crate::control::gate::shell(&combined) {
                    return Err(error(
                        -32602,
                        "Split shell command sequence is not allowed in desktop_batch",
                    ));
                }
                combined.clear();
                text_steps = 0;
            }
        }
    }
    if text_steps >= 2 && crate::control::gate::shell(&combined) {
        return Err(error(
            -32602,
            "Split shell command sequence is not allowed in desktop_batch",
        ));
    }
    Ok(())
}

fn sanitize_verdict(verdict: &crate::models::Verdict) -> crate::models::Verdict {
    match verdict {
        crate::models::Verdict::Confirmed { reason } => crate::models::Verdict::Confirmed {
            reason: sanitize_mcp_message(reason),
        },
        crate::models::Verdict::Contradicted { reason } => crate::models::Verdict::Contradicted {
            reason: sanitize_mcp_message(reason),
        },
        crate::models::Verdict::Uncertain { reason } => crate::models::Verdict::Uncertain {
            reason: sanitize_mcp_message(reason),
        },
    }
}

fn sanitize_mcp_message(msg: &str) -> String {
    let scrubbed = crate::session_log::redact_secrets(msg);
    let mut out = Vec::new();
    for token in scrubbed.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| {
            matches!(c, '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';' | ':')
        });
        let looks_like_win_path = trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && matches!(trimmed.as_bytes()[2], b'\\' | b'/');
        let looks_like_unc = trimmed.starts_with(r"\\");
        let looks_like_unix_path = trimmed.starts_with("/Users/")
            || trimmed.starts_with("/home/")
            || trimmed.starts_with("/etc/")
            || trimmed.starts_with("/var/")
            || trimmed.starts_with("/tmp/")
            || trimmed.starts_with("/proc/");
        if looks_like_win_path || looks_like_unc || looks_like_unix_path {
            out.push("[REDACTED_PATH]");
        } else {
            out.push(token);
        }
    }
    out.join(" ")
}

fn params<T: DeserializeOwned>(value: Value) -> Result<T, Value> {
    serde_json::from_value(value).map_err(|err| error(-32602, err.to_string()))
}

fn capture_params(args: Value) -> Result<CaptureRequest, Value> {
    // CaptureRequest permits missing fields. An unrecognized monitor selector
    // must not silently widen the capture to the whole desktop.
    if args.as_object().is_none_or(|fields| {
        fields
            .keys()
            .any(|key| !matches!(key.as_str(), "monitor_id" | "max_size"))
    }) {
        return Err(error(-32602, "Expected monitor_id or max_size"));
    }
    let request: CaptureRequest = params(args)?;
    if request
        .monitor_id
        .as_ref()
        .is_some_and(|id| id.trim().is_empty())
        || matches!(request.max_size, Some((0, _) | (_, 0)))
    {
        return Err(error(-32602, "Invalid capture region or size"));
    }
    Ok(request)
}

fn blocked(state: SessionState) -> Value {
    let state = json!(state);
    let message = ERR_MCP_BLOCKED.replacen("{}", state.as_str().unwrap(), 1);
    json!({"code":-32001,"message":message,"data":{"state":state}})
}

fn control_error(err: ControlError) -> Value {
    match err {
        ControlError::Blocked(state) => blocked(state),
        ControlError::InvalidRequest(reason) => error(-32602, sanitize_mcp_message(&reason)),
        ControlError::Unavailable => error(-32000, "Control session is unavailable"),
        ControlError::Desktop(_) => error(-32000, "Desktop operation failed"),
        ControlError::Overlay(_) => error(-32000, "Overlay operation failed"),
        ControlError::Audio(_) => error(-32000, "Audio operation failed"),
        ControlError::Model(_) => error(-32000, "Model operation failed"),
    }
}

fn tool_result(data: Value, failed: bool) -> Value {
    json!({
        "content":[{"type":"text","text":data.to_string()}],
        "structuredContent":data,
        "isError":failed,
    })
}

fn envelope(status: &ControlStatus) -> Envelope {
    Envelope {
        session_id: status.session_id.clone(),
        generation_id: status.generation_id,
        scene_revision: status.scene_revision,
        command_id: format!("mcp-{}", status.next_seq),
        seq: status.next_seq,
        observation_id: status.observation_id,
    }
}

async fn call(control: &ControlHandle, request: Value) -> Result<Value, Value> {
    let name = request["name"]
        .as_str()
        .ok_or_else(|| error(-32602, "Expected a tool name"))?;
    let args = request
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return Err(error(-32602, "Expected an arguments object"));
    }
    match name {
        "session_status" | "session_stop" | "session_resume" => {
            if args != json!({}) {
                return Err(error(-32602, "This tool takes no arguments"));
            }
            if name == "session_stop" {
                control.stop().await.map_err(control_error)?;
            }
            if name == "session_resume" {
                control.resume().await.map_err(control_error)?;
            }
            let status = control.status().await.map_err(control_error)?;
            return Ok(tool_result(json!(status), false));
        }
        "desktop_observe" | "desktop_act" | "desktop_batch" | "overlay_annotate" => {}
        _ => return Err(error(-32602, "Unknown tool")),
    }

    let status = control.status().await.map_err(control_error)?;
    if control::blocked(status.state) {
        return Err(blocked(status.state));
    }
    let (header, update) = match name {
        "desktop_observe" => {
            let capture = capture_params(args)?;
            let observation = control.observe(capture).await.map_err(control_error)?;
            return screenshot(envelope(&status), observation).await;
        }
        "desktop_batch" => {
            let batch: BatchAct = params(args)?;
            if batch.actions.is_empty() || batch.actions.len() > 25 {
                return Err(error(-32602, "Provide 1..25 actions in desktop_batch"));
            }
            let observe_after = batch
                .observe_after
                .map(capture_params)
                .transpose()?;
            for step in &batch.actions {
                validate_action(step, true)?;
            }
            check_batch_split_shell(&batch.actions)?;
            let mut initial_envelope = Some(batch.envelope.unwrap_or_else(|| envelope(&status)));
            let pinned_session_id = initial_envelope
                .as_ref()
                .map(|e| e.session_id.clone())
                .unwrap_or_default();
            let pinned_generation = initial_envelope
                .as_ref()
                .map(|e| e.generation_id)
                .unwrap_or(status.generation_id);
            let mut results = Vec::with_capacity(batch.actions.len());
            for (idx, step) in batch.actions.into_iter().enumerate() {
                let st = control.status().await.map_err(control_error)?;
                if control::blocked(st.state) {
                    return Err(blocked(st.state));
                }
                let hdr = if idx == 0 {
                    initial_envelope.take().unwrap_or_else(|| envelope(&st))
                } else {
                    if st.generation_id != pinned_generation || st.session_id != pinned_session_id {
                        return Ok(tool_result(
                            json!({
                                "status": "nack",
                                "completed": idx,
                                "reason": "Stale generation",
                                "current_generation": st.generation_id,
                                "current_revision": st.scene_revision,
                                "results": results,
                            }),
                            true,
                        ));
                    }
                    Envelope {
                        session_id: pinned_session_id.clone(),
                        generation_id: pinned_generation,
                        ..envelope(&st)
                    }
                };
                let is_wait_for = matches!(step, Action::WaitFor { .. });
                let outcome = control
                    .submit(hdr, Update::Ready(step))
                    .await
                    .map_err(control_error)?;
                match outcome {
                    ResultMsg::Executed { receipt, .. } => {
                        results.push(json!({"step": idx, "status": "executed", "observation_id": receipt.observation_id}));
                    }
                    ResultMsg::Verified(evidence) => {
                        let safe_verdict = sanitize_verdict(&evidence.verdict);
                        let failed_wait = is_wait_for
                            && !matches!(safe_verdict, crate::models::Verdict::Confirmed { .. });
                        results.push(json!({"step": idx, "status": "verified", "observation_id": evidence.observation_id, "verdict": safe_verdict}));
                        if failed_wait {
                            return Ok(tool_result(
                                json!({"status": "failed", "completed": idx, "results": results}),
                                true,
                            ));
                        }
                    }
                    ResultMsg::Failed(reason) => {
                        let reason = sanitize_mcp_message(&reason);
                        results.push(json!({"step": idx, "status": "failed", "reason": reason}));
                        return Ok(tool_result(
                            json!({"status": "failed", "completed": idx, "results": results}),
                            true,
                        ));
                    }
                    ResultMsg::Nack {
                        reason,
                        current_generation,
                        current_revision,
                    } => {
                        let st2 = control.status().await.map_err(control_error)?;
                        if let Some(review_id) = st2.review_id {
                            return Ok(tool_result(
                                json!({
                                    "status": "reviewing",
                                    "review_id": review_id,
                                    "completed": idx,
                                    "reason": reason,
                                    "results": results,
                                }),
                                false,
                            ));
                        }
                        if control::blocked(st2.state) {
                            return Err(blocked(st2.state));
                        }
                        return Ok(tool_result(
                            json!({
                                "status": "nack",
                                "completed": idx,
                                "reason": reason,
                                "current_generation": current_generation,
                                "current_revision": current_revision,
                                "results": results,
                            }),
                            true,
                        ));
                    }
                }
            }
            if let Some(cap) = observe_after {
                let st = control.status().await.map_err(control_error)?;
                if control::blocked(st.state) {
                    return Err(blocked(st.state));
                }
                if st.generation_id != pinned_generation || st.session_id != pinned_session_id {
                    return Ok(tool_result(
                        json!({
                            "status": "nack",
                            "completed": results.len(),
                            "reason": "Stale generation",
                            "current_generation": st.generation_id,
                            "current_revision": st.scene_revision,
                            "results": results,
                        }),
                        true,
                    ));
                }
                let obs = control.observe(cap).await.map_err(control_error)?;
                return screenshot_with_extra(
                    envelope(&st),
                    obs,
                    Some(json!({
                        "status": "ok",
                        "executed": results.len(),
                        "results": results,
                    })),
                )
                .await;
            }
            return Ok(tool_result(
                json!({"status": "ok", "executed": results.len(), "results": results}),
                false,
            ));
        }
        "desktop_act" => {
            let act: Act = params(args)?;
            let update = match (act.action, act.update) {
                (Some(action), None) => {
                    validate_action(&action, false)?;
                    let _selection = inspect_semantic_selection(&action);
                    Update::Ready(action)
                }
                (None, Some(Update::Ready(action))) => {
                    validate_action(&action, false)?;
                    let _selection = inspect_semantic_selection(&action);
                    Update::Ready(action)
                }
                (
                    None,
                    Some(Update::SemanticAction {
                        intent,
                        target,
                        expected_effect,
                    }),
                ) => {
                    validate_semantic_action(&intent, &target, &expected_effect)?;
                    Update::SemanticAction {
                        intent,
                        target,
                        expected_effect,
                    }
                }
                _ => return Err(error(-32602, "Provide one action or semantic update")),
            };
            let mut hdr = act.envelope.unwrap_or_else(|| envelope(&status));
            // Allow Target::Node resolution even when no prior screenshot has been captured.
            if let Update::Ready(ref action) = update
                && inspect_semantic_selection(action).has_node_target
                && status.observation_id.is_none()
            {
                hdr.observation_id = None;
            }
            (hdr, update)
        }
        _ => {
            let annotation: Annotate = params(args)?;
            if annotation.shapes.len() > MAX_SHAPES {
                return Err(error(-32602, "Too many shapes (maximum 64)"));
            }
            for shape in &annotation.shapes {
                validate_shape(shape)?;
            }
            let header = annotation.envelope.unwrap_or_else(|| envelope(&status));
            let base_revision = annotation.base_revision.unwrap_or(header.scene_revision);
            (
                header,
                Update::SceneDelta {
                    base_revision,
                    changes: annotation.shapes,
                },
            )
        }
    };
    let outcome = control
        .submit(header, update)
        .await
        .map_err(control_error)?;
    let data = match outcome {
        ResultMsg::Executed { receipt, timings } => json!({
            "status":"executed", "observation_id":receipt.observation_id,
            "timings":{"queued":timings.queued,"grounding":timings.grounding,"execution":timings.execution}
        }),
        ResultMsg::Verified(evidence) => json!({
            "status":"verified","observation_id":evidence.observation_id,
            "verdict":sanitize_verdict(&evidence.verdict),"elapsed":evidence.elapsed
        }),
        ResultMsg::Failed(reason) => {
            return Ok(tool_result(
                json!({"status":"failed","reason":sanitize_mcp_message(&reason)}),
                true,
            ));
        }
        ResultMsg::Nack {
            reason,
            current_generation,
            current_revision,
        } => {
            let status = control.status().await.map_err(control_error)?;
            if let Some(review_id) = status.review_id {
                return Ok(tool_result(
                    json!({"status":"reviewing","review_id":review_id,"reason":reason}),
                    false,
                ));
            }
            if control::blocked(status.state) {
                return Err(blocked(status.state));
            }
            return Ok(tool_result(
                json!({
                    "status":"nack","reason":reason,"current_generation":current_generation,"current_revision":current_revision
                }),
                true,
            ));
        }
    };
    Ok(tool_result(data, false))
}

async fn screenshot(header: Envelope, observation: Observation) -> Result<Value, Value> {
    screenshot_with_extra(header, observation, None).await
}

async fn screenshot_with_extra(
    mut header: Envelope,
    observation: Observation,
    extra: Option<Value>,
) -> Result<Value, Value> {
    let frame = observation.frame;
    let (width, height) = frame.dimensions();
    let data = tokio::task::spawn_blocking(move || {
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(&frame, width, height, ExtendedColorType::Rgba8)?;
        Ok::<_, image::ImageError>(STANDARD.encode(png))
    })
    .await
    .map_err(|_| error(-32603, "Image encoder unavailable"))?
    .map_err(|_| error(-32603, "Image encoding failed"))?;
    header.observation_id = Some(observation.observation_id);
    // Omit structuredContent on image-bearing responses: clients such as Codex
    // CLI serialize structuredContent alone and drop the sibling image block.
    let mut meta = json!({
        "observation_id": observation.observation_id,
        "envelope": header,
        "bounds": observation.bounds,
        "monitors": observation.monitors,
        "active_window": observation.active_window,
        "pointer": observation.pointer,
        "width": width,
        "height": height,
    });
    if let Some(Value::Object(extra_map)) = extra
        && let Some(meta_map) = meta.as_object_mut()
    {
        for (k, v) in extra_map {
            meta_map.insert(k, v);
        }
    }
    Ok(json!({
        "content": [
            {"type": "text", "text": meta.to_string()},
            {"type": "image", "mimeType": "image/png", "data": data},
        ],
        "isError": false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_key(value: &Value, needle: &str) -> bool {
        match value {
            Value::Object(map) => {
                map.contains_key(needle) || map.values().any(|entry| contains_key(entry, needle))
            }
            Value::Array(items) => items.iter().any(|entry| contains_key(entry, needle)),
            _ => false,
        }
    }

    #[test]
    fn tool_schemas_avoid_one_of_and_keep_action_wire_compatibility() {
        let list = tools();
        assert!(!contains_key(&list, "oneOf"));
        let act = list
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "desktop_act")
            .unwrap();
        let action = &act["inputSchema"]["properties"]["action"];
        assert_eq!(action["type"], "object");
        let props = action["properties"].as_object().unwrap();
        for key in [
            "text",
            "key",
            "press_hold",
            "click",
            "move",
            "drag",
            "scroll",
            "inspect",
            "wait",
            "wait_for",
            "circle",
            "box",
            "arrow",
            "label",
        ] {
            assert!(props.contains_key(key), "missing action schema key {key}");
        }
        assert_eq!(props["click"]["properties"]["button"]["type"], "string");
        assert!(
            params::<Act>(json!({
                "action": {
                    "click": {
                        "target": {"point": {"x": 0.5, "y": 0.5}},
                        "button": "left",
                        "count": 1
                    }
                }
            }))
            .is_ok()
        );
        assert!(
            params::<Act>(json!({
                "action": {
                    "circle": {"center": {"x": 0.25, "y": 0.25}, "radius_px": 10.0}
                }
            }))
            .is_ok()
        );
        assert!(params::<Act>(json!({"action": "stop"})).is_ok());
        assert!(params::<Act>(json!({"action": "clear"})).is_ok());
    }

    #[test]
    fn capture_arguments_preserve_monitor_and_resolution() {
        let capture = capture_params(json!({"monitor_id":"right", "max_size":[640, 360]})).unwrap();
        assert_eq!(capture.monitor_id.as_deref(), Some("right"));
        assert_eq!(capture.max_size, Some((640, 360)));
    }

    #[test]
    fn semantic_update_accepts_the_frozen_wire_format_and_rejects_a_remote_confirmation() {
        let update = json!({"semantic_action":{
            "intent":"focus_window", "target":"Notes", "expected_effect":"Notes has focus"
        }});
        let args: Act = params(json!({"update":update})).unwrap();
        assert!(
            matches!(args.update, Some(Update::SemanticAction { target, .. }) if target == "Notes")
        );
        assert!(params::<Act>(json!({"update":update, "confirm":true})).is_err());
    }

    #[test]
    fn check_batch_split_shell_reuses_gate_shell_for_cmd_and_pwsh() {
        assert!(check_batch_split_shell(&[
            Action::Text("c".into()),
            Action::Text("md /c whoami".into()),
        ])
        .is_err());
        assert!(check_batch_split_shell(&[
            Action::Text("pw".into()),
            Action::Text("sh -c echo hi".into()),
        ])
        .is_err());
        assert!(check_batch_split_shell(&[
            Action::Text("hello ".into()),
            Action::Text("world".into()),
        ])
        .is_ok());
    }

    #[test]
    fn target_node_validates_and_resolves_without_prior_screenshot() {
        let action = Action::Click {
            target: Target::Node(7),
            button: crate::desktop::MouseButton::Left,
            count: 1,
        };
        assert!(validate_action(&action, false).is_ok());
        assert!(validate_action(
            &Action::Click {
                target: Target::Node(0),
                button: crate::desktop::MouseButton::Left,
                count: 1,
            },
            false,
        )
        .is_err());

        let nodes = vec![crate::desktop::SemanticNode {
            node_id: 7,
            role: "button".into(),
            title: Some("OK".into()),
            label: None,
            id: None,
            bounds: Some(crate::desktop::Rect {
                x: 100,
                y: 200,
                width: 80,
                height: 30,
            }),
            enabled: true,
            secure: false,
            focused: false,
            value: None,
            toggle_state: None,
            patterns: 1,
        }];
        let screen = crate::desktop::Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        let (sel, rect) = resolve_node_targets_and_rect(&action, &nodes, screen, false).unwrap();
        assert!(sel.has_node_target);
        assert_eq!(sel.node_ids, vec![7]);
        assert_eq!(
            rect,
            Some(crate::desktop::Rect {
                x: 100,
                y: 200,
                width: 80,
                height: 30,
            })
        );
    }

    #[test]
    fn wait_for_and_press_hold_and_new_intents_are_validated() {
        assert!(validate_action(
            &Action::WaitFor {
                condition: control::WaitCondition::Change,
                timeout_ms: 10_001,
                poll_ms: None,
                roi: None,
                min_change_fraction: None,
            },
            false,
        )
        .is_err());
        assert!(validate_action(
            &Action::WaitFor {
                condition: control::WaitCondition::TitleContains("Docs".into()),
                timeout_ms: 500,
                poll_ms: Some(90),
                roi: None,
                min_change_fraction: None,
            },
            false,
        )
        .is_ok());
        assert!(validate_action(
            &Action::PressHold {
                key: "w".into(),
                duration_ms: 3_001,
            },
            false,
        )
        .is_err());
        assert!(validate_action(
            &Action::PressHold {
                key: "w".into(),
                duration_ms: 500,
            },
            false,
        )
        .is_ok());
        // External MCP must keep rejecting take_screenshot (hosts use desktop_observe instead).
        assert!(validate_semantic_action("take_screenshot", "screen", "Capture").is_err());
        assert!(validate_semantic_action("search_url", "digitec:ssd", "Search").is_ok());
        assert!(validate_semantic_action("search_url", "evil:ssd", "Search").is_err());
        assert!(validate_semantic_action("clipboard_paste_files", r#"["a.png"]"#, "stage_only").is_ok());
        assert!(validate_semantic_action("ui_interact", r#"{"action":"snapshot"}"#, "Read").is_ok());
        assert!(validate_semantic_action("ui_interact", "not-json", "Read").is_err());

        let scrubbed = sanitize_verdict(&crate::models::Verdict::Confirmed {
            reason: r"Saved to C:\Users\Simon\Pictures\Screenshots\shot.png".into(),
        });
        assert_eq!(
            scrubbed,
            crate::models::Verdict::Confirmed {
                reason: "Saved to [REDACTED_PATH]".into(),
            }
        );
    }

    #[tokio::test]
    async fn desktop_batch_aborts_remaining_steps_on_wait_for_timeout() {
        use std::sync::Arc;

        let desktop = Arc::new(crate::desktop::FakeDesktop::new());
        let overlay = Arc::new(crate::overlay::NoopOverlay);
        struct NoopSpeech;
        impl crate::models::Speech for NoopSpeech {
            fn open(
                &self,
                _ctx: crate::models::Ctx,
                _pcm: crate::models::Input<crate::models::Pcm>,
            ) -> crate::models::Output<crate::models::SpeechEvent> {
                futures::StreamExt::boxed(futures::stream::empty())
            }
        }
        struct NoopBrain;
        impl crate::models::Brain for NoopBrain {
            fn open(
                &self,
                _ctx: crate::models::Ctx,
                _input: crate::models::Input<crate::models::BrainInput>,
            ) -> crate::models::Output<crate::models::BrainEvent> {
                futures::StreamExt::boxed(futures::stream::empty())
            }
        }
        let motor_profile: crate::models::ProfileConfig =
            toml::from_str("adapter='direct'").unwrap();
        let verify_profile: crate::models::ProfileConfig = toml::from_str("adapter='os'").unwrap();
        let models = crate::models::ModelBundle {
            speech: Arc::new(NoopSpeech),
            brain: Arc::new(NoopBrain),
            motor: crate::models::motor::build(&motor_profile, None).unwrap(),
            verify: crate::models::verify::build(&verify_profile, None).unwrap(),
            capabilities: crate::models::ModelCapabilities::default(),
        };
        let handle = control::start_control(
            control::ControlConfig::default(),
            desktop.clone(),
            overlay,
            None,
            models,
        )
        .await
        .unwrap();

        let response = call(
            &handle,
            json!({
                "name": "desktop_batch",
                "arguments": {
                    "actions": [
                        {
                            "wait_for": {
                                "condition": {"title_contains": "NeverMatchesXYZ"},
                                "timeout_ms": 80,
                                "poll_ms": 40
                            }
                        },
                        {
                            "text": "SHOULD_NOT_RUN"
                        }
                    ]
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(response["isError"], true);
        assert_eq!(response["structuredContent"]["status"], "failed");
        assert_eq!(response["structuredContent"]["completed"], 0);
        assert!(desktop.recorded().is_empty());
        let _ = handle.stop().await;
    }
}
