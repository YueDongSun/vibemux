//! Service-level integration tests against a real local `DaemonControlServer`.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vibemux_client::supervisor_model::{ConnectionStatus, SupervisorAction};
use vibemux_desktop::app_state::AppState;
use vibemux_desktop::commands::{quick_search_sync, supervisor_action_sync, tasks_snapshot_sync};
use vibemux_desktop::console_service::console_section;
use vibemux_desktop::event_sink::RecordingEventSink;
use vibemux_desktop::project_registry;
use vibemux_desktop::project_status::{project_select, projects_list};
use vibemux_desktop::ui_contract::{ConsoleSectionName, DaemonState, UiEvent};
use vibemux_types::{
    Run, RunSpec, Task, TaskSpec,
    a2a::{A2aRunStart, RunWorkspace},
};
use vibemuxd::{WriterWorker, control::DaemonControlServer, process::DaemonPaths};

fn seed_one_task(root: &Path) -> String {
    let paths = DaemonPaths::from_project_root(root).expect("daemon paths");
    paths.ensure_runtime_dir().expect("runtime dir");
    let writer = WriterWorker::start(paths.database_path()).expect("writer");
    let handle = writer.handle().expect("writer handle");
    let project_id = handle
        .project_id()
        .expect("project query")
        .expect("project");
    let task = Task::new(TaskSpec {
        project_id,
        title: "desktop integration task".into(),
        description: String::new(),
    })
    .expect("task");
    let task_id = task.task_id().to_string();
    let run = Run::new(RunSpec {
        project_id,
        task_id: task.task_id(),
        harness: "fixture".into(),
        role: "worker".into(),
        protocol: "a2a".into(),
        base_commit: "a".repeat(40),
    })
    .expect("run");
    let run_id = run.run_id();
    handle
        .start_a2a_run(A2aRunStart {
            task,
            run,
            peer_id: "fixture_peer".into(),
            external_task_id: format!("external_{run_id}"),
            transport: "http_json".into(),
            protocol_version: "1.0".into(),
            workspace: RunWorkspace {
                path: root
                    .join(".vibemux")
                    .join("worktrees")
                    .join("run_1")
                    .display()
                    .to_string(),
                branch: "feat/desktop-test".into(),
                base_commit: "a".repeat(40),
                ownership_token: "desktop-owner-token".into(),
            },
            timestamp: time::OffsetDateTime::now_utc(),
            idempotency_key: format!("start_{run_id}"),
        })
        .expect("seed task and run");
    drop(handle);
    writer.shutdown().expect("stop setup writer");
    task_id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_test_daemon_shows_as_running() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("project");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let paths = DaemonPaths::from_project_root(&project_dir).expect("paths");
    paths.ensure_runtime_dir().expect("runtime dir");
    let server = DaemonControlServer::start_for_paths(&paths)
        .await
        .expect("control server");

    let sink = Arc::new(RecordingEventSink::default());
    let state = AppState::new(temp.path().join("desktop_settings.json"), sink.clone());
    let (key, _) = project_registry::register_folder(&state, &project_dir).expect("register");
    project_select(&state, &key).expect("select");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saw_running = false;
    let mut saw_snapshot_event = false;
    while Instant::now() < deadline {
        let rows = projects_list(&state);
        if rows
            .first()
            .is_some_and(|row| row.daemon == DaemonState::Running)
        {
            saw_running = true;
        }
        if sink
            .events()
            .iter()
            .any(|event| matches!(event, UiEvent::SnapshotChanged { project_key, .. } if project_key == &key))
        {
            saw_snapshot_event = true;
        }
        if saw_running && saw_snapshot_event {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert!(saw_running, "projects_list did not report Running");
    assert!(saw_snapshot_event, "SnapshotChanged did not arrive");

    drop(state);
    server.shutdown().await.expect("shutdown server");
}

#[test]
fn tasks_snapshot_without_a_daemon_reports_the_code() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("offline_project");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let sink = Arc::new(RecordingEventSink::default());
    let state = AppState::new(temp.path().join("desktop_settings.json"), sink);
    let (key, _) = project_registry::register_folder(&state, &project_dir).expect("register");
    project_select(&state, &key).expect("select");

    let snapshot = tasks_snapshot_sync(&state, &key).expect("snapshot");
    assert!(
        matches!(
            snapshot.connection.status,
            ConnectionStatus::Disconnected | ConnectionStatus::Unavailable
        ),
        "unexpected status: {:?}",
        snapshot.connection.status
    );
    assert_eq!(
        snapshot.connection.code.as_deref(),
        Some("daemon_not_running")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tasks_snapshot_lists_a_recorded_task() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("seeded_project");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let task_id = seed_one_task(&project_dir);
    let paths = DaemonPaths::from_project_root(&project_dir).expect("paths");
    let server = DaemonControlServer::start_for_paths(&paths)
        .await
        .expect("control server");

    let sink = Arc::new(RecordingEventSink::default());
    let state = AppState::new(temp.path().join("desktop_settings.json"), sink);
    let (key, _) = project_registry::register_folder(&state, &project_dir).expect("register");
    project_select(&state, &key).expect("select");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while Instant::now() < deadline {
        let snapshot = tasks_snapshot_sync(&state, &key).expect("snapshot");
        if snapshot.tasks.iter().any(|task| task.task_id == task_id) {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        found,
        "seeded task_id {task_id} was not returned in snapshot"
    );

    let matches = quick_search_sync(&state, "desktop integration").expect("quick search");
    assert_eq!(matches[0].kind, "task");
    assert_eq!(matches[0].target, task_id);

    // Also verify console Tasks section sees the seeded task via DaemonFeed.
    let console_deadline = Instant::now() + Duration::from_secs(10);
    let mut console_found = false;
    while Instant::now() < console_deadline {
        let section = console_section(&state, &key, ConsoleSectionName::Tasks).expect("console");
        if section.body["tasks"]["state"] == "loaded" {
            console_found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(console_found, "console Tasks section did not load");

    drop(state);
    server.shutdown().await.expect("shutdown server");
}

#[test]
fn supervisor_action_rejects_a_non_uuid_task_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("project");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let state = AppState::new(
        temp.path().join("desktop_settings.json"),
        Arc::new(RecordingEventSink::default()),
    );
    let (key, _) = project_registry::register_folder(&state, &project_dir).expect("register");

    let err = supervisor_action_sync(
        &state,
        &key,
        SupervisorAction::LoadTask {
            task_id: "x".to_owned(),
        },
    )
    .expect_err("non-UUID task id must fail");
    assert_eq!(err.code, "invalid_identifier");
}
