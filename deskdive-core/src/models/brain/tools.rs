//! Only complete function calls become control updates. No partial text or
//! provider-supplied sequence number can execute a desktop action.
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{BrainEvent, Ctx, ModelError};
use crate::{
    control::{Action, Envelope, Update, WaitCondition},
    desktop::{MouseButton, NormPoint, Rect},
    models::Target,
    overlay::OverlayShape,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FinishOnSuccess {
    #[default]
    Never,
    OnExecuted,
    OnConfirmed,
}

impl FinishOnSuccess {
    fn for_tool(name: &str) -> Self {
        match name {
            "annotate" | "circle" | "box" | "arrow" | "label" | "clear" | "key" | "text"
            | "move" | "draw" => Self::OnExecuted,
            "click" | "drag" | "scroll" => Self::OnConfirmed,
            _ => Self::Never,
        }
    }
}

pub(super) fn declarations(motor: super::MotorMode) -> Vec<Value> {
    let coordinate = json!({"type":"number", "minimum":0, "maximum":1});
    let point = json!({
        "type":"object",
        "description":"Fraction of the screen from top left (0,0) to bottom right (1,1). Use [0,1] on each axis, never pixels or [0,1000].",
        "properties":{"x":coordinate,"y":coordinate},"required":["x","y"]
    });
    let string = json!({"type":"string"});
    let guidance = match motor {
        super::MotorMode::Grounded => {
            r#"Provide an object with a short query naming only the visible control label (2-4 words, e.g. Issues tab, without surrounding landmarks). A grounding model locates the target. Reserve point coordinates for explicit or unlabeled locations."#
        }
        super::MotorMode::Direct => {
            r#"Use {"point":{"x":0.75,"y":0.2}} with normalized screen coordinates for a clearly visible target. Text grounding is unavailable."#
        }
        super::MotorMode::Unspecified => {
            r#"Choose exactly one. Prefer {"point":{"x":0.75,"y":0.2}} for visible controls. Use {"query":"button label"} only with a grounding model."#
        }
    };
    let node = json!({"type":"integer","minimum":1});
    // Gemini Live's OpenAPI function-declaration subset rejects minProperties/maxProperties on target.
    let target = if motor == super::MotorMode::Direct {
        json!({
            "type":"object",
            "description":format!("{guidance} If the requested control is absent, obscured or ambiguous, explain that without acting. Never guess its position."),
            "properties":{"point":point,"node":node},
            "required":["point"],
            "additionalProperties":false
        })
    } else {
        json!({
            "type":"object",
            "description":format!("{guidance} Or pass {{\"node\":12}} for a UIA node ID. If the requested control is absent, obscured or ambiguous, explain that without acting. Never guess its position."),
            "properties":{"query":string,"point":point,"node":node},
            "additionalProperties":false
        })
    };
    let signed = json!({"type":"integer","minimum":i32::MIN,"maximum":i32::MAX});
    let size = json!({"type":"integer","minimum":1,"maximum":u32::MAX});
    let rect = json!({
        "type":"object",
        "properties":{
            "x":signed, "y":signed, "width":size, "height":size
        },
        "required":["x","y","width","height"]
    });
    let function = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name":name,"description":description,"parameters":{
            "type":"object","properties":properties,"required":required
        }})
    };
    let drawing = |description: &str| {
        format!(
            "{description} Use at most one drawing tool call per turn. Use annotate for up to 16 shapes in one update."
        )
    };
    vec![
        function(
            "move",
            "Hover the pointer without clicking. Do not call move before click, drag, or scroll.",
            json!({"target":target}),
            &["target"],
        ),
        function(
            "click",
            "Move the pointer to a target and click it (defaults to one left click; no separate move call needed). After clicking, inspect the updated screenshot: if the requested change is now visible (even if verification reports uncertain), finish by replying briefly with no tool calls instead of clicking again.",
            json!({"target":target,
            "button":{"type":"string","enum":["left","middle","right"]},"count":{"type":"integer","minimum":1,"maximum":u8::MAX}}),
            &["target"],
        ),
        function(
            "drag",
            "Drag from one target to another. After acting, inspect the updated screenshot before repeating.",
            json!({"from":target,"to":target}),
            &["from", "to"],
        ),
        function(
            "scroll",
            "Scroll in whole mouse-wheel ticks. Positive scrolls up, negative scrolls down. Use 3 ticks for a small scroll or 8 for approximately one page. Use 1 to 20 ticks in either direction. Never use pixel distances. Inspect the updated screenshot before repeating.",
            json!({"target":target,"delta":{"type":"integer","minimum":-20,"maximum":20}}),
            &["target", "delta"],
        ),
        function(
            "key",
            r#"Press a key chord. Supply separate key names, e.g. ["Ctrl","L"]."#,
            json!({"chord":{"type":"array","items":string}}),
            &["chord"],
        ),
        function(
            "press_hold",
            "Hold a single keyboard key down for duration_ms (1 to 3000 ms), then release it.",
            json!({
                "key": string,
                "duration_ms": {"type":"integer","minimum":1,"maximum":3000}
            }),
            &["key", "duration_ms"],
        ),
        function("text", "Type text", json!({"text":string}), &["text"]),
        function(
            "inspect",
            "Inspect the screen or target",
            json!({"target":target}),
            &[],
        ),
        function(
            "wait",
            "Wait for a whole number of milliseconds",
            json!({"ms":{"type":"integer","minimum":0}}),
            &["ms"],
        ),
        function(
            "wait_for",
            "Wait reactively until a screen change, text, or window-title condition is satisfied (returns immediately once met, max 10000 ms).",
            json!({
                "condition": {"type":"string","enum":["change","text_appears","text_gone","title_contains"]},
                "text": {"type":"string","description":"Required for text_appears, text_gone, or title_contains."},
                "timeout_ms": {"type":"integer","minimum":1,"maximum":10000},
                "poll_ms": {"type":"integer","minimum":50,"maximum":2000}
            }),
            &["condition"],
        ),
        function(
            "stop",
            "Shut down and exit the DeskDive assistant session immediately. Never call stop to complete a normal user request; finish by responding to the user with no tool calls instead.",
            json!({}),
            &[],
        ),
        function(
            "circle",
            &drawing("Draw a circle at a point in [0,1] with radius_px > 0."),
            json!({"center":point,"radius_px":{"type":"number","description":"Radius in pixels, greater than zero."}}),
            &["center", "radius_px"],
        ),
        function(
            "box",
            &drawing("Outline a rectangle in desktop pixels."),
            json!({"bounds":rect}),
            &["bounds"],
        ),
        function(
            "arrow",
            &drawing("Draw an arrow between points in [0,1]."),
            json!({"from":point,"to":point}),
            &["from", "to"],
        ),
        function(
            "label",
            &drawing("Place a text label at a point in [0,1]."),
            json!({"at":point,"text":string}),
            &["at", "text"],
        ),
        function(
            "annotate",
            "Draw up to 16 shapes in one update. Use at most one drawing tool call per turn. Points use [0,1], boxes use desktop pixels, and radius_px > 0.",
            json!({"shapes":{
                "type":"array",
                "description":"1 to 16 overlay shapes; each item supplies one of circle, box, arrow, or label.",
                "items":{"type":"object","minProperties":1,"maxProperties":1,"additionalProperties":false,"properties":{
                    "circle":{"type":"object","properties":{
                        "center":point,"radius_px":{"type":"number"}
                    },"required":["center","radius_px"]},
                    "box":{"type":"object","properties":{"bounds":rect},"required":["bounds"]},
                    "arrow":{"type":"object","properties":{"from":point,"to":point},"required":["from","to"]},
                    "label":{"type":"object","properties":{"at":point,"text":string},"required":["at","text"]}
                }}
            }}),
            &["shapes"],
        ),
        function("clear", &drawing("Clear the annotations."), json!({}), &[]),
        function(
            "semantic_action",
            "Request a native action: focus_window, launch_app, open_url, search_url, take_screenshot (target=\"window\" or \"screen\" — saves PNG and copies to clipboard for Ctrl+V), clipboard_paste, clipboard_paste_files, or ui_interact (pointer-free UIA interaction). Use click or key to minimize or close a window.",
            json!({
                "intent":{
                    "type":"string",
                    "enum":[
                        "focus_window",
                        "launch_app",
                        "open_url",
                        "search_url",
                        "take_screenshot",
                        "clipboard_paste",
                        "clipboard_paste_files",
                        "ui_interact"
                    ]
                },
                "target":{"type":"string","description":"Plain text or JSON payload such as a window title, application name, URL, search query, file paths, or UIA action target."},
                "expected_effect":{"type":"string","description":"Describe the expected change for verification."}
            }),
            &["intent", "target", "expected_effect"],
        ),
    ]
}

pub(super) fn chat_declarations(motor: super::MotorMode) -> Vec<Value> {
    let mut tools = declarations(motor);
    for tool in &mut tools {
        if FinishOnSuccess::for_tool(tool["name"].as_str().unwrap_or_default())
            != FinishOnSuccess::Never
        {
            tool["parameters"]["properties"]["finish_on_success"] = json!({
                "type":"boolean",
                "description":"Set true when this single action completes the user's request and no further step or written answer is needed."
            });
        }
    }
    tools
}

/// Native freehand & geometric drawing tool for Gemini Skydive mode:
/// draws smooth aspect-corrected circles, arcs, rectangles, and freehand polylines
/// directly with the active brush in Paint / Whiteboard / Canvas apps in ONE call.
pub(super) fn gemini_draw_declaration() -> Value {
    json!({
        "name": "draw",
        "description": "Draw one or more smooth continuous mouse strokes directly on the open canvas (MS Paint, Whiteboard, Excalidraw, etc.) using the currently active brush. Supports aspect-ratio-corrected circles, curved arcs (for smiles/curves), rectangles, and freehand polylines. All coordinates can be in [0,1] or [0,1000] (0=top/left, 1000=bottom/right). Use ONE draw call containing all strokes for a complete drawing (e.g. stick figure with circular head, eyes, smile arc, torso, arms, legs) without hunting tiny toolbar shape icons.",
        "parameters": {
            "type": "object",
            "properties": {
                "strokes": {
                    "type": "array",
                    "description": "Ordered list of strokes to draw continuously (1 to 24 strokes). Each item specifies ONE of: circle, arc, rect, or points.",
                    "items": {
                        "type": "object",
                        "minProperties": 1,
                        "maxProperties": 1,
                        "additionalProperties": false,
                        "properties": {
                            "circle": {
                                "type": "object",
                                "description": "Smooth geometrically round circle (automatically aspect-ratio corrected for ultrawide monitors). r is vertical radius fraction (e.g. 0.055 or 55 in 0..1000).",
                                "properties": {
                                    "cx": {"type": "number"},
                                    "cy": {"type": "number"},
                                    "r": {"type": "number"}
                                },
                                "required": ["cx", "cy", "r"]
                            },
                            "arc": {
                                "type": "object",
                                "description": "Smooth curved arc (e.g. smile: start_deg=25, end_deg=155 where 0=right, 90=down, 180=left, 270=up).",
                                "properties": {
                                    "cx": {"type": "number"},
                                    "cy": {"type": "number"},
                                    "r": {"type": "number"},
                                    "start_deg": {"type": "number"},
                                    "end_deg": {"type": "number"}
                                },
                                "required": ["cx", "cy", "r", "start_deg", "end_deg"]
                            },
                            "rect": {
                                "type": "object",
                                "description": "Closed rectangle from top-left (x,y) with width w and height h.",
                                "properties": {
                                    "x": {"type": "number"},
                                    "y": {"type": "number"},
                                    "w": {"type": "number"},
                                    "h": {"type": "number"}
                                },
                                "required": ["x", "y", "w", "h"]
                            },
                            "points": {
                                "type": "array",
                                "description": "Polyline of 2+ [x, y] points connected continuously (e.g. [[0.5, 0.4], [0.5, 0.6]]).",
                                "items": {
                                    "type": "array",
                                    "items": {"type": "number"}
                                }
                            }
                        }
                    }
                },
                "finish_on_success": {
                    "type": "boolean",
                    "description": "Set true when this drawing completes the user's request and no further step or written answer is needed."
                }
            },
            "required": ["strokes"]
        }
    })
}

/// Built-in ~2200 Elo pure-Rust chess engine + pixel-exact board drag executor tool for
/// Gemini long-horizon chess play on Lichess, Chess.com, or any standard 8x8 chessboard.
pub(super) fn gemini_chess_play_declaration() -> Value {
    json!({
        "name": "chess_play",
        "description": "Strong built-in pure-Rust chess engine + pixel-exact board move executor (~2200 Elo PeSTO + Alpha-Beta + Quiescence). ALWAYS use this whenever playing chess on Lichess, Chess.com, or any chessboard — NEVER guess weak moves yourself! Pass the complete visible SAN/UCI move list from move 1 (`moves`, e.g. '1. e4 Nf6 2. e5 Nd5' — supports English, German, and figurine notation) OR `fen` if move 1 scrolled off screen (or pass just the opponent's latest move with `append: true`), plus `board_box: [ymin, xmin, ymax, xmax]` (0..1000 integers tightly bounding ONLY the 8x8 squares, excluding sidebars/headers) and `bottom_color` ('white' or 'black'). It calculates the strongest move in ~450 ms and automatically drags the exact piece to the exact target square! ALWAYS pair `[chess_play(...), wait(ms=1200)]` in the SAME turn so the next screenshot already shows the opponent's reply, then keep calling `[chess_play(...), wait(ms=1200)]` autonomously move after move until checkmate, draw, or resignation!",
        "parameters": {
            "type": "object",
            "properties": {
                "moves": {
                    "type": "string",
                    "description": "Full SAN/UCI move list from move 1 so far (e.g. 'e4 Nf6 e5 Nd5' or '1. e4 Sf6 2. e5 Sd5'), OR just the opponent's latest move(s) when `append: true`."
                },
                "append": {
                    "type": "boolean",
                    "description": "Set true ONLY when `moves` contains just the opponent's latest reply move(s) to append onto the game state already tracked from your previous chess_play call."
                },
                "fen": {
                    "type": "string",
                    "description": "Optional standard FEN position if starting mid-game without the full move list from move 1."
                },
                "board_box": {
                    "type": "array",
                    "description": "Tight [ymin, xmin, ymax, xmax] bounding box in 0..1000 integers enclosing ONLY the 8x8 chessboard squares (no header, no side move list).",
                    "items": { "type": "integer", "minimum": 0, "maximum": 1000 }
                },
                "bottom_color": {
                    "type": "string",
                    "enum": ["white", "black"],
                    "description": "Which color sits on the bottom ranks (ranks 1-2 for 'white', ranks 7-8 for 'black')."
                },
                "our_color": {
                    "type": "string",
                    "enum": ["white", "black"],
                    "description": "Which color Opal is playing (defaults to bottom_color)."
                }
            },
            "required": ["board_box", "bottom_color"]
        }
    })
}

fn norm_scalar(v: f64, thousand_scale: bool) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let scaled = if thousand_scale { v / 1000.0 } else { v };
    scaled.clamp(0.0, 1.0)
}

fn collect_points_coords(arr: &[Value], out: &mut Vec<f64>) {
    for pt in arr {
        if let Some([x, y]) = pt.as_array().map(Vec::as_slice) {
            if let Some(xf) = x.as_f64().filter(|v| v.is_finite()) {
                out.push(xf);
            }
            if let Some(yf) = y.as_f64().filter(|v| v.is_finite()) {
                out.push(yf);
            }
        } else if let Some(o) = pt.as_object() {
            if let Some(xf) = o.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                out.push(xf);
            }
            if let Some(yf) = o.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                out.push(yf);
            }
        }
    }
}

fn collect_stroke_coords(item: &Value, out: &mut Vec<f64>) {
    if let Some(arr) = item.as_array() {
        collect_points_coords(arr, out);
        return;
    }
    let Some(obj) = item.as_object() else {
        return;
    };
    if let Some(c) = obj.get("circle").and_then(Value::as_object) {
        for key in ["cx", "cy", "r"] {
            if let Some(v) = c.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()) {
                out.push(v);
            }
        }
    } else if let Some(a) = obj.get("arc").and_then(Value::as_object) {
        for key in ["cx", "cy", "r"] {
            if let Some(v) = a.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()) {
                out.push(v);
            }
        }
    } else if let Some(r) = obj.get("rect").and_then(Value::as_object) {
        for key in ["x", "y", "w", "h"] {
            if let Some(v) = r.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()) {
                out.push(v);
            }
        }
    } else if let Some(pts_arr) = obj.get("points").and_then(Value::as_array) {
        collect_points_coords(pts_arr, out);
    }
}

fn stroke_uses_thousand_scale(stroke_coords: &[f64], call_uses_thousand: bool) -> bool {
    if stroke_coords.iter().any(|&v| v > 1.5) {
        return true;
    }
    if stroke_coords.iter().any(|&v| v > 0.0 && v < 1.0) {
        return false;
    }
    call_uses_thousand
}

/// Expand high-level `circle`, `arc`, `rect`, and `[x, y]` strokes inside a `draw` tool call
/// into aspect-ratio-corrected normalized `[{"x": ..., "y": ...}]` stroke polylines.
/// Rejects multi-key, empty, or unknown stroke objects instead of silently taking the first branch.
pub(super) fn normalize_gemini_draw(args: &mut Value, aspect_ratio: f64) -> Result<(), ModelError> {
    let aspect = if aspect_ratio.is_finite() && aspect_ratio > 0.25 {
        aspect_ratio
    } else {
        16.0 / 9.0
    };
    let Some(raw_strokes) = args.get("strokes").and_then(Value::as_array) else {
        return Ok(());
    };
    // Pre-validate every stroke object is single-key before expanding coordinates.
    for (si, item) in raw_strokes.iter().take(24).enumerate() {
        if item.is_array() {
            continue;
        }
        let Some(obj) = item.as_object() else {
            return Err(invalid(format!(
                "draw.strokes[{si}] must be a point array or an object with exactly one of circle, arc, rect, or points"
            )));
        };
        if obj.len() != 1 {
            return Err(invalid(format!(
                "draw.strokes[{si}] must specify exactly one of circle, arc, rect, or points"
            )));
        }
        let key = obj.keys().next().map(String::as_str).unwrap_or("");
        if !matches!(key, "circle" | "arc" | "rect" | "points") {
            return Err(invalid(format!(
                "draw.strokes[{si}] must specify one of circle, arc, rect, or points"
            )));
        }
    }
    // Determine [0..1000] scale ONCE across the call (and per-stroke if mixed) so integer
    // coordinates like `1` in [0..1000] are mapped to `0.001` instead of `1.0`!
    let mut call_coords = Vec::new();
    for item in raw_strokes.iter().take(24) {
        collect_stroke_coords(item, &mut call_coords);
    }
    let call_uses_thousand = call_coords.iter().any(|&v| v > 1.5);

    let mut normalized_strokes: Vec<Value> = Vec::with_capacity(raw_strokes.len());
    let mut stroke_coords = Vec::new();
    for (si, item) in raw_strokes.iter().take(24).enumerate() {
        stroke_coords.clear();
        collect_stroke_coords(item, &mut stroke_coords);
        let thousand = stroke_uses_thousand_scale(&stroke_coords, call_uses_thousand);

        if let Some(arr) = item.as_array() {
            let pts = parse_raw_points(arr, thousand);
            if pts.is_empty() {
                return Err(invalid(format!("draw.strokes[{si}] must contain at least one valid point")));
            }
            normalized_strokes.push(Value::Array(pts));
            continue;
        }
        let obj = item.as_object().expect("checked object");
        if let Some(c) = obj.get("circle") {
            let Some(c) = c.as_object() else {
                return Err(invalid(format!("draw.strokes[{si}].circle must be an object")));
            };
            let (Some(cx), Some(cy), Some(r)) = (
                c.get("cx").and_then(Value::as_f64).filter(|v| v.is_finite()),
                c.get("cy").and_then(Value::as_f64).filter(|v| v.is_finite()),
                c.get("r").and_then(Value::as_f64).filter(|v| v.is_finite()),
            ) else {
                return Err(invalid(format!("draw.strokes[{si}].circle requires finite cx, cy, r")));
            };
            let cx = norm_scalar(cx, thousand);
            let cy = norm_scalar(cy, thousand);
            let ry = norm_scalar(r, thousand).max(0.002);
            let rx = (ry / aspect).max(0.001);
            let segments = if ry < 0.015 { 10 } else { 28 };
            let mut pts = Vec::with_capacity(segments + 1);
            for i in 0..=segments {
                let theta = std::f64::consts::TAU * (i as f64 / segments as f64);
                pts.push(json!({
                    "x": (cx + rx * theta.cos()).clamp(0.0, 1.0),
                    "y": (cy + ry * theta.sin()).clamp(0.0, 1.0),
                }));
            }
            normalized_strokes.push(Value::Array(pts));
        } else if let Some(a) = obj.get("arc") {
            let Some(a) = a.as_object() else {
                return Err(invalid(format!("draw.strokes[{si}].arc must be an object")));
            };
            let (Some(cx), Some(cy), Some(r), Some(s_deg), Some(e_deg)) = (
                a.get("cx").and_then(Value::as_f64).filter(|v| v.is_finite()),
                a.get("cy").and_then(Value::as_f64).filter(|v| v.is_finite()),
                a.get("r").and_then(Value::as_f64).filter(|v| v.is_finite()),
                a.get("start_deg")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite()),
                a.get("end_deg")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite()),
            ) else {
                return Err(invalid(format!(
                    "draw.strokes[{si}].arc requires finite cx, cy, r, start_deg, end_deg"
                )));
            };
            let cx = norm_scalar(cx, thousand);
            let cy = norm_scalar(cy, thousand);
            let ry = norm_scalar(r, thousand).max(0.002);
            let rx = (ry / aspect).max(0.001);
            let segments = 14usize;
            let mut pts = Vec::with_capacity(segments + 1);
            for i in 0..=segments {
                let deg = s_deg + (e_deg - s_deg) * (i as f64 / segments as f64);
                let rad = deg.to_radians();
                pts.push(json!({
                    "x": (cx + rx * rad.cos()).clamp(0.0, 1.0),
                    "y": (cy + ry * rad.sin()).clamp(0.0, 1.0),
                }));
            }
            normalized_strokes.push(Value::Array(pts));
        } else if let Some(r) = obj.get("rect") {
            let Some(r) = r.as_object() else {
                return Err(invalid(format!("draw.strokes[{si}].rect must be an object")));
            };
            let (Some(x), Some(y), Some(w), Some(h)) = (
                r.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()),
                r.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()),
                r.get("w").and_then(Value::as_f64).filter(|v| v.is_finite()),
                r.get("h").and_then(Value::as_f64).filter(|v| v.is_finite()),
            ) else {
                return Err(invalid(format!("draw.strokes[{si}].rect requires finite x, y, w, h")));
            };
            let x0 = norm_scalar(x, thousand);
            let y0 = norm_scalar(y, thousand);
            let x1 = (x0 + norm_scalar(w, thousand)).clamp(0.0, 1.0);
            let y1 = (y0 + norm_scalar(h, thousand)).clamp(0.0, 1.0);
            normalized_strokes.push(json!([
                {"x": x0, "y": y0},
                {"x": x1, "y": y0},
                {"x": x1, "y": y1},
                {"x": x0, "y": y1},
                {"x": x0, "y": y0},
            ]));
        } else if let Some(pts_arr) = obj.get("points") {
            let Some(pts_arr) = pts_arr.as_array() else {
                return Err(invalid(format!("draw.strokes[{si}].points must be an array")));
            };
            let pts = parse_raw_points(pts_arr, thousand);
            if pts.is_empty() {
                return Err(invalid(format!(
                    "draw.strokes[{si}].points must contain at least one valid point"
                )));
            }
            normalized_strokes.push(Value::Array(pts));
        }
    }
    if let Some(obj) = args.as_object_mut() {
        obj.insert("strokes".into(), Value::Array(normalized_strokes));
    }
    Ok(())
}

fn parse_raw_points(arr: &[Value], thousand_scale: bool) -> Vec<Value> {
    let mut out = Vec::with_capacity(arr.len());
    for pt in arr {
        if let Some([x, y]) = pt.as_array().map(Vec::as_slice)
            && let (Some(xf), Some(yf)) = (
                x.as_f64().filter(|v| v.is_finite()),
                y.as_f64().filter(|v| v.is_finite()),
            )
        {
            out.push(json!({
                "x": norm_scalar(xf, thousand_scale),
                "y": norm_scalar(yf, thousand_scale)
            }));
        } else if let Some(o) = pt.as_object()
            && let (Some(xf), Some(yf)) = (
                o.get("x").and_then(Value::as_f64).filter(|v| v.is_finite()),
                o.get("y").and_then(Value::as_f64).filter(|v| v.is_finite()),
            )
        {
            out.push(json!({
                "x": norm_scalar(xf, thousand_scale),
                "y": norm_scalar(yf, thousand_scale)
            }));
        }
    }
    out
}

/// High-level tool declarations for Skydive Voice Mode (Gemini Live):
/// Live focuses on natural real-time conversation + instant screen reading,
/// while delegating all desktop UI control to the autonomous visual reasoning executor.
pub(super) fn skydive_live_declarations() -> Vec<Value> {
    vec![
        json!({
            "name": "desktop_task",
            "description": "Execute any visual action on the user's Windows 11 desktop: OPENING OR SHOWING websites/URLs/apps on screen (e.g. Migros/Coop/Rewe/YouTube/docs.new in Chrome), DRAWING in MS Paint, downloading files, editing in Photoshop, clicking, typing, searching inside a page, pasting files (clipboard_paste_files), pointer-free UIA controls (ui_interact — use whenever the user says 'keep my mouse free' / 'lass meine Maus in Ruhe'), reactive waiting (wait_for), sending messages, or taking screenshots. SPEED TIP: Whenever opening a website NOT YET open on screen, pass `search_url` or direct HTTPS `url` (e.g. https://docs.new for a new Google Doc) AND set `open_only: true` if no extra clicks/typing are needed — it opens in 5 ms and returns the loaded screenshot! NEVER hallucinate search URLs or pass `url` when the user is already on the target site and says 'suche hier...' / 'search here...'.",
            "parameters": {
                "type": "object",
                "properties": {
                    "goal": {
                        "type": "string",
                        "description": "The complete user goal to perform on the desktop, including exact app names, search terms, URLs, or contact names mentioned by the user."
                    },
                    "url": {
                        "type": "string",
                        "description": "Optional direct HTTPS URL ONLY when opening a website that is NOT YET open on screen. NEVER pass `url` when the user is already on that website and says 'suche hier...', 'klick auf...', or wants to use the search bar/UI inside the current tab!"
                    },
                    "open_only": {
                        "type": "boolean",
                        "description": "Set true when opening `url` (or an app) and visually showing/reading the resulting page completes the request with no extra clicks/typing needed (10x faster!)."
                    },
                    "long_horizon": {
                        "type": "boolean",
                        "description": "Set true for ANY continuous or multi-step autonomous task — playing full games move-after-move or round-after-round (Chess on Lichess/Chess.com, Krillion, 2048, Wordle, etc. whenever the user says 'spiel gegen ihn', 'spiel Schach', 'spiel weiter', 'spiel für mich', 'play against him', 'keep playing'), shopping cart flows, filling multi-field forms, or complex multi-screen navigation — so Opal uses its deep long-horizon executor (up to 180 steps + built-in chess engine) and NEVER stops after 1 move!"
                    }
                },
                "required": ["goal"]
            }
        }),
        json!({
            "name": "web_search",
            "description": "Ultra-fast (~1s) live Google Search for pure spoken Q&A facts, price comparisons, news, sports scores, or weather ONLY when the user is NOT asking to open or visually show a website on their screen (e.g. 'Wie viel kostet...', 'Vergleich das mal mit deutschen Supermärkten'). If the user says 'zeig mir' or 'öffne die Website', use `desktop_task` instead!",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Clear search question or comparison query (e.g. 'Aktuelle Preise für eine Mango bei Rewe, Edeka und Aldi in Deutschland')."
                    }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "run_agent",
            "description": "Run a locally installed agentic CLI completely headlessly in the background (NO terminal window, NO terminal tabs!) on the user's existing subscription: supports Antigravity (`antigravity` / `agy` — full Obsidian Second Brain Vault, Gmail, Calendar), Claude Code (`claude_code` / `claude`), OpenAI Codex (`codex`), and Gemini CLI (`gemini_cli`). Use this ONLY for coding, debugging, editing local files/repos, git, Obsidian Second Brain Vault lookups, emails, or school notes. For ordinary live web facts/prices/news, use `web_search` instead!",
            "parameters": {
                "type": "object",
                "properties": {
                    "prompt": {
                        "type": "string",
                        "description": "The complete task, coding instruction, or Obsidian Vault lookup to pass to the local agent."
                    },
                    "agent": {
                        "type": "string",
                        "enum": ["auto", "antigravity", "claude_code", "codex", "gemini_cli"],
                        "description": "Which local agent to invoke. Use 'auto' (default) to pick the best installed agent, or specify 'antigravity', 'claude_code', 'codex', or 'gemini_cli' when the user names one."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["quick", "deep"],
                        "description": "Use 'quick' (default, fast Gemini 4 Hydrogen Low) for Vault lookups, notes, and short tasks; use 'deep' (Gemini Helium Medium) ONLY for complex multi-file coding or deep debugging."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Optional absolute working directory path for coding/repo tasks (e.g. C:\\Users\\Simon\\project)."
                    }
                },
                "required": ["prompt"]
            }
        }),
        json!({
            "name": "stay_silent",
            "description": "Stay 100% silent without speaking a single word or sound. Call this IMMEDIATELY whenever heard speech is NOT addressed to you — for example: the user is talking to a friend, colleague, family member, or Discord teammate; background YouTube/Twitch/TV/music audio; muttering or thinking aloud to themselves; or ambient room chatter.",
            "parameters": {
                "type": "object",
                "properties": {
                    "reason": {
                        "type": "string",
                        "enum": ["side_conversation", "background_media", "self_talk", "noise"],
                        "description": "Why this speech was not directed at you."
                    }
                },
                "required": ["reason"]
            }
        }),
        json!({
            "name": "highlight_on_screen",
            "description": "Draw a real live pulsing Liquid Glass spotlight frame, label, and pointer directly on the user's Windows 11 screen around any visible button, input field, menu, or region WITHOUT clicking it. ALWAYS call this whenever the user asks 'zeig mir auf dem Bildschirm...', 'markier mir...', 'wo kann ich ... klicken/posten?', 'highlight...', or 'teach me where to click'. NEVER claim you marked or highlighted something without actually calling this tool!",
            "parameters": {
                "type": "object",
                "properties": {
                    "box_2d": {
                        "type": "array",
                        "description": "Tight [ymin, xmin, ymax, xmax] bounding box in 0..1000 integers (0=top/left, 1000=bottom/right) around the exact UI element on your latest live screen frame.",
                        "items": { "type": "integer", "minimum": 0, "maximum": 1000 }
                    },
                    "label": {
                        "type": "string",
                        "description": "Short helpful callout label shown next to the highlight box (e.g. 'Hier klicken zum Posten', 'Recommended Charts')."
                    },
                    "target": {
                        "type": "string",
                        "description": "Exact visible label or icon description to refine, e.g. 'Search bar' or 'Insert Chart'."
                    },
                    "duration_sec": {
                        "type": "number",
                        "description": "How many seconds to keep the highlight visible (default 6.5, range 2..15)."
                    }
                },
                "required": ["box_2d", "label"]
            }
        }),
        json!({
            "name": "clear",
            "description": "Clear any annotations currently drawn on the screen overlay.",
            "parameters": {"type": "object", "properties": {}, "required": []}
        }),
        json!({
            "name": "stop",
            "description": "Shut down and exit the DeskDive assistant session immediately. Never call stop for a normal user request.",
            "parameters": {"type": "object", "properties": {}, "required": []}
        }),
    ]
}

pub(super) fn chat_update(
    name: &str,
    args: Value,
) -> Result<(Update, FinishOnSuccess), ModelError> {
    let finish = match args.get("finish_on_success") {
        None | Some(Value::Null | Value::Bool(false)) => FinishOnSuccess::Never,
        Some(Value::Bool(true)) => FinishOnSuccess::for_tool(name),
        Some(_) => {
            let err = invalid("finish_on_success must be a boolean");
            warn_rejected(name, &args, &err);
            return Err(err);
        }
    };
    Ok((update(name, args)?, finish))
}

fn normalize_point_obj(point: &mut Value) {
    if let Some([x, y]) = point.as_array().map(Vec::as_slice)
        && let (Some(xf), Some(yf)) = (x.as_f64(), y.as_f64())
    {
        *point = json!({"x": xf, "y": yf});
    }
    let Some(obj) = point.as_object_mut() else {
        return;
    };
    let x = obj.get("x").and_then(Value::as_f64);
    let y = obj.get("y").and_then(Value::as_f64);
    if let (Some(mut xf), Some(mut yf)) = (x, y)
        && xf.is_finite()
        && yf.is_finite()
    {
        if (xf > 1.0 || yf > 1.0)
            && (-10.0..=1010.0).contains(&xf)
            && (-10.0..=1010.0).contains(&yf)
        {
            xf = (xf / 1000.0).clamp(0.0, 1.0);
            yf = (yf / 1000.0).clamp(0.0, 1.0);
        }
        if (-0.02..0.0).contains(&xf) {
            xf = 0.0;
        } else if (1.0..=1.02).contains(&xf) {
            xf = 1.0;
        }
        if (-0.02..0.0).contains(&yf) {
            yf = 0.0;
        } else if (1.0..=1.02).contains(&yf) {
            yf = 1.0;
        }
        obj.insert("x".into(), json!(xf));
        obj.insert("y".into(), json!(yf));
    }
}

fn box2d_to_point(arr: &[Value]) -> Option<Value> {
    if arr.len() != 4 {
        return None;
    }
    let vals: Vec<f64> = arr.iter().map(Value::as_f64).collect::<Option<Vec<_>>>()?;
    let [ymin, xmin, ymax, xmax] = [vals[0], vals[1], vals[2], vals[3]];
    if ![ymin, xmin, ymax, xmax]
        .into_iter()
        .all(|n| n.is_finite() && (-10.0..=1010.0).contains(&n))
    {
        return None;
    }
    let scale = if ymin > 1.0 || xmin > 1.0 || ymax > 1.0 || xmax > 1.0 {
        1000.0
    } else {
        1.0
    };
    let x = ((xmin + xmax) * 0.5 / scale).clamp(0.0, 1.0);
    let y = ((ymin + ymax) * 0.5 / scale).clamp(0.0, 1.0);
    Some(json!({"x": x, "y": y}))
}

fn normalize_target_obj(target: &mut Value) {
    if let Some(text) = target.as_str() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            *target = json!({"query": trimmed});
        }
        return;
    }
    if target.is_array() {
        if let Some(arr) = target.as_array()
            && arr.len() == 4
            && let Some(pt) = box2d_to_point(arr)
        {
            *target = json!({"point": pt});
            return;
        }
        let mut p = target.take();
        normalize_point_obj(&mut p);
        if p.is_object() {
            *target = json!({"point": p});
        }
        return;
    }
    let Some(obj) = target.as_object_mut() else {
        return;
    };
    // Strip null fields first (e.g. `{"query":"OK","point":null}`) so strict single-key
    // target validation never rejects optional null properties emitted by Gemini/OpenAI.
    obj.retain(|_, v| !v.is_null());

    // Deterministic priority: box_2d -> point -> query.
    if let Some(box_arr) = obj.get("box_2d").and_then(Value::as_array)
        && let Some(pt) = box2d_to_point(box_arr)
    {
        *target = json!({"point": pt});
        return;
    }
    if obj.contains_key("x") && obj.contains_key("y") && !obj.contains_key("point") {
        let mut p = target.take();
        normalize_point_obj(&mut p);
        *target = json!({"point": p});
        return;
    }
    if let Some(mut p) = obj.remove("point") {
        normalize_point_obj(&mut p);
        let valid_xy = p.as_object().is_some_and(|o| {
            o.get("x").and_then(Value::as_f64).is_some()
                && o.get("y").and_then(Value::as_f64).is_some()
        });
        if valid_xy {
            *target = json!({"point": p});
            return;
        }
        if let Some(q) = obj
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *target = json!({"query": q});
            return;
        }
        *target = json!({"point": p});
        return;
    }
    if let Some(node_val) = obj.get("node")
        && obj.len() == 1
        && integer::<u64>(node_val, "target.node").is_ok_and(|id| id >= 1)
    {
        return;
    }
    if let Some(q) = obj
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        *target = json!({"query": q});
    }
}

/// Normalize common Gemini tool-call conventions (such as [0, 1000] vision
/// coordinates, pixel scroll deltas, or string key chords) before strict validation.
pub(super) fn normalize_gemini_call(name: &str, args: &mut Value) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    // Support top-level `box_2d: [ymin, xmin, ymax, xmax]` directly on pointer tools for 0ms grounding.
    if matches!(name, "click" | "move" | "scroll" | "inspect")
        && !obj.contains_key("target")
        && let Some(box_arr) = obj.remove("box_2d")
        && let Some(arr) = box_arr.as_array()
        && let Some(pt) = box2d_to_point(arr)
    {
        obj.insert("target".into(), json!({"point": pt}));
    }
    for key in ["target", "from", "to"] {
        if let Some(v) = obj.get_mut(key) {
            if matches!(name, "arrow") {
                normalize_point_obj(v);
            } else if !matches!(name, "semantic_action") {
                normalize_target_obj(v);
            }
        }
    }
    for key in ["center", "at"] {
        if let Some(v) = obj.get_mut(key) {
            normalize_point_obj(v);
        }
    }
    if name == "semantic_action" {
        let intent = obj
            .get("intent")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        if intent.eq_ignore_ascii_case("clipboard_paste")
            && matches!(obj.get("target"), None | Some(Value::Null))
        {
            obj.insert("target".into(), json!(""));
        }
        if intent.eq_ignore_ascii_case("take_screenshot")
            && matches!(obj.get("target"), None | Some(Value::Null))
        {
            obj.insert("target".into(), json!("window"));
        }
        let target_str = obj
            .get("target")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let needs_effect = obj
            .get("expected_effect")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty());
        if needs_effect && !intent.is_empty() {
            let effect = if target_str.is_empty() {
                intent
            } else {
                format!("{intent} {target_str}")
            };
            obj.insert("expected_effect".into(), json!(effect));
        }
    }
    if name == "wait_for"
        && let Some(cond) = obj.get("condition").and_then(Value::as_str)
    {
        obj.insert("condition".into(), json!(cond.trim().to_ascii_lowercase()));
    }
    if name == "click"
        && let Some(btn) = obj.get("button").and_then(Value::as_str)
    {
        let lower = btn.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "left" | "middle" | "right") {
            obj.insert("button".into(), json!(lower));
        }
    }
    if name == "scroll"
        && let Some(d) = obj.get("delta").and_then(Value::as_f64)
        && d.is_finite()
    {
        let ticks = if d.abs() > 20.0 {
            (d / 40.0).round() as i32
        } else {
            d.round() as i32
        };
        let clamped = if ticks == 0 {
            if d < 0.0 { -3 } else { 3 }
        } else {
            ticks.clamp(-20, 20)
        };
        obj.insert("delta".into(), json!(clamped));
    }
    if name == "key"
        && let Some(chord) = obj.get("chord").and_then(Value::as_str)
    {
        let parts: Vec<Value> = chord
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .collect();
        if !parts.is_empty() {
            obj.insert("chord".into(), Value::Array(parts));
        }
    }
    if name == "annotate"
        && let Some(shapes) = obj.get_mut("shapes").and_then(Value::as_array_mut)
    {
        for shape in shapes {
            if let Some(sobj) = shape.as_object_mut() {
                if let Some(circle) = sobj.get_mut("circle").and_then(Value::as_object_mut)
                    && let Some(c) = circle.get_mut("center")
                {
                    normalize_point_obj(c);
                }
                if let Some(arrow) = sobj.get_mut("arrow").and_then(Value::as_object_mut) {
                    for endpoint in ["from", "to"] {
                        if let Some(p) = arrow.get_mut(endpoint) {
                            normalize_point_obj(p);
                        }
                    }
                }
                if let Some(label) = sobj.get_mut("label").and_then(Value::as_object_mut)
                    && let Some(at) = label.get_mut("at")
                {
                    normalize_point_obj(at);
                }
            }
        }
    }
}

// Only declared field names and numbers in numeric fields are safe to show.
// The schema also bounds recursion and output size regardless of the payload.
fn sanitized(args: &Value, schema: &Value) -> Value {
    match args {
        Value::Object(fields) => {
            let mut summary = serde_json::Map::new();
            if let Some(properties) = schema["properties"].as_object() {
                for (key, property) in properties {
                    if let Some(value) = fields.get(key) {
                        summary.insert(key.clone(), sanitized(value, property));
                    }
                }
            }
            if fields.len() > summary.len() {
                summary.insert("extra_fields".into(), json!(fields.len() - summary.len()));
            }
            Value::Object(summary)
        }
        Value::Number(_) if matches!(schema["type"].as_str(), Some("number" | "integer")) => {
            args.clone()
        }
        Value::Number(_) => json!("<number>"),
        Value::String(_) => json!("<string>"),
        Value::Array(items) => json!({"items":items.len()}),
        Value::Bool(_) | Value::Null => args.clone(),
    }
}

pub(super) fn warn_rejected(name: &str, args: &Value, error: &ModelError) {
    static ALL_SCHEMAS: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    let schemas = ALL_SCHEMAS.get_or_init(|| {
        let mut all = chat_declarations(super::MotorMode::Unspecified);
        all.push(gemini_draw_declaration());
        all.push(gemini_chess_play_declaration());
        all.extend(skydive_live_declarations());
        all
    });
    let tool = schemas
        .iter()
        .find(|tool| tool["name"] == name)
        .cloned()
        .unwrap_or_default();
    tracing::warn!(
        tool = tool["name"].as_str().unwrap_or("<unknown>"),
        reason = %error,
        args = %sanitized(args, &tool["parameters"]),
        "Rejected desktop tool call"
    );
}

pub(super) fn update(name: &str, args: Value) -> Result<Update, ModelError> {
    parse(name, &args)
        .and_then(validated)
        .inspect_err(|error| warn_rejected(name, &args, error))
}

fn invalid(message: impl Into<String>) -> ModelError {
    ModelError::Protocol(message.into())
}

// Live can encode an integer as 1.0. Never round fractional values or
// saturate a conversion. Keep native JSON integers at their full precision.
fn integer<T: TryFrom<i128>>(value: &Value, expected: &str) -> Result<T, ModelError> {
    value
        .as_number()
        .and_then(|n| {
            n.as_i128().or_else(|| {
                let f = n.as_f64()?;
                (f.fract() == 0.0 && f.abs() < (1u64 << 53) as f64).then_some(f as i128)
            })
        })
        .and_then(|n| T::try_from(n).ok())
        .ok_or_else(|| invalid(expected))
}

fn point(value: &Value, field: &str) -> Result<NormPoint, ModelError> {
    let axis = |key: &str| {
        value[key]
            .as_f64()
            .ok_or_else(|| invalid(format!("{field}.{key} must be a number in [0,1]")))
    };
    Ok(NormPoint {
        x: axis("x")?,
        y: axis("y")?,
    })
}

fn rect(value: &Value, field: &str) -> Result<Rect, ModelError> {
    Ok(Rect {
        x: integer(
            &value["x"],
            &format!("{field}.x must be a signed 32-bit pixel coordinate"),
        )?,
        y: integer(
            &value["y"],
            &format!("{field}.y must be a signed 32-bit pixel coordinate"),
        )?,
        width: integer(
            &value["width"],
            &format!("{field}.width must be a positive 32-bit integer in pixels"),
        )?,
        height: integer(
            &value["height"],
            &format!("{field}.height must be a positive 32-bit integer in pixels"),
        )?,
    })
}

fn overlay_shape(value: &Value, index: usize) -> Result<OverlayShape, ModelError> {
    let prefix = format!("shapes[{index}]");
    let Some(entries) = value.as_object().filter(|entries| entries.len() == 1) else {
        return Err(invalid(format!(
            "{prefix} must be an object specifying exactly one of circle, box, arrow or label"
        )));
    };
    let (kind, body) = entries.iter().next().expect("checked len == 1");
    let kind = match kind.as_str() {
        "circle" | "box" | "arrow" | "label" => kind.as_str(),
        _ => {
            return Err(invalid(format!(
                "{prefix} must specify one of circle, box, arrow or label"
            )));
        }
    };
    if !body.is_object() {
        return Err(invalid(format!("{prefix}.{kind} must be a JSON object")));
    }
    match kind {
        "circle" => Ok(OverlayShape::Circle {
            center: point(&body["center"], &format!("{prefix}.circle.center"))?,
            radius_px: body["radius_px"].as_f64().ok_or_else(|| {
                invalid(format!(
                    "{prefix}.circle.radius_px must be a positive number in pixels"
                ))
            })?,
        }),
        "box" => Ok(OverlayShape::Box {
            bounds: rect(&body["bounds"], &format!("{prefix}.box.bounds"))?,
        }),
        "arrow" => Ok(OverlayShape::Arrow {
            from: point(&body["from"], &format!("{prefix}.arrow.from"))?,
            to: point(&body["to"], &format!("{prefix}.arrow.to"))?,
        }),
        "label" => Ok(OverlayShape::Label {
            at: point(&body["at"], &format!("{prefix}.label.at"))?,
            text: body["text"]
                .as_str()
                .map(String::from)
                .ok_or_else(|| invalid(format!("{prefix}.label.text must be a string")))?,
        }),
        _ => Err(invalid(format!(
            "{prefix} must specify one of circle, box, arrow or label"
        ))),
    }
}

fn target(value: &Value, field: &str) -> Result<Target, ModelError> {
    if let Some(query) = value.as_str() {
        let trimmed = query.trim();
        let stripped = trimmed
            .get(..6)
            .filter(|prefix| prefix.eq_ignore_ascii_case("query:"))
            .map(|_| trimmed[6..].trim())
            .filter(|rest| !rest.is_empty());
        return Ok(Target::Query(stripped.unwrap_or(query).into()));
    }
    if let Some(fields) = value.as_object().filter(|fields| fields.len() == 1) {
        if let Some(query) = fields.get("query").and_then(Value::as_str) {
            return Ok(Target::Query(query.into()));
        }
        if let Some(p) = fields.get("point") {
            return point(p, &format!("{field}.point")).map(Target::Point);
        }
        if let Some(n) = fields.get("node") {
            let id: u64 = integer(n, &format!("{field}.node must be a positive integer"))?;
            if id == 0 {
                return Err(invalid(format!("{field}.node must be >= 1")));
            }
            return Ok(Target::Node(id));
        }
    }
    Err(invalid(format!(
        r#"{field} must contain exactly one of {{"query":"label"}}, {{"node":12}}, or {{"point":{{"x":0.5,"y":0.5}}}} with coordinates in [0,1]"#
    )))
}

fn parse(name: &str, args: &Value) -> Result<Update, ModelError> {
    if !args.is_object() {
        return Err(invalid("Tool arguments must be a JSON object"));
    }
    let string = |key: &str| {
        args[key]
            .as_str()
            .map(String::from)
            .ok_or_else(|| invalid(format!("{key} must be a string")))
    };
    let action = match name {
        "annotate" => {
            let shapes = match args.get("shapes") {
                Some(Value::Array(shapes)) if !shapes.is_empty() && shapes.len() <= 16 => shapes,
                _ => {
                    return Err(invalid(
                        "shapes must contain a non-empty array of 1 to 16 overlay shapes",
                    ));
                }
            };
            let changes = shapes
                .iter()
                .enumerate()
                .map(|(i, shape)| overlay_shape(shape, i))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(Update::SceneDelta {
                base_revision: 0,
                changes,
            });
        }
        "semantic_action" => {
            let intent = string("intent")?;
            let intent_lower = intent.trim().to_ascii_lowercase();
            if !matches!(
                intent_lower.as_str(),
                "focus_window"
                    | "launch_app"
                    | "open_url"
                    | "search_url"
                    | "take_screenshot"
                    | "clipboard_paste"
                    | "clipboard_paste_files"
                    | "ui_interact"
            ) {
                return Err(invalid(
                    "intent must be one of focus_window, launch_app, open_url, search_url, take_screenshot, clipboard_paste, clipboard_paste_files, or ui_interact",
                ));
            }
            return Ok(Update::SemanticAction {
                intent: intent_lower,
                target: string("target")?,
                expected_effect: string("expected_effect")?,
            });
        }
        "text" => Action::Text(string("text")?),
        "wait" => Action::Wait(Duration::from_millis(integer(
            &args["ms"],
            "ms must be a nonnegative integer in milliseconds",
        )?)),
        "wait_for" => {
            let cond_str = string("condition")?.trim().to_ascii_lowercase();
            let req_text = || -> Result<String, ModelError> {
                let s = string("text")?;
                if s.trim().is_empty() {
                    return Err(invalid("wait_for.text must be a nonblank string"));
                }
                Ok(s)
            };
            let condition = match cond_str.as_str() {
                "change" => WaitCondition::Change,
                "text_appears" => WaitCondition::TextAppears(req_text()?),
                "text_gone" => WaitCondition::TextGone(req_text()?),
                "title_contains" => WaitCondition::TitleContains(req_text()?),
                _ => {
                    return Err(invalid(
                        "condition must be change, text_appears, text_gone, or title_contains",
                    ));
                }
            };
            let timeout_ms: u64 = match args.get("timeout_ms") {
                None | Some(Value::Null) => 5_000,
                Some(v) => integer(v, "timeout_ms must be an integer in [1,10000]")?,
            };
            let poll_ms: Option<u64> = match args.get("poll_ms") {
                None | Some(Value::Null) => None,
                Some(v) => Some(integer(v, "poll_ms must be an integer in [50,2000]")?),
            };
            Action::WaitFor {
                condition,
                timeout_ms,
                poll_ms,
                roi: None,
                min_change_fraction: None,
            }
        }
        "press_hold" => Action::PressHold {
            key: string("key")?,
            duration_ms: integer(
                &args["duration_ms"],
                "duration_ms must be an integer in [1,3000]",
            )?,
        },
        "stop" => Action::Stop,
        "clear" => Action::Clear,
        "move" => Action::Move {
            target: target(&args["target"], "target")?,
        },
        "click" => Action::Click {
            target: target(&args["target"], "target")?,
            button: match args.get("button") {
                None | Some(Value::Null) => MouseButton::Left,
                Some(value) => match value.as_str() {
                    Some("left") => MouseButton::Left,
                    Some("middle") => MouseButton::Middle,
                    Some("right") => MouseButton::Right,
                    _ => return Err(invalid("button must be left, middle or right")),
                },
            },
            count: match args.get("count") {
                None | Some(Value::Null) => 1,
                Some(n) => integer(n, "count must be an integer in [1,255]")?,
            },
        },
        "drag" => Action::Drag {
            from: target(&args["from"], "from")?,
            to: target(&args["to"], "to")?,
        },
        "draw" => {
            let raw = args
                .get("strokes")
                .and_then(Value::as_array)
                .filter(|s| !s.is_empty() && s.len() <= 24)
                .ok_or_else(|| invalid("strokes must be a non-empty array of 1 to 24 strokes"))?;
            let mut strokes = Vec::with_capacity(raw.len());
            for (si, stroke_val) in raw.iter().enumerate() {
                let pts = stroke_val
                    .as_array()
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| {
                        invalid(format!("strokes[{si}] must be a non-empty point array"))
                    })?;
                let parsed = pts
                    .iter()
                    .enumerate()
                    .map(|(pi, pt)| point(pt, &format!("strokes[{si}][{pi}]")))
                    .collect::<Result<Vec<_>, _>>()?;
                strokes.push(parsed);
            }
            Action::Draw { strokes }
        }
        "scroll" => Action::Scroll {
            target: target(&args["target"], "target")?,
            delta: integer(&args["delta"], "delta must be a signed 32-bit integer")?,
        },
        "key" => Action::Key {
            chord: Vec::<String>::deserialize(&args["chord"]).map_err(|_| {
                invalid(r#"chord must be an array of key names, e.g. ["Ctrl","L"]"#)
            })?,
        },
        "inspect" => Action::Inspect {
            target: args
                .get("target")
                .filter(|v| !v.is_null())
                .map(|v| target(v, "target"))
                .transpose()?,
        },
        "circle" => Action::Circle {
            center: point(&args["center"], "center")?,
            radius_px: args["radius_px"]
                .as_f64()
                .ok_or_else(|| invalid("radius_px must be a positive number in pixels"))?,
        },
        "box" => Action::Box {
            bounds: rect(&args["bounds"], "bounds")?,
        },
        "arrow" => Action::Arrow {
            from: point(&args["from"], "from")?,
            to: point(&args["to"], "to")?,
        },
        "label" => Action::Label {
            at: point(&args["at"], "at")?,
            text: string("text")?,
        },
        _ => {
            return Err(invalid(
                "Unknown desktop tool. Use a declared function name.",
            ));
        }
    };
    Ok(Update::Ready(action))
}

pub fn valid_point(p: NormPoint) -> bool {
    (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y)
}

fn check_point(field: &str, p: NormPoint) -> Result<(), ModelError> {
    if valid_point(p) {
        return Ok(());
    }
    let axis = if (0.0..=1.0).contains(&p.x) { "y" } else { "x" };
    Err(invalid(format!(
        "{field}.{axis} must be in [0,1]. Express x and y as fractions of screen width and height."
    )))
}

fn check_target(field: &str, target: &Target) -> Result<(), ModelError> {
    match target {
        Target::Point(p) => check_point(&format!("{field}.point"), *p),
        Target::Query(query) if query.trim().is_empty() => {
            Err(invalid(format!("{field}.query must be a nonblank string")))
        }
        Target::Query(_) => Ok(()),
        Target::Node(0) => Err(invalid(format!("{field}.node must be >= 1"))),
        Target::Node(_) => Ok(()),
    }
}

fn valid_circle(center: NormPoint, radius_px: f64) -> bool {
    valid_point(center) && radius_px.is_finite() && radius_px > 0.0
}

/// Also check typed updates arriving from the aggregate adapter or batch scene deltas.
pub fn validated(update: Update) -> Result<Update, ModelError> {
    // Only the aggregate gateway supplies typed cancellations here. Preserve
    // the distinction from the locally generated Live tool withdrawal even
    // when the gateway happens to send the same reason.
    if let Update::Cancelled(reason) = &update
        && reason == Update::LIVE_TOOL_CANCELLED
    {
        return Ok(Update::Cancelled(format!("Gateway: {reason}")));
    }
    if let Update::SemanticAction {
        intent,
        target,
        expected_effect,
    } = &update
    {
        if intent.trim().is_empty() {
            return Err(invalid("intent must be a nonblank string"));
        }
        let intent_lower = intent.trim().to_ascii_lowercase();
        if target.trim().is_empty()
            && !matches!(intent_lower.as_str(), "clipboard_paste" | "take_screenshot")
        {
            return Err(invalid("target must be a nonblank string"));
        }
        if intent_lower == "take_screenshot"
            && !matches!(
                target.trim().to_ascii_lowercase().as_str(),
                "" | "window" | "screen"
            )
        {
            return Err(invalid("take_screenshot target must be window or screen"));
        }
        if expected_effect.trim().is_empty() {
            return Err(invalid("expected_effect must describe the expected change"));
        }
    }
    if let Update::SceneDelta { changes, .. } = &update {
        for (i, shape) in changes.iter().enumerate() {
            match shape {
                OverlayShape::Circle { center, radius_px } => {
                    check_point(&format!("shapes[{i}].circle.center"), *center)?;
                    if !valid_circle(*center, *radius_px) {
                        return Err(invalid(format!(
                            "shapes[{i}].circle.radius_px must be a positive number in pixels"
                        )));
                    }
                }
                OverlayShape::Box { bounds } => {
                    if bounds.width == 0 || bounds.height == 0 {
                        return Err(invalid(format!(
                            "shapes[{i}].box.bounds.width and .height must be positive pixel counts"
                        )));
                    }
                }
                OverlayShape::Arrow { from, to } => {
                    check_point(&format!("shapes[{i}].arrow.from"), *from)?;
                    check_point(&format!("shapes[{i}].arrow.to"), *to)?;
                }
                OverlayShape::Label { at, .. } => {
                    check_point(&format!("shapes[{i}].label.at"), *at)?;
                }
            }
        }
        return Ok(update);
    }
    let Update::Ready(action) = &update else {
        return Ok(update);
    };
    match action {
        Action::Click { count: 0, .. } => {
            return Err(invalid("count must be an integer in [1,255]"));
        }
        Action::Click { target, .. }
        | Action::Move { target }
        | Action::Inspect {
            target: Some(target),
        } => check_target("target", target)?,
        Action::Scroll { target, delta } => {
            check_target("target", target)?;
            if *delta == 0 || !(-20..=20).contains(delta) {
                return Err(invalid(
                    "scroll.delta must be a nonzero integer in [-20,20]",
                ));
            }
        }
        Action::Drag { from, to } => {
            check_target("from", from)?;
            check_target("to", to)?;
        }
        Action::Draw { strokes } => {
            if strokes.is_empty() {
                return Err(invalid("strokes must be non-empty"));
            }
            for (si, stroke) in strokes.iter().enumerate() {
                if stroke.is_empty() {
                    return Err(invalid(format!("strokes[{si}] must be non-empty")));
                }
                for (pi, p) in stroke.iter().enumerate() {
                    check_point(&format!("strokes[{si}][{pi}]"), *p)?;
                }
            }
        }
        Action::Key { chord } => {
            if chord.is_empty() || chord.iter().any(|k| k.trim().is_empty()) {
                return Err(invalid(
                    "chord must be a nonempty array of nonblank key names",
                ));
            }
        }
        Action::PressHold { key, duration_ms } => {
            if key.trim().is_empty() {
                return Err(invalid("key must be a nonblank key name"));
            }
            if !(1..=3000).contains(duration_ms) {
                return Err(invalid("duration_ms must be an integer in [1,3000]"));
            }
        }
        Action::WaitFor {
            condition,
            timeout_ms,
            poll_ms,
            min_change_fraction,
            ..
        } => {
            if *timeout_ms == 0 || *timeout_ms > 10_000 {
                return Err(invalid("timeout_ms must be an integer in [1,10000]"));
            }
            if let Some(p) = poll_ms
                && !(50..=2_000).contains(p)
            {
                return Err(invalid("poll_ms must be an integer in [50,2000]"));
            }
            if let Some(f) = min_change_fraction
                && (!f.is_finite() || !(0.0..=1.0).contains(f))
            {
                return Err(invalid("min_change_fraction must be in [0,1]"));
            }
            match condition {
                WaitCondition::TextAppears(s)
                | WaitCondition::TextGone(s)
                | WaitCondition::TitleContains(s)
                    if s.trim().is_empty() =>
                {
                    return Err(invalid("wait_for.text must be a nonblank string"));
                }
                _ => {}
            }
        }
        Action::Circle { center, radius_px } => {
            check_point("center", *center)?;
            if !valid_circle(*center, *radius_px) {
                return Err(invalid("radius_px must be a positive number in pixels"));
            }
        }
        Action::Box { bounds } => {
            if bounds.width == 0 || bounds.height == 0 {
                return Err(invalid(
                    "bounds.width and bounds.height must be positive pixel counts",
                ));
            }
        }
        Action::Arrow { from, to } => {
            check_point("from", *from)?;
            check_point("to", *to)?;
        }
        Action::Label { at, .. } => check_point("at", *at)?,
        Action::Inspect { target: None }
        | Action::Text(_)
        | Action::Wait(_)
        | Action::Stop
        | Action::Clear => {}
    }
    Ok(update)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Scene {
    pub observation_id: Option<u64>,
    pub revision: u64,
}

impl Scene {
    pub fn event(
        self,
        ctx: &Ctx,
        seq: &mut u64,
        command_id: String,
        mut update: Update,
    ) -> BrainEvent {
        *seq += 1;
        if let Update::SceneDelta { base_revision, .. } = &mut update {
            *base_revision = self.revision;
        }
        BrainEvent::Update {
            envelope: Envelope {
                session_id: ctx.session_id.clone(),
                generation_id: ctx.generation_id,
                seq: *seq,
                command_id,
                observation_id: self.observation_id,
                scene_revision: self.revision,
            },
            update,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_delta_allows_clear_and_checks_every_shape() {
        let delta = |changes| Update::SceneDelta {
            base_revision: 13,
            changes,
        };
        assert_eq!(validated(delta(vec![])).unwrap(), delta(vec![]));
        let circle = |radius_px| OverlayShape::Circle {
            center: NormPoint { x: 0.5, y: 0.5 },
            radius_px,
        };
        assert!(validated(delta(vec![circle(0.5); 17])).is_ok());
        assert!(validated(delta(vec![circle(0.5), circle(f64::INFINITY)])).is_err());
    }

    #[test]
    fn annotate_requires_one_to_sixteen_shapes() {
        let shape = json!({"circle":{"center":{"x":0.5,"y":0.5},"radius_px":0.5}});
        for count in [0, 16, 17] {
            let args = json!({"shapes":vec![shape.clone(); count]});
            assert_eq!(update("annotate", args).is_ok(), count == 16, "{count}");
        }
        assert!(update("annotate", json!({})).is_err());
        assert!(update("annotate", json!({"shapes":shape})).is_err());
    }

    #[test]
    fn annotate_reuses_strict_field_parsers_and_reports_indexed_paths() {
        assert_eq!(
            update(
                "annotate",
                json!({"shapes":[
                    {"box":{"bounds":{"x":-5.0,"y":0,"width":8.0,"height":1}}}
                ]})
            )
            .unwrap(),
            Update::SceneDelta {
                base_revision: 0,
                changes: vec![OverlayShape::Box {
                    bounds: Rect {
                        x: -5,
                        y: 0,
                        width: 8,
                        height: 1,
                    },
                }],
            }
        );

        let err = update(
            "annotate",
            json!({"shapes":[{"circle":{"center":[0.5, 0.5],"radius_px":12}}]}),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("shapes[0].circle.center.x"),
            "{err}"
        );

        let err = update(
            "annotate",
            json!({"shapes":[
                {"label":{"at":{"x":0.1,"y":0.2},"text":"ok"}},
                {"circle":{"center":{"x":0.5,"y":0.5},"radius_px":null}}
            ]}),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("shapes[1].circle.radius_px"),
            "{err}"
        );

        let err = update(
            "annotate",
            json!({"shapes":[
                {"circle":{"center":{"x":0.5,"y":0.5},"radius_px":4},"clear":{}}
            ]}),
        )
        .unwrap_err();
        assert!(err.to_string().contains("shapes[0]"), "{err}");

        let err = update("annotate", json!({"shapes":["bad"]})).unwrap_err();
        assert!(err.to_string().contains("shapes[0]"), "{err}");

        let err = update("annotate", json!({"shapes":[{"PRIVATE":null}]})).unwrap_err();
        assert!(
            err.to_string().contains("shapes[0]") && !err.to_string().contains("PRIVATE"),
            "{err}"
        );
    }

    #[test]
    fn highlight_schema_has_optional_target_and_finish_on_success_supports_draw_and_semantic() {
        let live = skydive_live_declarations();
        let hl = live
            .iter()
            .find(|d| d["name"] == "highlight_on_screen")
            .expect("highlight_on_screen declaration");
        assert_eq!(hl["parameters"]["properties"]["target"]["type"], "string");
        let req = hl["parameters"]["required"].as_array().unwrap();
        assert!(req.iter().any(|v| v == "box_2d"));
        assert!(req.iter().any(|v| v == "label"));
        assert!(!req.iter().any(|v| v == "target"));

        let (_, draw_finish) = chat_update(
            "draw",
            json!({
                "strokes": [[{"x": 0.2, "y": 0.3}, {"x": 0.5, "y": 0.6}]],
                "finish_on_success": true
            }),
        )
        .unwrap();
        assert_eq!(draw_finish, FinishOnSuccess::OnExecuted);

        let mut sem_args = json!({
            "intent": "clipboard_paste"
        });
        normalize_gemini_call("semantic_action", &mut sem_args);
        let (_, sem_finish) = chat_update("semantic_action", sem_args).unwrap();
        assert_eq!(sem_finish, FinishOnSuccess::Never);
    }

    #[test]
    fn normalizes_null_target_fields_point_range_and_thousand_scale_draw() {
        // Strips null point so {"query":"OK","point":null} succeeds cleanly
        let mut click_args = json!({"target": {"query": "OK", "point": null}});
        normalize_gemini_call("click", &mut click_args);
        assert!(update("click", click_args).is_ok());

        // Deterministic priority: box_2d -> point -> query
        let mut prio = json!({
            "target": {
                "box_2d": [100, 200, 300, 400],
                "point": {"x": 0.9, "y": 0.9},
                "query": "OK"
            }
        });
        normalize_gemini_call("click", &mut prio);
        let x = prio["target"]["point"]["x"].as_f64().unwrap();
        let y = prio["target"]["point"]["y"].as_f64().unwrap();
        assert!((x - 0.3).abs() < 1e-6);
        assert!((y - 0.2).abs() < 1e-6);

        // Point [-10..=1010] clamping
        let mut edge = json!({"target": {"point": {"x": 1005, "y": -5}}});
        normalize_gemini_call("click", &mut edge);
        assert_eq!(edge["target"]["point"]["x"].as_f64().unwrap(), 1.0);
        assert_eq!(edge["target"]["point"]["y"].as_f64().unwrap(), 0.0);

        // Draw scale decided once per stroke/call so coordinate `1` maps to `0.001`, NOT `1.0`!
        let mut draw_args = json!({
            "strokes": [
                {"points": [[1, 500], [999, 500]]}
            ]
        });
        normalize_gemini_draw(&mut draw_args, 16.0 / 9.0).unwrap();
        let x0 = draw_args["strokes"][0][0]["x"].as_f64().unwrap();
        assert!((x0 - 0.001).abs() < 1e-6, "got {x0}");
    }

    #[test]
    fn cd52909_single_key_schema_constraints_and_multikey_draw_rejection() {
        let decls = declarations(super::super::MotorMode::Grounded);
        let annotate = decls.iter().find(|d| d["name"] == "annotate").unwrap();
        let shape_item = &annotate["parameters"]["properties"]["shapes"]["items"];
        assert_eq!(shape_item["minProperties"], json!(1));
        assert_eq!(shape_item["maxProperties"], json!(1));
        assert_eq!(shape_item["additionalProperties"], json!(false));

        let click = decls.iter().find(|d| d["name"] == "click").unwrap();
        let click_target = &click["parameters"]["properties"]["target"];
        assert_eq!(click_target["additionalProperties"], json!(false));
        assert!(click_target["properties"]["node"].is_object());

        let direct_decls = declarations(super::super::MotorMode::Direct);
        let direct_click = direct_decls.iter().find(|d| d["name"] == "click").unwrap();
        assert_eq!(
            direct_click["parameters"]["properties"]["target"]["additionalProperties"],
            json!(false)
        );
        assert!(direct_click["parameters"]["properties"]["target"]["properties"]["node"].is_object());

        let draw = gemini_draw_declaration();
        let stroke_item = &draw["parameters"]["properties"]["strokes"]["items"];
        assert_eq!(stroke_item["minProperties"], json!(1));
        assert_eq!(stroke_item["maxProperties"], json!(1));
        assert_eq!(stroke_item["additionalProperties"], json!(false));

        // Multi-key draw stroke must be rejected instead of silently taking `circle`
        let mut multi = json!({
            "strokes": [{
                "circle": {"cx": 0.5, "cy": 0.5, "r": 0.1},
                "rect": {"x": 0.1, "y": 0.1, "w": 0.2, "h": 0.2}
            }]
        });
        assert!(normalize_gemini_draw(&mut multi, 16.0 / 9.0).is_err());

        let mut empty_obj = json!({"strokes": [{}]});
        assert!(normalize_gemini_draw(&mut empty_obj, 16.0 / 9.0).is_err());
    }

    #[test]
    fn parses_node_target_wait_for_press_hold_and_new_semantic_intents() {
        assert_eq!(
            update("click", json!({"target": {"node": 42}})).unwrap(),
            Update::Ready(Action::Click {
                target: Target::Node(42),
                button: MouseButton::Left,
                count: 1,
            })
        );
        assert!(update("click", json!({"target": {"node": 0}})).is_err());
        assert!(update("click", json!({"target": {"node": -1}})).is_err());

        assert_eq!(
            update("wait_for", json!({"condition": "change", "timeout_ms": 2500, "poll_ms": 100}))
                .unwrap(),
            Update::Ready(Action::WaitFor {
                condition: WaitCondition::Change,
                timeout_ms: 2500,
                poll_ms: Some(100),
                roi: None,
                min_change_fraction: None,
            })
        );
        assert_eq!(
            update(
                "wait_for",
                json!({"condition": "title_contains", "text": "Migros"})
            )
            .unwrap(),
            Update::Ready(Action::WaitFor {
                condition: WaitCondition::TitleContains("Migros".into()),
                timeout_ms: 5000,
                poll_ms: None,
                roi: None,
                min_change_fraction: None,
            })
        );
        assert!(update("wait_for", json!({"condition": "text_appears"})).is_err());
        assert!(update("wait_for", json!({"condition": "change", "timeout_ms": 10001})).is_err());
        assert!(update("wait_for", json!({"condition": "change", "timeout_ms": 0})).is_err());

        assert_eq!(
            update("press_hold", json!({"key": "Space", "duration_ms": 450})).unwrap(),
            Update::Ready(Action::PressHold {
                key: "Space".into(),
                duration_ms: 450,
            })
        );
        assert!(update("press_hold", json!({"key": "Space", "duration_ms": 0})).is_err());
        assert!(update("press_hold", json!({"key": "Space", "duration_ms": 3001})).is_err());
        assert!(update("press_hold", json!({"key": "  ", "duration_ms": 200})).is_err());

        for (intent, target) in [
            ("search_url", "youtube:rust"),
            ("clipboard_paste_files", "C:\\tmp\\a.png"),
            ("ui_interact", "invoke:Save"),
            ("take_screenshot", "window"),
            ("take_screenshot", "screen"),
        ] {
            let mut args = json!({"intent": intent, "target": target});
            normalize_gemini_call("semantic_action", &mut args);
            assert!(
                update("semantic_action", args).is_ok(),
                "expected {intent} to parse"
            );
        }
        assert!(
            update(
                "semantic_action",
                json!({"intent": "unknown_op", "target": "x", "expected_effect": "y"})
            )
            .is_err()
        );
        assert!(
            update(
                "semantic_action",
                json!({"intent": "take_screenshot", "target": "invalid", "expected_effect": "y"})
            )
            .is_err()
        );
    }
}
