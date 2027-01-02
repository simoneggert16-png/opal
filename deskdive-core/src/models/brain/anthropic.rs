//! Messages API. Tool inputs arrive as JSON fragments indexed by content block.
use reqwest::RequestBuilder;
use serde_json::{Value, json};

use super::{
    ModelError,
    chat::Reply,
    transport::{Transport, invalid_response},
};

const DEFAULT_MAX_TOKENS: u64 = 4096;
const ROUTINE_NO_THINK_MAX_TOKENS: u64 = 1024;

fn extract_text_content(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| {
                if b["type"] == "text" {
                    b["text"].as_str()
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn is_complex_turn(body: &Value, declarations: &[Value]) -> bool {
    if declarations.iter().any(|d| {
        matches!(
            d["name"].as_str(),
            Some("draw" | "chess_play")
        )
    }) {
        return true;
    }
    let Some(messages) = body["messages"].as_array() else {
        return false;
    };
    let Some(last_user) = messages.iter().rev().find(|m| m["role"] == "user") else {
        return false;
    };
    let text = extract_text_content(&last_user["content"]).to_ascii_lowercase();
    [
        "draw",
        "paint",
        "sketch",
        "canvas",
        "chess",
        "lichess",
        "diagram",
        "svg",
        "zeichn",
        "malen",
        "schach",
        "script",
        "code",
        "refactor",
        "design",
        "photoshop",
        "lightroom",
        "blender",
    ]
    .iter()
    .any(|kw| text.contains(kw))
}

fn thinking_disabled_in(body: &Value) -> bool {
    if body.get("thinking") == Some(&Value::Bool(false)) {
        return true;
    }
    if body
        .get("thinking")
        .and_then(|t| t.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("disabled"))
    {
        return true;
    }
    body.get("reasoning_effort")
        .or_else(|| body.get("effort"))
        .and_then(Value::as_str)
        .is_some_and(|e| e.eq_ignore_ascii_case("none"))
}

pub(super) fn build_body(mut body: Value, declarations: Vec<Value>) -> Value {
    let thinking_disabled = thinking_disabled_in(&body);
    let complex = is_complex_turn(&body, &declarations);
    if let Some(obj) = body.as_object_mut() {
        obj.remove("reasoning_effort");
        obj.remove("effort");
        if matches!(obj.get("thinking"), Some(Value::Bool(_))) {
            obj.remove("thinking");
        }
        if let Some(Value::Array(messages)) = obj.get_mut("messages") {
            let mut system_parts = Vec::new();
            messages.retain(|msg| {
                if msg["role"] == "system" {
                    let text = extract_text_content(&msg["content"]);
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        system_parts.push(trimmed.to_owned());
                    }
                    false
                } else {
                    true
                }
            });
            if !system_parts.is_empty() {
                obj.insert(
                    "system".into(),
                    json!([{
                        "type": "text",
                        "text": system_parts.join("\n\n"),
                        "cache_control": { "type": "ephemeral" }
                    }]),
                );
            }
        }
    }
    if thinking_disabled {
        body["thinking"] = json!({"type": "disabled"});
        body["max_tokens"] = json!(if complex {
            DEFAULT_MAX_TOKENS
        } else {
            ROUTINE_NO_THINK_MAX_TOKENS
        });
    } else {
        body["max_tokens"] = json!(DEFAULT_MAX_TOKENS);
    }
    let mut tools: Vec<Value> = declarations
        .into_iter()
        .map(|tool| {
            json!({
                "name": tool["name"],
                "description": tool["description"],
                "input_schema": tool["parameters"],
            })
        })
        .collect();
    if let Some(last) = tools.last_mut() {
        last["cache_control"] = json!({ "type": "ephemeral" });
    }
    body["tools"] = Value::Array(tools);
    body
}

pub(super) fn request(
    transport: &Transport,
    body: Value,
    declarations: Vec<Value>,
) -> RequestBuilder {
    let body = build_body(body, declarations);
    transport
        .post("/messages")
        .header("anthropic-version", "2023-06-01")
        .json(&body)
}

fn start(
    reply: &mut Reply,
    index: u64,
    explicit_index: bool,
    block: &Value,
) -> Result<(), ModelError> {
    match block["type"].as_str() {
        Some("text") => reply
            .text
            .push_str(block["text"].as_str().unwrap_or_default()),
        Some("tool_use") => {
            if reply.calls.contains_key(&index) || (!explicit_index && !reply.calls.is_empty()) {
                return Err(invalid_response());
            }
            let call = reply.calls.entry(index).or_default();
            call.id = block["id"].as_str().ok_or_else(invalid_response)?.into();
            call.name = block["name"].as_str().ok_or_else(invalid_response)?.into();
            if block["input"]
                .as_object()
                .is_some_and(|map| !map.is_empty())
            {
                call.arguments = block["input"].to_string();
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn absorb(reply: &mut Reply, record: &Value) -> Result<bool, ModelError> {
    let (index, explicit_index) = match record.get("index") {
        Some(v) if !v.is_null() => (v.as_u64().ok_or_else(invalid_response)?, true),
        _ => (0, false),
    };
    let delta = &record["delta"];
    match record["type"].as_str() {
        Some("content_block_start") => {
            start(reply, index, explicit_index, &record["content_block"])?
        }
        Some("content_block_delta") => match delta["type"].as_str() {
            Some("text_delta") => reply
                .text
                .push_str(delta["text"].as_str().ok_or_else(invalid_response)?),
            Some("input_json_delta") => {
                let call = reply.calls.get_mut(&index).ok_or_else(invalid_response)?;
                call.arguments.push_str(
                    delta["partial_json"]
                        .as_str()
                        .ok_or_else(invalid_response)?,
                );
            }
            _ => {}
        },
        Some("content_block_stop") => {
            if let Some(call) = reply.calls.get_mut(&index)
                && call.arguments.is_empty()
            {
                call.arguments = "{}".into();
            }
        }
        Some("message_delta") => match delta["stop_reason"].as_str() {
            Some("max_tokens") => {
                return Err(ModelError::Protocol("Incomplete Messages response".into()));
            }
            Some("refusal") => {
                reply.calls.clear();
                if reply.text.trim().is_empty() {
                    reply.text.push_str("Request refused by the model.");
                }
                return Ok(true);
            }
            Some("end_turn") => return Ok(false),
            _ => {}
        },
        Some("message_stop") => return Ok(true),
        _ => {}
    }
    Ok(false)
}

pub(super) fn assistant(reply: &Reply) -> Result<Value, ModelError> {
    let mut content = Vec::new();
    if !reply.text.is_empty() {
        content.push(json!({"type":"text","text":reply.text}));
    }
    for call in reply.calls.values() {
        content.push(json!({"type":"tool_use","id":call.id,"name":call.name,"input":call.args()?}));
    }
    Ok(json!({"role":"assistant","content":content}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_system_messages_and_attaches_cache_control() {
        let input = json!({
            "model": "claude-sonnet-4-5",
            "stream": true,
            "messages": [
                {"role": "system", "content": "Rule one."},
                {"role": "system", "content": [{"type": "text", "text": "Rule two."}]},
                {"role": "user", "content": "Click Save."}
            ]
        });
        let tools = vec![
            json!({"name": "click", "description": "Click", "parameters": {"type": "object"}}),
            json!({"name": "type_text", "description": "Type", "parameters": {"type": "object"}}),
        ];
        let body = build_body(input, tools);
        assert_eq!(body["system"].as_array().unwrap().len(), 1);
        assert_eq!(body["system"][0]["text"], "Rule one.\n\nRule two.");
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body["tools"][0].get("cache_control").is_none());
        assert_eq!(body["tools"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
        assert!(body.get("thinking").is_none());
    }

    #[test]
    fn disables_thinking_and_caps_routine_max_tokens_but_preserves_complex() {
        let routine = build_body(
            json!({
                "model": "claude-sonnet-4-5",
                "thinking": false,
                "messages": [{"role": "user", "content": "Open Chrome"}]
            }),
            vec![json!({"name": "click", "description": "Click", "parameters": {}})],
        );
        assert_eq!(routine["thinking"], json!({"type": "disabled"}));
        assert_eq!(routine["max_tokens"], ROUTINE_NO_THINK_MAX_TOKENS);

        let via_effort = build_body(
            json!({
                "model": "claude-sonnet-4-5",
                "reasoning_effort": "none",
                "messages": [{"role": "user", "content": "Draw a house in Paint"}]
            }),
            vec![json!({"name": "draw", "description": "Draw", "parameters": {}})],
        );
        assert_eq!(via_effort["thinking"], json!({"type": "disabled"}));
        assert_eq!(via_effort["max_tokens"], DEFAULT_MAX_TOKENS);
        assert!(via_effort.get("reasoning_effort").is_none());
    }

    #[test]
    fn absorbs_end_turn_and_refusal_cleanly() {
        let mut reply = Reply::default();
        assert!(!absorb(
            &mut reply,
            &json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}})
        )
        .unwrap());
        assert!(absorb(&mut reply, &json!({"type": "message_stop"})).unwrap());

        let mut refused = Reply::default();
        absorb(
            &mut refused,
            &json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "t1", "name": "click", "input": {}}}),
        )
        .unwrap();
        assert!(absorb(
            &mut refused,
            &json!({"type": "message_delta", "delta": {"stop_reason": "refusal"}})
        )
        .unwrap());
        assert!(refused.calls.is_empty());
        assert!(!refused.text.is_empty());

        let mut refused_with_text = Reply::default();
        refused_with_text.text = "Cannot do that.".into();
        assert!(absorb(
            &mut refused_with_text,
            &json!({"type": "message_delta", "delta": {"stop_reason": "refusal"}})
        )
        .unwrap());
        assert_eq!(refused_with_text.text, "Cannot do that.");
    }
}
