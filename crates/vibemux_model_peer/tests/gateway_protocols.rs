//! Owned-loopback contracts. Child credentials are synthetic and supplied only
//! through the child environment; no real gateway/vendor configuration is read.
use std::{
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
    task::JoinHandle,
};

const FIXTURE_KEY: &str = "fixture_gateway_key";
const FIXTURE_ENV: &str = "MODEL_PEER_FIXTURE_KEY";

struct SeenRequest {
    path: String,
    headers: HeaderMap,
    body: Value,
}
type Requests = Arc<Mutex<Vec<SeenRequest>>>;
struct MockServer {
    origin: String,
    requests: Requests,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}
impl Drop for MockServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
impl MockServer {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("owned listener");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        let requests = Requests::default();
        let app = Router::new()
            .fallback(post(reply))
            .with_state(requests.clone());
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .expect("owned server");
        });
        Self {
            origin,
            requests,
            stop: Some(stop),
            task: Some(task),
        }
    }
    async fn close(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.await.expect("server join");
        }
    }
}

async fn reply(
    State(requests): State<Requests>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let path = uri.to_string();
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    requests.lock().expect("requests").push(SeenRequest {
        path: path.clone(),
        headers,
        body,
    });
    if model == "broken_json" {
        return (StatusCode::OK, "{\"status\":").into_response();
    }
    if model == "truncated" {
        return Json(json!({"status":"incomplete","output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"{\"ok\":true}"}]}]})).into_response();
    }
    let body = match path.as_str() {
        "/v1/messages" => {
            json!({"role":"assistant","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"not returned"},{"type":"text","text":"{\"ok\":true}"}],"usage":{"input_tokens":3,"output_tokens":4}})
        }
        "/v1/chat/completions" => {
            json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","reasoning_content":"not returned","content":"{\"ok\":true}"}}],"usage":{"prompt_tokens":3,"completion_tokens":4}})
        }
        "/v1/responses" => {
            json!({"status":"completed","output":[{"type":"reasoning","summary":[{"text":"not returned"}]},{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"{\"ok\":"},{"type":"output_text","text":"true}"}]}],"usage":{"input_tokens":3,"output_tokens":4}})
        }
        "/v1beta/models/precise%3Afixture-model:generateContent" => {
            json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"not returned"},{"text":"{\"ok\":true}"}]}}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":4,"thoughtsTokenCount":90,"totalTokenCount":97}})
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(body).into_response()
}

fn bootstrap(origin: &str, protocol: &str) -> Value {
    json!({"mode":"probe","max_output_tokens":16,"gateway_profile":{"schema_version":1,"label":"fixture_gateway","endpoint":origin,"model":"precise:fixture-model","protocol":protocol,"credential_env":FIXTURE_ENV}})
}

async fn probe(input: &Value, with_key: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vibemux_model_peer"));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_remove(FIXTURE_ENV);
    if with_key {
        command.env(FIXTURE_ENV, FIXTURE_KEY);
    }
    let mut child = command.spawn().expect("model peer");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin
        .write_all(format!("{input}\n").as_bytes())
        .await
        .expect("bootstrap");
    drop(stdin);
    tokio::time::timeout(Duration::from_secs(8), child.wait_with_output())
        .await
        .expect("bounded peer")
        .expect("peer output")
}

#[tokio::test]
async fn five_native_auth_variants_use_exact_request_shapes_and_redacted_probe_receipts() {
    let server = MockServer::start().await;
    let cases = [
        ("anthropic_messages", "x-api-key"),
        ("anthropic_messages", "authorization"),
        ("openai_chat_completions", "authorization"),
        ("openai_responses", "authorization"),
        ("gemini_generate_content", "x-goog-api-key"),
    ];
    for (protocol, header) in cases {
        let mut input = bootstrap(&server.origin, protocol);
        if protocol == "anthropic_messages" && header == "authorization" {
            input["gateway_profile"]["anthropic_auth"] = json!("bearer");
        }
        let output = probe(&input, true).await;
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let receipt: Value = serde_json::from_slice(&output.stdout).expect("receipt");
        assert_eq!(receipt["ok"], true);
        assert_eq!(receipt["input_tokens"], 3);
        assert_eq!(receipt["output_tokens"], 4);
        assert_eq!(receipt["configured_model"], "precise:fixture-model");
        assert_eq!(receipt["wire_model"], "precise:fixture-model");
        assert_eq!(receipt["response_sha256"].as_str().expect("hash").len(), 64);
        assert!(!String::from_utf8_lossy(&output.stdout).contains(FIXTURE_KEY));
    }
    {
        let requests = server.requests.lock().expect("requests");
        assert_eq!(requests.len(), 5);
        for (request, (protocol, auth)) in requests.iter().zip(cases) {
            assert_eq!(
                request
                    .headers
                    .get(auth)
                    .expect("native authentication")
                    .to_str()
                    .expect("header"),
                if auth == "authorization" {
                    format!("Bearer {FIXTURE_KEY}")
                } else {
                    FIXTURE_KEY.into()
                }
            );
            for other in ["authorization", "x-api-key", "x-goog-api-key"] {
                if other != auth {
                    assert!(request.headers.get(other).is_none());
                }
            }
            assert!(!request.path.contains('?'));
            if protocol == "gemini_generate_content" {
                assert_eq!(
                    request.path,
                    "/v1beta/models/precise%3Afixture-model:generateContent"
                );
                assert_eq!(request.body["generationConfig"]["maxOutputTokens"], 16);
                assert!(
                    request.body["generationConfig"]
                        .get("candidateCount")
                        .is_none()
                );
                assert!(request.body.get("model").is_none());
                assert!(request.body.get("stream").is_none());
                assert_eq!(request.body["contents"][0]["role"], "user");
                assert!(request.body["systemInstruction"]["parts"][0]["text"].is_string());
            } else {
                assert_eq!(request.body["model"], "precise:fixture-model");
                assert_eq!(request.body["stream"], false);
                if protocol == "openai_responses" {
                    assert_eq!(request.body["max_output_tokens"], 16);
                    assert_eq!(request.body["store"], false);
                    assert_eq!(request.body["input"][0]["content"][0]["type"], "input_text");
                    assert!(request.body["instructions"].is_string());
                    assert!(request.body.get("messages").is_none());
                } else {
                    assert_eq!(request.body["max_tokens"], 16);
                    if protocol == "anthropic_messages" {
                        assert_eq!(
                            request.headers.get("anthropic-version").expect("version"),
                            "2023-06-01"
                        );
                        assert!(request.body["system"].is_string());
                    } else {
                        assert_eq!(request.body["messages"][0]["role"], "system");
                        assert_eq!(request.body["messages"][1]["role"], "user");
                    }
                }
            }
        }
    }
    server.close().await;
}

#[tokio::test]
async fn missing_credentials_and_mixed_sources_refuse_before_http_or_database_access() {
    let server = MockServer::start().await;
    let input = bootstrap(&server.origin, "openai_responses");
    let output = probe(&input, false).await;
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
    let receipt: Value = serde_json::from_slice(&output.stderr).expect("safe error");
    assert_eq!(receipt["error_code"], "provider_credential_unavailable");
    let mut mixed = input;
    mixed["cc_switch_database"] = json!("must-not-open.sqlite3");
    let output = probe(&mixed, true).await;
    assert_eq!(output.status.code(), Some(4));
    let receipt: Value = serde_json::from_slice(&output.stderr).expect("safe error");
    assert_eq!(receipt["error_code"], "peer_conflicting_provider_sources");
    assert!(server.requests.lock().expect("requests").is_empty());
    server.close().await;
}

#[tokio::test]
async fn malformed_and_truncated_success_statuses_never_report_a_successful_probe() {
    let server = MockServer::start().await;
    for model in ["broken_json", "truncated"] {
        let mut input = bootstrap(&server.origin, "openai_responses");
        input["gateway_profile"]["model"] = json!(model);
        let output = probe(&input, true).await;
        assert!(output.status.success());
        let receipt: Value = serde_json::from_slice(&output.stdout).expect("receipt");
        assert_eq!(receipt["ok"], false);
        assert_eq!(receipt["error_code"], "provider_invalid_response");
        assert!(receipt.get("response").is_none());
    }
    server.close().await;
}

#[tokio::test]
async fn the_same_gateway_profile_can_serve_an_owned_peer_and_shutdown_on_eof() {
    let server = MockServer::start().await;
    let mut input = bootstrap(&server.origin, "gemini_generate_content");
    input["mode"] = json!("serve");
    input
        .as_object_mut()
        .expect("object")
        .remove("max_output_tokens");
    input["peer_id"] = json!("fixture-peer");
    input["bearer_token"] = json!("fixture_supervisor_credential_32_chars");
    let mut child = Command::new(env!("CARGO_BIN_EXE_vibemux_model_peer"))
        .env(FIXTURE_ENV, FIXTURE_KEY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("serve peer");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin
        .write_all(format!("{input}\n").as_bytes())
        .await
        .expect("bootstrap");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(8), stdout.read_line(&mut line))
        .await
        .expect("ready deadline")
        .expect("ready line");
    let ready: Value = serde_json::from_str(&line).expect("ready JSON");
    assert_eq!(ready["ready"], true);
    assert_eq!(ready["peer_id"], "fixture-peer");
    assert!(!line.contains(FIXTURE_KEY));
    assert!(!line.contains("fixture_supervisor_credential"));
    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(8), child.wait_with_output())
        .await
        .expect("shutdown deadline")
        .expect("shutdown");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert!(server.requests.lock().expect("requests").is_empty());
    server.close().await;
}
