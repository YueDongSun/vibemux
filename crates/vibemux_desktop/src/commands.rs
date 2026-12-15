//! The typed commands the webview may call.
//!
//! Every command is a thin wrapper: it validates arguments and delegates
//! blocking work to a service function over `&AppState`. The webview never
//! passes a filesystem path; it passes the `project_key` of a folder the
//! Rust side already knows.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, State};
use uuid::Uuid;
use vibemux_client::supervisor_model::{ConnectionStatus, SupervisorAction, SupervisorSnapshot};

use crate::app_state::AppState;
use crate::ask_registry;
use crate::command_error::CommandError;
use crate::console_service;
use crate::desktop_settings::SettingsPatch;
use crate::project_registry;
use crate::project_status;
use crate::ui_contract::{
    AboutInfo, AskReply, AskStatus, AskTargets, ConsoleSection, ConsoleSectionName, ProjectRow,
    SearchEntry, SettingsView,
};
use crate::windows;

const MAX_SEARCH_QUERY_BYTES: usize = 256;
const MAX_SEARCH_RESULTS: usize = 8;
const FIRST_SNAPSHOT_WAIT: Duration = Duration::from_millis(1500);

fn spawn_service<T, F>(
    state: State<'_, Arc<AppState>>,
    task: F,
) -> impl std::future::Future<Output = Result<T, CommandError>>
where
    T: Send + 'static,
    F: FnOnce(Arc<AppState>) -> Result<T, CommandError> + Send + 'static,
{
    let app_state = Arc::clone(&state);
    async move {
        tauri::async_runtime::spawn_blocking(move || task(app_state))
            .await
            .map_err(|error| {
                CommandError::new(
                    "desktop_worker_failed",
                    format!("Background command failed: {error}"),
                )
            })?
    }
}

/// Lists remembered project folders and their daemon state.
#[tauri::command(rename_all = "snake_case")]
pub async fn projects_list(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ProjectRow>, CommandError> {
    spawn_service(state, |app_state| {
        Ok(project_status::projects_list(&app_state))
    })
    .await
}

/// Opens the native folder dialog and remembers/selects the picked folder.
#[tauri::command(rename_all = "snake_case")]
pub async fn project_pick(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<ProjectRow>, CommandError> {
    spawn_service(state, |app_state| project_status::project_pick(&app_state)).await
}

/// Selects a remembered project folder as the active workspace.
#[tauri::command(rename_all = "snake_case")]
pub async fn project_select(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        project_status::project_select(&app_state, &project_key)
    })
    .await
}

/// Forgets a remembered project folder.
#[tauri::command(rename_all = "snake_case")]
pub async fn project_forget(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        project_status::project_forget(&app_state, &project_key)
    })
    .await
}

/// Starts the daemon for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn daemon_start(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        project_status::daemon_start(&app_state, &project_key)
    })
    .await
}

/// Stops the daemon for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn daemon_stop(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        project_status::daemon_stop(&app_state, &project_key)
    })
    .await
}

/// Returns the latest `SupervisorSnapshot` for `project_key`.
pub fn tasks_snapshot_sync(
    state: &AppState,
    project_key: &str,
) -> Result<SupervisorSnapshot, CommandError> {
    let _folder = project_registry::resolve_folder(state, project_key)?;
    if state.active_project_key().as_deref() != Some(project_key) {
        project_status::project_select(state, project_key)?;
    }
    let deadline = Instant::now() + FIRST_SNAPSHOT_WAIT;
    loop {
        if let Some(snapshot) = state.active_snapshot_if(project_key) {
            if snapshot.connection.status != ConnectionStatus::Connecting
                || Instant::now() >= deadline
            {
                return Ok((*snapshot).clone());
            }
        } else if Instant::now() >= deadline {
            return Ok(SupervisorSnapshot::unavailable());
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Returns the latest `SupervisorSnapshot` for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn tasks_snapshot(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<SupervisorSnapshot, CommandError> {
    spawn_service(state, move |app_state| {
        tasks_snapshot_sync(&app_state, &project_key)
    })
    .await
}

fn validate_uuid(raw: &str) -> Result<(), CommandError> {
    Uuid::parse_str(raw)
        .map(|_| ())
        .map_err(|_| CommandError::new("invalid_identifier", "Identifier must be a valid UUID."))
}

fn validate_supervisor_action(action: &SupervisorAction) -> Result<(), CommandError> {
    match action {
        SupervisorAction::Refresh => Ok(()),
        SupervisorAction::LoadMoreTasks { cursor } => {
            if cursor.trim().is_empty() {
                Err(CommandError::new(
                    "invalid_identifier",
                    "Pagination cursor must not be empty.",
                ))
            } else {
                Ok(())
            }
        }
        SupervisorAction::LoadTask { task_id } => validate_uuid(task_id),
        SupervisorAction::InspectTerminal { task_id, run_id }
        | SupervisorAction::LinkTerminal {
            task_id, run_id, ..
        } => {
            validate_uuid(task_id)?;
            validate_uuid(run_id)
        }
        SupervisorAction::FocusTerminal { binding_id }
        | SupervisorAction::UnlinkTerminal { binding_id } => validate_uuid(binding_id),
    }
}

/// Validates and submits a `SupervisorAction` to `project_key`'s active client.
pub fn supervisor_action_sync(
    state: &AppState,
    project_key: &str,
    action: SupervisorAction,
) -> Result<(), CommandError> {
    validate_supervisor_action(&action)?;
    let _folder = project_registry::resolve_folder(state, project_key)?;
    if state.active_project_key().as_deref() != Some(project_key) {
        project_status::project_select(state, project_key)?;
    }
    if let SupervisorAction::LoadTask { task_id } = &action {
        state
            .console_service()
            .set_open_task(project_key, task_id.clone());
    }
    let client = state.active_client_handle(project_key).ok_or_else(|| {
        CommandError::new(
            "frontend_client_unavailable",
            "The workspace observation client is unavailable.",
        )
    })?;
    let guard = client.lock().map_err(|_| {
        CommandError::new(
            "frontend_client_unavailable",
            "The workspace observation client lock is poisoned.",
        )
    })?;
    guard
        .submit(action)
        .map_err(|message| CommandError::new("supervisor_queue_busy", message))
}

/// Validates and submits a `SupervisorAction` for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn supervisor_action(
    state: State<'_, Arc<AppState>>,
    project_key: String,
    action: SupervisorAction,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        supervisor_action_sync(&app_state, &project_key, action)
    })
    .await
}

/// Opens a detached window for `task_id` in `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn task_window_open(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    project_key: String,
    task_id: String,
) -> Result<(), CommandError> {
    validate_uuid(&task_id)?;
    let _folder = project_registry::resolve_folder(&state, &project_key)?;
    windows::open_task_window(&app, &project_key, &task_id).map_err(|error| {
        CommandError::new(
            "task_window_open_failed",
            format!("Could not open task window: {error}"),
        )
    })?;
    Ok(())
}

/// Lists available Ask targets for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_targets(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<AskTargets, CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_targets(&app_state, &project_key)
    })
    .await
}

/// Writes default read-only Ask routes for `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_setup(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_setup(&app_state, &project_key)
    })
    .await
}

/// Records once-per-folder confirmation for paid Ask inference.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_confirm(
    state: State<'_, Arc<AppState>>,
    project_key: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_confirm(&app_state, &project_key)
    })
    .await
}

/// Starts one read-only Ask turn and returns its `ask_id`.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_submit(
    state: State<'_, Arc<AppState>>,
    project_key: String,
    harness: String,
    prompt: String,
) -> Result<String, CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_submit(&app_state, &project_key, &harness, &prompt)
    })
    .await
}

/// Cancels a running Ask.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_cancel(
    state: State<'_, Arc<AppState>>,
    ask_id: String,
) -> Result<(), CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_cancel(&app_state, &ask_id)
    })
    .await
}

/// Returns content-free status for `ask_id`.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_status(
    state: State<'_, Arc<AppState>>,
    ask_id: String,
) -> Result<AskStatus, CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_status(&app_state, &ask_id)
    })
    .await
}

/// Returns the reply text for `ask_id`.
#[tauri::command(rename_all = "snake_case")]
pub async fn ask_reply(
    state: State<'_, Arc<AppState>>,
    ask_id: String,
) -> Result<AskReply, CommandError> {
    spawn_service(state, move |app_state| {
        ask_registry::ask_reply(&app_state, &ask_id)
    })
    .await
}

/// Returns content-free Console data for one section of `project_key`.
#[tauri::command(rename_all = "snake_case")]
pub async fn console_section(
    state: State<'_, Arc<AppState>>,
    project_key: String,
    section: ConsoleSectionName,
) -> Result<ConsoleSection, CommandError> {
    spawn_service(state, move |app_state| {
        console_service::console_section(&app_state, &project_key, section)
    })
    .await
}

/// Re-runs the read-only local probe.
#[tauri::command(rename_all = "snake_case")]
pub async fn probe_rerun(state: State<'_, Arc<AppState>>) -> Result<(), CommandError> {
    spawn_service(state, |app_state| console_service::probe_rerun(&app_state)).await
}

/// Ranks up to 8 quick-switcher entries across tasks, projects, session Asks,
/// and fixed actions.
pub fn quick_search_sync(state: &AppState, query: &str) -> Result<Vec<SearchEntry>, CommandError> {
    if query.len() > MAX_SEARCH_QUERY_BYTES {
        return Err(CommandError::new(
            "query_too_long",
            "Search query exceeds the 256-byte limit.",
        ));
    }

    let mut entries = Vec::new();
    if let Some(active_key) = state.active_project_key() {
        if let Some(snapshot) = state.active_snapshot_if(&active_key) {
            for task in &snapshot.tasks {
                let mut detail = vec![task.task_id.clone(), task.executor.clone()];
                detail.extend(task.runs.iter().map(|run| run.harness.clone()));
                entries.push(SearchEntry {
                    kind: "task".to_owned(),
                    label: task.title.clone(),
                    detail: detail.join(" "),
                    target: task.task_id.clone(),
                });
            }
        }
        for (ask_id, preview, harness_label) in
            state.ask_registry().session_entries_for(&active_key)
        {
            entries.push(SearchEntry {
                kind: "ask".to_owned(),
                label: preview,
                detail: format!("Ask · {harness_label}"),
                target: ask_id,
            });
        }
    }

    for project in project_status::projects_list(state) {
        entries.push(SearchEntry {
            kind: "project".to_owned(),
            label: project.name,
            detail: format!("project · {}", project.project_key),
            target: project.project_key,
        });
    }

    for (label, target) in [
        ("New chat", "new_chat"),
        ("Settings", "settings"),
        ("Console", "console"),
        ("Keyboard shortcuts", "shortcut_overlay"),
        ("Toggle sidebar", "toggle_sidebar"),
        ("Light", "appearance:light"),
        ("Dark", "appearance:dark"),
        ("Match system", "appearance:system"),
    ] {
        entries.push(SearchEntry {
            kind: "action".to_owned(),
            label: label.to_owned(),
            detail: "action".to_owned(),
            target: target.to_owned(),
        });
    }

    for agent_name in console_service::cached_agent_names(state) {
        entries.push(SearchEntry {
            kind: "agent".to_owned(),
            label: agent_name.clone(),
            detail: "agent".to_owned(),
            target: agent_name,
        });
    }

    let trimmed = query.trim().to_lowercase();
    if trimmed.is_empty() {
        entries.truncate(MAX_SEARCH_RESULTS);
        return Ok(entries);
    }

    let mut ranked: Vec<(u8, SearchEntry)> = entries
        .into_iter()
        .filter_map(|entry| search_rank(&entry, &trimmed).map(|rank| (rank, entry)))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    Ok(ranked
        .into_iter()
        .take(MAX_SEARCH_RESULTS)
        .map(|(_, entry)| entry)
        .collect())
}

fn search_rank(entry: &SearchEntry, query: &str) -> Option<u8> {
    let label = entry.label.to_lowercase();
    if label.starts_with(query) {
        return Some(0);
    }
    let word_start = label
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| word.starts_with(query));
    if word_start {
        return Some(1);
    }
    if label.contains(query) {
        return Some(2);
    }
    entry.detail.to_lowercase().contains(query).then_some(3)
}

/// Quick switcher query.
#[tauri::command(rename_all = "snake_case")]
pub async fn quick_search(
    state: State<'_, Arc<AppState>>,
    query: String,
) -> Result<Vec<SearchEntry>, CommandError> {
    spawn_service(state, move |app_state| {
        quick_search_sync(&app_state, &query)
    })
    .await
}

/// Opens an `https://` URL in the system browser.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_link(_state: State<'_, Arc<AppState>>, url: String) -> Result<(), CommandError> {
    tauri::async_runtime::spawn_blocking(move || ask_registry::open_link(&url))
        .await
        .map_err(|error| {
            CommandError::new(
                "desktop_worker_failed",
                format!("Could not open link: {error}"),
            )
        })?
}

/// The current settings.
#[tauri::command(rename_all = "snake_case")]
pub async fn settings_get(state: State<'_, Arc<AppState>>) -> Result<SettingsView, CommandError> {
    Ok(SettingsView::from(state.settings()))
}

/// Applies the supplied patch and writes `desktop_settings.json`.
#[tauri::command(rename_all = "snake_case")]
pub async fn settings_set(
    state: State<'_, Arc<AppState>>,
    patch: SettingsPatch,
) -> Result<SettingsView, CommandError> {
    spawn_service(state, move |app_state| {
        app_state.apply_settings(&patch).map_err(|_| {
            CommandError::new(
                "settings_save_failed",
                "Appearance settings could not be saved. The previous settings were preserved.",
            )
        })?;
        Ok(SettingsView::from(app_state.settings()))
    })
    .await
}

/// The app and WebView versions for Settings -> About.
#[tauri::command(rename_all = "snake_case")]
pub async fn about_info() -> Result<AboutInfo, CommandError> {
    Ok(AboutInfo {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        webview_version: tauri::webview_version().unwrap_or_else(|_| "unknown".to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_sink::RecordingEventSink;

    #[test]
    fn quick_search_caps_results_and_query_length() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = AppState::new(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
        );
        for index in 0..10 {
            let folder = temp.path().join(format!("proj_{index}"));
            std::fs::create_dir_all(&folder).expect("dir");
            project_registry::register_folder(&state, &folder).expect("register");
        }

        let too_long = "x".repeat(300);
        let err = quick_search_sync(&state, &too_long).expect_err("query too long");
        assert_eq!(err.code, "query_too_long");

        let many = quick_search_sync(&state, "proj").expect("search");
        assert_eq!(many.len(), MAX_SEARCH_RESULTS);

        let empty = quick_search_sync(&state, "").expect("empty query");
        assert_eq!(empty.len(), MAX_SEARCH_RESULTS);
        assert_eq!(empty[0].kind, "project");
    }

    #[test]
    fn supervisor_action_rejects_a_non_uuid_task_id() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = AppState::new(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
        );
        let project = temp.path().join("proj");
        std::fs::create_dir_all(&project).expect("dir");
        let (key, _) = project_registry::register_folder(&state, &project).expect("register");

        let err = supervisor_action_sync(
            &state,
            &key,
            SupervisorAction::LoadTask {
                task_id: "x".to_owned(),
            },
        )
        .expect_err("invalid uuid");
        assert_eq!(err.code, "invalid_identifier");
    }
}
