//! Nonstreaming protocol extraction. Reasoning is never returned as the answer;
//! terminal truncation/refusal/tool states are not successful JSON completions.

use serde_json::{Value, json};

use crate::provider::{ApiKind, ProviderError};

pub(crate) struct ExtractedResponse {
    pub text: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

pub(crate) fn request_body(
    kind: ApiKind,
    model: &str,
    system: &str,
    prompt: &str,
    max_tokens: u32,
) -> Value {
    match kind {
        ApiKind::Anthropic => {
            json!({"model":model,"max_tokens":max_tokens,"system":system,"messages":[{"role":"user","content":prompt}],"stream":false})
        }
        ApiKind::ChatCompletions => {
            json!({"model":model,"max_tokens":max_tokens,"messages":[{"role":"system","content":system},{"role":"user","content":prompt}],"stream":false})
        }
        ApiKind::Responses => {
            json!({"model":model,"instructions":system,"input":[{"role":"user","content":[{"type":"input_text","text":prompt}]}],"max_output_tokens":max_tokens,"stream":false,"store":false})
        }
        ApiKind::Gemini => {
            json!({"systemInstruction":{"parts":[{"text":system}]},"contents":[{"role":"user","parts":[{"text":prompt}]}],"generationConfig":{"maxOutputTokens":max_tokens}})
        }
    }
}

fn invalid<T>() -> Result<T, ProviderError> {
    Err(ProviderError::InvalidResponse)
}

fn terminal(value: Option<&Value>, allowed: &[&str], required: bool) -> Result<(), ProviderError> {
    match value {
        None | Some(Value::Null) if !required => Ok(()),
        Some(Value::String(value)) if allowed.contains(&value.as_str()) => Ok(()),
        _ => invalid(),
    }
}

fn counter(value: Option<&Value>) -> Result<Option<u64>, ProviderError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or(ProviderError::InvalidResponse),
    }
}

fn parts_text(parts: &[Value], expected: &str) -> Result<String, ProviderError> {
    let mut text = Vec::new();
    for part in parts {
        match part.get("type").and_then(Value::as_str) {
            Some("thinking" | "redacted_thinking") => {}
            Some(kind) if kind == expected => text.push(
                part.get("text")
                    .and_then(Value::as_str)
                    .ok_or(ProviderError::InvalidResponse)?,
            ),
            _ => return invalid(),
        }
    }
    if text.is_empty() {
        return invalid();
    }
    Ok(text.join(if expected == "output_text" { "" } else { "\n" }))
}

pub(crate) fn extract(
    kind: ApiKind,
    response: &Value,
    require_terminal: bool,
) -> Result<ExtractedResponse, ProviderError> {
    if !response.is_object() || response.get("error").is_some_and(|value| !value.is_null()) {
        return invalid();
    }
    let (text, input, output) = match kind {
        ApiKind::Anthropic => {
            terminal(
                response.get("stop_reason"),
                &["end_turn", "stop_sequence"],
                require_terminal,
            )?;
            terminal(response.get("role"), &["assistant"], require_terminal)?;
            let parts = response
                .get("content")
                .and_then(Value::as_array)
                .ok_or(ProviderError::InvalidResponse)?;
            (
                parts_text(parts, "text")?,
                response.pointer("/usage/input_tokens"),
                response.pointer("/usage/output_tokens"),
            )
        }
        ApiKind::ChatCompletions => {
            let choices = response
                .get("choices")
                .and_then(Value::as_array)
                .filter(|choices| choices.len() == 1)
                .ok_or(ProviderError::InvalidResponse)?;
            let choice = &choices[0];
            terminal(choice.get("finish_reason"), &["stop"], require_terminal)?;
            let message = choice
                .get("message")
                .ok_or(ProviderError::InvalidResponse)?;
            terminal(message.get("role"), &["assistant"], require_terminal)?;
            if message
                .get("role")
                .is_some_and(|role| role.as_str() != Some("assistant"))
                || message
                    .get("refusal")
                    .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
                || message
                    .get("function_call")
                    .is_some_and(|value| !value.is_null())
                || message.get("tool_calls").is_some_and(|value| {
                    !value.is_null() && !value.as_array().is_some_and(Vec::is_empty)
                })
            {
                return invalid();
            }
            let text = message
                .get("content")
                .and_then(Value::as_str)
                .ok_or(ProviderError::InvalidResponse)?
                .to_string();
            (
                text,
                response.pointer("/usage/prompt_tokens"),
                response.pointer("/usage/completion_tokens"),
            )
        }
        ApiKind::Responses => {
            terminal(response.get("status"), &["completed"], true)?;
            if response
                .get("incomplete_details")
                .is_some_and(|value| !value.is_null())
            {
                return invalid();
            }
            let items = response
                .get("output")
                .and_then(Value::as_array)
                .ok_or(ProviderError::InvalidResponse)?;
            let mut text = Vec::new();
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("reasoning") => continue,
                    Some("message") => {}
                    _ => return invalid(),
                }
                if item.get("role").and_then(Value::as_str) != Some("assistant") {
                    return invalid();
                }
                terminal(item.get("status"), &["completed"], true)?;
                match item.get("phase") {
                    Some(Value::String(phase)) if phase == "commentary" => continue,
                    None | Some(Value::Null) => {}
                    Some(Value::String(phase)) if phase == "final_answer" => {}
                    _ => return invalid(),
                }
                let parts = item
                    .get("content")
                    .and_then(Value::as_array)
                    .ok_or(ProviderError::InvalidResponse)?;
                text.push(parts_text(parts, "output_text")?);
            }
            if text.is_empty() {
                return invalid();
            }
            (
                text.join(""),
                response.pointer("/usage/input_tokens"),
                response.pointer("/usage/output_tokens"),
            )
        }
        ApiKind::Gemini => {
            if response
                .pointer("/promptFeedback/blockReason")
                .is_some_and(|value| !value.is_null())
            {
                return invalid();
            }
            let candidates = response
                .get("candidates")
                .and_then(Value::as_array)
                .filter(|items| items.len() == 1)
                .ok_or(ProviderError::InvalidResponse)?;
            let candidate = &candidates[0];
            terminal(candidate.get("finishReason"), &["STOP"], true)?;
            terminal(candidate.pointer("/content/role"), &["model"], true)?;
            if candidate
                .get("safetyRatings")
                .and_then(Value::as_array)
                .is_some_and(|ratings| {
                    ratings
                        .iter()
                        .any(|rating| rating.get("blocked") == Some(&Value::Bool(true)))
                })
            {
                return invalid();
            }
            let parts = candidate
                .pointer("/content/parts")
                .and_then(Value::as_array)
                .ok_or(ProviderError::InvalidResponse)?;
            let mut text = Vec::new();
            for part in parts {
                match part.get("thought") {
                    Some(Value::Bool(true)) => continue,
                    None | Some(Value::Bool(false)) => {}
                    _ => return invalid(),
                }
                if part.get("functionCall").is_some() {
                    return invalid();
                }
                text.push(
                    part.get("text")
                        .and_then(Value::as_str)
                        .ok_or(ProviderError::InvalidResponse)?,
                );
            }
            if text.is_empty() {
                return invalid();
            }
            (
                text.join(""),
                response.pointer("/usageMetadata/promptTokenCount"),
                response.pointer("/usageMetadata/candidatesTokenCount"),
            )
        }
    };
    Ok(ExtractedResponse {
        text,
        input_tokens: counter(input)?,
        output_tokens: counter(output)?,
    })
}

#[cfg(test)]
#[path = "provider_response_tests.rs"]
mod tests;
