use super::*;
use crate::provider::parse_model_json;

fn completed(kind: ApiKind) -> Value {
    match kind {
        ApiKind::Anthropic => {
            json!({"role":"assistant","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"never answer this"},{"type":"text","text":"{\"ok\":true}"}]})
        }
        ApiKind::ChatCompletions => {
            json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","reasoning_content":"never answer this","content":"{\"ok\":true}"}}]})
        }
        ApiKind::Responses => {
            json!({"status":"completed","output":[{"type":"reasoning","summary":[{"text":"never answer this"}]},{"type":"message","role":"assistant","status":"completed","phase":"commentary","content":[{"type":"output_text","text":"not the final answer"}]},{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"{\"ok\":true}"}]}]})
        }
        ApiKind::Gemini => {
            json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"never answer this","thoughtSignature":"private-thought-signature"},{"text":"{\"ok\":true}"}]}}]})
        }
    }
}

#[test]
fn extracts_only_visible_final_answer_and_leaves_missing_usage_unknown() {
    for kind in [
        ApiKind::Anthropic,
        ApiKind::ChatCompletions,
        ApiKind::Responses,
        ApiKind::Gemini,
    ] {
        let result = extract(kind, &completed(kind), true).expect("completed");
        assert_eq!(
            parse_model_json(&result.text).expect("json"),
            json!({"ok":true})
        );
        assert_eq!(result.input_tokens, None);
        assert_eq!(result.output_tokens, None);
        assert!(!result.text.contains("thought"));
    }
}

#[test]
fn responses_and_gemini_preserve_fragments_split_inside_a_json_string() {
    let mut responses = completed(ApiKind::Responses);
    responses["output"][2]["content"] = json!([{"type":"output_text","text":"{\"value\":\"he"},{"type":"output_text","text":"llo\"}"}]);
    let mut gemini = completed(ApiKind::Gemini);
    gemini["candidates"][0]["content"]["parts"] =
        json!([{"text":"{\"value\":\"he"},{"thought":true,"text":"exclude"},{"text":"llo\"}"}]);
    for (kind, response) in [(ApiKind::Responses, responses), (ApiKind::Gemini, gemini)] {
        assert_eq!(
            parse_model_json(&extract(kind, &response, true).expect("fragments").text)
                .expect("JSON"),
            json!({"value":"hello"})
        );
    }
}

#[test]
fn refuses_terminal_truncation_refusal_and_tool_results_even_when_text_is_valid_json() {
    for stop in ["max_tokens", "tool_use", "refusal", "pause_turn"] {
        let mut body = completed(ApiKind::Anthropic);
        body["stop_reason"] = json!(stop);
        assert!(extract(ApiKind::Anthropic, &body, true).is_err());
    }
    for stop in ["length", "tool_calls", "content_filter", "function_call"] {
        let mut body = completed(ApiKind::ChatCompletions);
        body["choices"][0]["finish_reason"] = json!(stop);
        assert!(extract(ApiKind::ChatCompletions, &body, true).is_err());
    }
    for status in ["incomplete", "failed", "in_progress", "cancelled", "queued"] {
        let mut body = completed(ApiKind::Responses);
        body["status"] = json!(status);
        assert!(extract(ApiKind::Responses, &body, true).is_err());
    }
    for stop in ["MAX_TOKENS", "SAFETY", "RECITATION", "OTHER"] {
        let mut body = completed(ApiKind::Gemini);
        body["candidates"][0]["finishReason"] = json!(stop);
        assert!(extract(ApiKind::Gemini, &body, true).is_err());
    }
    let mut chat = completed(ApiKind::ChatCompletions);
    chat["choices"][0]["message"]["refusal"] = json!("refused");
    assert!(extract(ApiKind::ChatCompletions, &chat, true).is_err());
    chat = completed(ApiKind::ChatCompletions);
    chat["choices"][0]["message"]["tool_calls"] = json!([{"function":{"name":"unexpected"}}]);
    assert!(extract(ApiKind::ChatCompletions, &chat, true).is_err());
    let mut responses = completed(ApiKind::Responses);
    responses["output"] = json!([{"type":"function_call","arguments":"{\"ok\":true}"}]);
    assert!(extract(ApiKind::Responses, &responses, true).is_err());
    let mut gemini = completed(ApiKind::Gemini);
    gemini["candidates"][0]["content"]["parts"] = json!([{"thought":true,"text":"{\"ok\":true}"}]);
    assert!(extract(ApiKind::Gemini, &gemini, true).is_err());
}

#[test]
fn malformed_roles_phases_parts_and_usage_are_rejected() {
    let mut anthropic = completed(ApiKind::Anthropic);
    anthropic["role"] = json!("user");
    assert!(extract(ApiKind::Anthropic, &anthropic, true).is_err());
    let mut chat = completed(ApiKind::ChatCompletions);
    chat["choices"][0]["message"]["role"] = json!("user");
    assert!(extract(ApiKind::ChatCompletions, &chat, true).is_err());
    let mut responses = completed(ApiKind::Responses);
    responses["output"][2]["phase"] = json!(4);
    assert!(extract(ApiKind::Responses, &responses, true).is_err());
    let mut gemini = completed(ApiKind::Gemini);
    gemini["candidates"][0]["content"]["role"] = json!("user");
    assert!(extract(ApiKind::Gemini, &gemini, true).is_err());
    gemini = completed(ApiKind::Gemini);
    gemini["candidates"][0]["content"]["parts"][0]["thought"] = json!("true");
    assert!(extract(ApiKind::Gemini, &gemini, true).is_err());
    gemini = completed(ApiKind::Gemini);
    gemini["promptFeedback"] = json!({"blockReason":"SAFETY"});
    assert!(extract(ApiKind::Gemini, &gemini, true).is_err());
    gemini = completed(ApiKind::Gemini);
    gemini["usageMetadata"] = json!({"promptTokenCount":-1});
    assert!(extract(ApiKind::Gemini, &gemini, true).is_err());
    assert!(parse_model_json("{\"ok\":").is_err());
}

#[test]
fn legacy_anthropic_and_chat_keep_missing_terminal_compatibility_only() {
    for (kind, body) in [
        (
            ApiKind::Anthropic,
            json!({"content":[{"type":"text","text":"{\"ok\":true}"}]}),
        ),
        (
            ApiKind::ChatCompletions,
            json!({"choices":[{"message":{"content":"{\"ok\":true}"}}]}),
        ),
    ] {
        assert!(extract(kind, &body, false).is_ok());
        assert!(extract(kind, &body, true).is_err());
    }
}

#[test]
fn native_usage_counters_are_not_inferred_from_total_or_thought_usage() {
    let mut gemini = completed(ApiKind::Gemini);
    gemini["usageMetadata"] = json!({"promptTokenCount":3,"candidatesTokenCount":4,"thoughtsTokenCount":99,"totalTokenCount":106});
    let result = extract(ApiKind::Gemini, &gemini, true).expect("usage");
    assert_eq!(result.input_tokens, Some(3));
    assert_eq!(result.output_tokens, Some(4));
    gemini["usageMetadata"] = json!({"totalTokenCount":106,"thoughtsTokenCount":99});
    let result = extract(ApiKind::Gemini, &gemini, true).expect("unknown usage");
    assert_eq!(result.input_tokens, None);
    assert_eq!(result.output_tokens, None);
}
