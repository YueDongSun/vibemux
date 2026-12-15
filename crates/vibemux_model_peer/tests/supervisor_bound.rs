//! The actual model-peer process must withhold output for an unexpected AAG supplier.
#[path = "../../vibemuxd/tests/aag_bound_fixture_support.rs"]
mod gateway;
use gateway::{BoundFixtureServer, FIXTURE_TOKEN};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};
use uuid::Uuid;
use vibemux_a2a::{
    PeerCredential, TaskBinding, TaskClient, TaskClientConfig, TaskPart, TaskRequest, TaskState,
};

async fn peer_turn(supplier: &str, server: &BoundFixtureServer) -> (TaskState, Option<Value>) {
    let id = Uuid::new_v4();
    let context = Uuid::new_v4();
    let token = format!("{id}{context}");
    let role = json!({
        "role":"worker_a","supplier_ref":supplier,"config":{"schema_version":1,"endpoint":server.origin(),
        "credential_env":"AAG_TEST_CREDENTIAL","live_admission":"bound_receipt_v2","strict_routing":true,
        "bindings":[{"role":"worker_a","model_alias":"precise:wire_fixture_model","protocol":"openai_chat_completions",
        "max_output_tokens":512,"timeout_ms":5000}]}});
    let start =
        json!({"mode":"serve","peer_id":"worker_test","bearer_token":token,"bound_role":role});
    let mut child = Command::new(env!("CARGO_BIN_EXE_vibemux_model_peer"))
        .env("AAG_TEST_CREDENTIAL", FIXTURE_TOKEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("start peer");
    let mut input = child.stdin.take().expect("bootstrap");
    input
        .write_all(format!("{start}\n").as_bytes())
        .await
        .expect("write");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let ready = timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("ready deadline")
        .expect("ready")
        .expect("line");
    let ready: Value = serde_json::from_str(&ready).expect("ready JSON");
    let url = ready["base_url"].as_str().expect("owned peer origin");
    let client = TaskClient::connect(
        url,
        TaskClientConfig {
            allowed_origins: vec![url.into()],
            credential: PeerCredential {
                subject: "supervisor".into(),
                bearer_token: token,
            },
            preferred_bindings: vec![TaskBinding::HttpJson],
        },
    )
    .await
    .expect("connect");
    let req = TaskRequest {
        request_id: id.to_string(),
        context_id: context.to_string(),
        idempotency_key: id.to_string(),
        task_id: None,
        payload: json!({"role":"worker","input":"scoreboard"}),
    };
    let mut task = client.send(&req).await.expect("send");
    timeout(Duration::from_secs(10), async {
        while !task.state.is_terminal() {
            tokio::time::sleep(Duration::from_millis(15)).await;
            task = client.get(&task.task_id).await.expect("poll");
        }
    })
    .await
    .expect("completion deadline");
    drop(input);
    assert!(
        timeout(Duration::from_secs(8), child.wait())
            .await
            .expect("join deadline")
            .expect("join")
            .success()
    );
    let artifact = task
        .artifacts
        .first()
        .and_then(|a| a.parts.first())
        .and_then(|part| match part {
            TaskPart::Data(v) => Some(v.clone()),
            _ => None,
        });
    (task.state, artifact)
}

#[tokio::test]
async fn bound_worker_requires_the_selected_supplier_before_releasing_its_game_result() {
    let server = BoundFixtureServer::start(
        &["wire_fixture_model"],
        "```json\n{\"result\":{\"score\":5}}\n```",
    )
    .await;
    let (state, artifact) = peer_turn("supplier_fixture", &server).await;
    assert_eq!(state, TaskState::Completed);
    let artifact = artifact.expect("verified output");
    assert_eq!(artifact["output"]["result"]["score"], 5.0);
    let receipt: Value = serde_json::from_str(
        artifact["gateway_receipt_json"]
            .as_str()
            .expect("exact receipt"),
    )
    .expect("JSON");
    assert_eq!(
        receipt["effective_provider"]["gateway_observed"]["receipt"]["routing_receipt"]["attempts"]
            [0]["identity"]["supplier_ref"],
        "supplier_fixture"
    );
    let (state, artifact) = peer_turn("other_supplier", &server).await;
    assert_eq!(state, TaskState::Failed);
    assert!(artifact.is_none());
    assert_eq!(server.counts().receipt_reads, 2);
    assert_eq!(server.counts().upstream_calls, 2);
    server.close().await;
}
