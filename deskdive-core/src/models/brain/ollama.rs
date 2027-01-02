//! Ollama's native /api/chat stream uses NDJSON and object-valued arguments.
//! Older servers omit tool IDs. Give control a local ID and reply by tool name.
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    ModelError,
    chat::{Call, Reply},
    transport::{invalid_response, provider_message},
};

fn parse_arguments(raw: Option<&Value>) -> Result<String, ModelError> {
    match raw {
        None | Some(Value::Null) => Ok("{}".into()),
        Some(Value::Object(_)) => Ok(raw.unwrap().to_string()),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok("{}".into());
            }
            let parsed: Value = serde_json::from_str(trimmed).map_err(|_| invalid_response())?;
            if !parsed.is_object() {
                return Err(invalid_response());
            }
            Ok(parsed.to_string())
        }
        Some(_) => Err(invalid_response()),
    }
}

pub(super) fn absorb(reply: &mut Reply, record: &Value) -> Result<bool, ModelError> {
    if !record["error"].is_null() {
        return Err(ModelError::Protocol(provider_message(
            "Ollama reported an error",
            &record["error"],
        )));
    }
    let message = &record["message"];
    if let Some(text) = message["content"].as_str() {
        reply.text.push_str(text);
    }
    if let Some(thinking) = message["thinking"].as_str() {
        reply.reasoning.get_or_insert_default().push_str(thinking);
    }
    if let Some(calls) = message["tool_calls"].as_array() {
        for call in calls {
            let function = &call["function"];
            let id = call["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let name = function["name"]
                .as_str()
                .ok_or_else(invalid_response)?
                .to_owned();
            let arguments = parse_arguments(function.get("arguments"))?;
            let index = reply.calls.len() as u64;
            reply.calls.insert(
                index,
                Call {
                    id,
                    name,
                    arguments,
                    extra_content: None,
                },
            );
        }
    }
    if record["done_reason"] == "length" {
        return Err(ModelError::Protocol("Incomplete Ollama response".into()));
    }
    record["done"].as_bool().ok_or_else(invalid_response)
}

pub(super) fn assistant(reply: &Reply) -> Result<Value, ModelError> {
    let mut message = json!({"role":"assistant","content":reply.text});
    if let Some(thinking) = &reply.reasoning {
        message["thinking"] = json!(thinking);
    }
    if !reply.calls.is_empty() {
        let mut calls = Vec::new();
        for call in reply.calls.values() {
            calls.push(json!({"function":{"name":call.name,"arguments":call.args()?}}));
        }
        message["tool_calls"] = Value::Array(calls);
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_object_stringified_and_missing_arguments() {
        let mut reply = Reply::default();
        let done = absorb(
            &mut reply,
            &json!({
                "done": true,
                "message": {
                    "role": "assistant",
                    "tool_calls": [
                        {"id": "1", "function": {"name": "click", "arguments": {"x": 0.5, "y": 0.2}}},
                        {"id": "2", "function": {"name": "type_text", "arguments": "{\"text\":\"hi\"}"}},
                        {"id": "3", "function": {"name": "wait", "arguments": null}},
                        {"id": "4", "function": {"name": "inspect"}}
                    ]
                }
            }),
        )
        .unwrap();
        assert!(done);
        assert_eq!(reply.calls[&0].args().unwrap(), json!({"x": 0.5, "y": 0.2}));
        assert_eq!(reply.calls[&1].args().unwrap(), json!({"text": "hi"}));
        assert_eq!(reply.calls[&2].args().unwrap(), json!({}));
        assert_eq!(reply.calls[&3].args().unwrap(), json!({}));

        let mut bad = Reply::default();
        assert!(absorb(
            &mut bad,
            &json!({
                "done": true,
                "message": {
                    "tool_calls": [
                        {"function": {"name": "click", "arguments": "not-json"}}
                    ]
                }
            }),
        )
        .is_err());
    }

    #[test]
    fn surfaces_error_chunks_cleanly() {
        let mut reply = Reply::default();
        let err = absorb(&mut reply, &json!({"error": "model not found"})).unwrap_err();
        assert!(matches!(err, ModelError::Protocol(msg) if msg.contains("Ollama reported an error")));

        let err2 = absorb(
            &mut reply,
            &json!({"error": {"code": "rate_limited", "message": "slow down"}}),
        )
        .unwrap_err();
        assert!(matches!(err2, ModelError::Protocol(msg) if msg.contains("rate_limited")));
    }
}
