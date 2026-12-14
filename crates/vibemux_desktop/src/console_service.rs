//! Content-free Console reads: daemon feed (stopped 30 s after the page closes),
//! local probe view model, and Git workspace inventory.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;
use vibemux_client::{
    change_notifier::ChangeNotifier,
    daemon_feed::{DaemonFeed, FeedRequest},
    daemon_model::{DaemonView, Section},
    supervisor_model::ConnectionStatus,
    view_model::{AgentView, ViewModel, route_label},
    workspace_inventory::{self, Workspace},
};
use vibemux_harness::dispatch::AdapterSupport;
use vibemux_probe::{ProbeConfig, ProbeState};

use crate::app_state::AppState;
use crate::command_error::CommandError;
use crate::event_sink::EventSink;
use crate::project_registry;
use crate::ui_contract::{ConsoleSection, ConsoleSectionName, SectionDto, UiEvent};

const FEED_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const REAPER_INTERVAL: Duration = Duration::from_secs(5);

/// Monotonic clock abstraction for deterministic feed-expiry tests.
pub(crate) trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

#[derive(Debug, Default)]
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

struct ConsoleWakeNotifier {
    tx: mpsc::SyncSender<()>,
}

impl ChangeNotifier for ConsoleWakeNotifier {
    fn notify(&self) {
        let _ = self.tx.try_send(());
    }
}

struct ActiveFeed {
    project_key: String,
    feed: Arc<Mutex<DaemonFeed>>,
    stop: Arc<AtomicBool>,
    tx: mpsc::SyncSender<()>,
    forwarder: Option<JoinHandle<()>>,
}

impl ActiveFeed {
    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.tx.try_send(());
        if let Some(handle) = self.forwarder.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ActiveFeed {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

#[derive(Clone, Debug, Default)]
enum WorkspaceState {
    #[default]
    NotLoaded,
    Loading,
    Loaded(Workspace),
    Failed(String),
}

struct ConsoleInner {
    active_feed: Option<ActiveFeed>,
    last_section_access: Option<Instant>,
    daemon_view: Option<Arc<DaemonView>>,
    workspace_project: Option<String>,
    workspace_state: WorkspaceState,
    view_model: Option<ViewModel>,
    probe_running: bool,
    probe_error: Option<String>,
    feed_open_task_by_project: HashMap<String, String>,
}

impl Default for ConsoleInner {
    fn default() -> Self {
        Self {
            active_feed: None,
            last_section_access: None,
            daemon_view: None,
            workspace_project: None,
            workspace_state: WorkspaceState::NotLoaded,
            view_model: None,
            probe_running: false,
            probe_error: None,
            feed_open_task_by_project: HashMap::new(),
        }
    }
}

/// Manages the console daemon feed, workspace loader, and read-only probe.
pub(crate) struct ConsoleService {
    inner: Mutex<ConsoleInner>,
    clock: Arc<dyn Clock>,
    stop_state: Mutex<bool>,
    wake: Condvar,
    reaper: Mutex<Option<JoinHandle<()>>>,
}

impl ConsoleService {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            inner: Mutex::new(ConsoleInner::default()),
            clock,
            stop_state: Mutex::new(false),
            wake: Condvar::new(),
            reaper: Mutex::new(None),
        }
    }

    pub(crate) fn start_reaper(&self, app_state: &Arc<AppState>) {
        let Ok(mut guard) = self.reaper.lock() else {
            return;
        };
        if guard.is_some() {
            return;
        }
        let weak = Arc::downgrade(app_state);
        if let Ok(handle) = thread::Builder::new()
            .name("desktop_console_reaper".into())
            .spawn(move || {
                while let Some(state) = weak.upgrade() {
                    state.console_service().prune_idle();
                    let Ok(guard) = state.console_service().stop_state.lock() else {
                        break;
                    };
                    if *guard {
                        break;
                    }
                    let (guard, _) = state
                        .console_service()
                        .wake
                        .wait_timeout(guard, REAPER_INTERVAL)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if *guard {
                        break;
                    }
                }
            })
        {
            *guard = Some(handle);
        }
    }

    pub(crate) fn reset(&self) {
        let old_feed = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.daemon_view = None;
            inner.last_section_access = None;
            inner.workspace_project = None;
            inner.workspace_state = WorkspaceState::NotLoaded;
            inner.active_feed.take()
        };
        drop(old_feed);
    }

    pub(crate) fn prune_idle(&self) -> bool {
        let now = self.clock.now();
        let expired = {
            let Ok(mut inner) = self.inner.lock() else {
                return false;
            };
            let should_stop = inner.active_feed.is_some()
                && inner
                    .last_section_access
                    .is_some_and(|last| now.saturating_duration_since(last) >= FEED_IDLE_TIMEOUT);
            if should_stop {
                inner.last_section_access = None;
                inner.active_feed.take()
            } else {
                None
            }
        };
        let stopped = expired.is_some();
        drop(expired);
        stopped
    }

    #[cfg(test)]
    pub(crate) fn has_active_feed(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.active_feed.is_some())
            .unwrap_or(false)
    }

    pub(crate) fn set_open_task(&self, project_key: &str, task_id: String) {
        let feed_handle = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner
                .feed_open_task_by_project
                .insert(project_key.to_owned(), task_id.clone());
            inner
                .active_feed
                .as_ref()
                .filter(|active| active.project_key == project_key)
                .map(|active| Arc::clone(&active.feed))
        };
        if let Some(feed) = feed_handle
            && let Ok(guard) = feed.lock()
        {
            let _ = guard.request(FeedRequest::OpenTask(task_id));
        }
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut guard) = self.stop_state.lock() {
            *guard = true;
        }
        self.wake.notify_all();
        if let Ok(mut guard) = self.reaper.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
        self.reset();
    }

    fn ensure_feed(
        &self,
        state: &AppState,
        project_key: &str,
        folder: &Path,
        sink: &Arc<dyn EventSink>,
    ) {
        let now = self.clock.now();
        let (need_start, old_feed, open_task) = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.last_section_access = Some(now);
            let same = inner
                .active_feed
                .as_ref()
                .is_some_and(|active| active.project_key == project_key);
            if same {
                (false, None, None)
            } else {
                let old = inner.active_feed.take();
                inner.daemon_view = None;
                let task = inner.feed_open_task_by_project.get(project_key).cloned();
                (true, old, task)
            }
        };
        drop(old_feed);
        if !need_start {
            return;
        }

        let (tx, rx) = mpsc::sync_channel::<()>(8);
        let notifier = Arc::new(ConsoleWakeNotifier { tx: tx.clone() });
        let Ok(feed) = DaemonFeed::start_with_notifier(folder, notifier) else {
            if let Ok(mut inner) = self.inner.lock() {
                inner.daemon_view = Some(Arc::new(DaemonView::not_running(
                    "console_feed_unavailable",
                )));
            }
            return;
        };
        if let Some(task_id) = open_task {
            let _ = feed.request(FeedRequest::OpenTask(task_id));
        }

        let feed_arc = Arc::new(Mutex::new(feed));
        let stop = Arc::new(AtomicBool::new(false));
        let feed_for_thread = Arc::clone(&feed_arc);
        let stop_for_thread = Arc::clone(&stop);
        let console_arc = Arc::clone(state.console_service_arc());
        let sink_for_thread = Arc::clone(sink);
        let key_for_thread = project_key.to_owned();

        let forwarder = thread::Builder::new()
            .name("desktop_console_forwarder".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    while rx.try_recv().is_ok() {}
                    if stop_for_thread.load(Ordering::Acquire) {
                        break;
                    }
                    let view = feed_for_thread
                        .lock()
                        .ok()
                        .and_then(|mut guard| guard.latest());
                    if let Some(view) = view {
                        if let Ok(mut inner) = console_arc.inner.lock()
                            && inner
                                .active_feed
                                .as_ref()
                                .is_some_and(|active| active.project_key == key_for_thread)
                        {
                            inner.daemon_view = Some(view);
                        }
                        sink_for_thread.emit(UiEvent::ConsoleChanged {
                            project_key: key_for_thread.clone(),
                        });
                    }
                }
            })
            .ok();

        if let Ok(mut inner) = self.inner.lock() {
            inner.active_feed = Some(ActiveFeed {
                project_key: project_key.to_owned(),
                feed: feed_arc,
                stop,
                tx,
                forwarder,
            });
        }
    }

    fn ensure_workspace_load(
        &self,
        state: &AppState,
        project_key: &str,
        folder: &Path,
        sink: &Arc<dyn EventSink>,
    ) {
        let should_spawn = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            if inner.workspace_project.as_deref() != Some(project_key) {
                inner.workspace_project = Some(project_key.to_owned());
                inner.workspace_state = WorkspaceState::NotLoaded;
            }
            if matches!(inner.workspace_state, WorkspaceState::NotLoaded) {
                inner.workspace_state = WorkspaceState::Loading;
                true
            } else {
                false
            }
        };
        if !should_spawn {
            return;
        }
        let console_arc = Arc::clone(state.console_service_arc());
        let sink_for_thread = Arc::clone(sink);
        let key = project_key.to_owned();
        let folder_owned = folder.to_path_buf();
        let _ = thread::Builder::new()
            .name("desktop_console_workspace".into())
            .spawn(move || {
                let result = workspace_inventory::load(&folder_owned);
                if let Ok(mut inner) = console_arc.inner.lock()
                    && inner.workspace_project.as_deref() == Some(key.as_str())
                {
                    inner.workspace_state = match result {
                        Ok(workspace) => WorkspaceState::Loaded(workspace),
                        Err(code) => WorkspaceState::Failed(code),
                    };
                }
                sink_for_thread.emit(UiEvent::ConsoleChanged { project_key: key });
            });
    }

    fn current_view_model(&self) -> Option<ViewModel> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.view_model.clone())
    }

    fn ensure_initial_probe(&self, state: &AppState, project_key: &str) {
        let should_start = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            if inner.view_model.is_some() || inner.probe_running {
                false
            } else {
                inner.probe_running = true;
                true
            }
        };
        if should_start {
            spawn_probe_worker(state, Some(project_key.to_owned()));
        }
    }
}

impl Drop for ConsoleService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Converts a `vibemux_client::daemon_model::Section<T>` into a serializable [`SectionDto`].
pub fn section_dto<T, U>(section: &Section<T>, map: impl FnOnce(&T) -> U) -> SectionDto<U> {
    match section {
        Section::Waiting => SectionDto::Waiting,
        Section::Loaded(value) => SectionDto::Loaded { data: map(value) },
        Section::Unavailable(reason) => SectionDto::Unavailable {
            code: reason.code.clone(),
            hint: reason.hint.clone(),
        },
    }
}

/// Re-runs the read-only launcher/gateway/A2A probe. Fails with `probe_busy` if
/// one is already running.
pub fn probe_rerun(state: &AppState) -> Result<(), CommandError> {
    {
        let Ok(mut inner) = state.console_service().inner.lock() else {
            return Err(CommandError::new(
                "probe_state_unavailable",
                "Console probe state is unavailable.",
            ));
        };
        if inner.probe_running {
            return Err(CommandError::new(
                "probe_busy",
                "A read-only probe is already running.",
            ));
        }
        inner.probe_running = true;
        inner.probe_error = None;
    }
    let active_key = state.active_project_key();
    spawn_probe_worker(state, active_key);
    Ok(())
}

fn spawn_probe_worker(state: &AppState, project_key: Option<String>) {
    let console_arc = Arc::clone(state.console_service_arc());
    let sink = Arc::clone(state.sink());
    let spawned = thread::Builder::new()
        .name("desktop_console_probe".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let outcome = match runtime {
                Ok(rt) => {
                    let report =
                        rt.block_on(vibemux_probe::run_probe(&ProbeConfig::from_environment()));
                    Ok(ViewModel::from_report(&report))
                }
                Err(_) => Err("frontend_runtime_unavailable".to_owned()),
            };
            if let Ok(mut inner) = console_arc.inner.lock() {
                inner.probe_running = false;
                match outcome {
                    Ok(vm) => {
                        inner.view_model = Some(vm);
                        inner.probe_error = None;
                    }
                    Err(code) => {
                        inner.probe_error = Some(code);
                    }
                }
            }
            if let Some(project_key) = project_key {
                sink.emit(UiEvent::ConsoleChanged { project_key });
            }
        });
    if spawned.is_err()
        && let Ok(mut inner) = state.console_service().inner.lock()
    {
        inner.probe_running = false;
        inner.probe_error = Some("frontend_worker_unavailable".to_owned());
    }
}

#[derive(Serialize)]
struct BranchDto {
    name: String,
    role: String,
    commit: String,
    upstream: String,
}

#[derive(Serialize)]
struct WorkspaceDto {
    current_branch: String,
    head: String,
    baseline: String,
    ahead: u64,
    behind: u64,
    staged: usize,
    unstaged: usize,
    untracked: usize,
    change_detection: String,
    branches: Vec<BranchDto>,
    worktrees: Vec<String>,
}

fn workspace_dto(ws: &Workspace) -> WorkspaceDto {
    WorkspaceDto {
        current_branch: ws.current_branch.clone(),
        head: ws.head.clone(),
        baseline: ws.baseline.clone(),
        ahead: ws.ahead,
        behind: ws.behind,
        staged: ws.staged,
        unstaged: ws.unstaged,
        untracked: ws.untracked,
        change_detection: ws.change_detection.clone(),
        branches: ws
            .branches
            .iter()
            .map(|branch| BranchDto {
                name: branch.name.clone(),
                role: branch.role.clone(),
                commit: branch.commit.clone(),
                upstream: branch.upstream.clone(),
            })
            .collect(),
        worktrees: ws.worktrees.clone(),
    }
}

#[derive(Serialize)]
struct AgentDto {
    name: String,
    launcher_state: &'static str,
    authentication_state: &'static str,
    inference_state: &'static str,
    version: String,
    route: &'static str,
    adapter_summary: String,
    askable: bool,
    ask_ready: bool,
    code: String,
}

fn probe_state_label(state: ProbeState) -> &'static str {
    match state {
        ProbeState::Verified => "Verified",
        ProbeState::Failed => "Failed",
        ProbeState::Unavailable => "Unavailable",
        ProbeState::NotRun => "Not run",
    }
}

fn agent_dto(agent: &AgentView, ask_ready: &[String]) -> AgentDto {
    let ask_ready_flag = ask_ready.iter().any(|name| name == &agent.name);
    let askable = agent.launcher_state == ProbeState::Verified
        && agent.adapter.support == AdapterSupport::Execute;
    AgentDto {
        name: agent.name.clone(),
        launcher_state: probe_state_label(agent.launcher_state),
        authentication_state: probe_state_label(agent.authentication_state),
        inference_state: probe_state_label(agent.inference_state),
        version: agent.version.clone(),
        route: route_label(agent.route),
        adapter_summary: agent.adapter.summary(),
        askable,
        ask_ready: ask_ready_flag,
        code: agent.code.clone(),
    }
}

/// Returns the content-free payload for one Console tab of `project_key`.
pub fn console_section(
    state: &AppState,
    project_key: &str,
    section: ConsoleSectionName,
) -> Result<ConsoleSection, CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    let service = state.console_service();
    service.ensure_feed(state, project_key, &folder, state.sink());
    if matches!(
        section,
        ConsoleSectionName::Overview | ConsoleSectionName::Workspace
    ) {
        service.ensure_workspace_load(state, project_key, &folder, state.sink());
    }
    if matches!(
        section,
        ConsoleSectionName::Overview | ConsoleSectionName::Harnesses
    ) {
        service.ensure_initial_probe(state, project_key);
    }

    let (daemon_view, workspace_state, view_model, probe_running, probe_error) = {
        let Ok(inner) = service.inner.lock() else {
            return Err(CommandError::new(
                "console_state_unavailable",
                "Console state is unavailable.",
            ));
        };
        (
            inner.daemon_view.clone(),
            inner.workspace_state.clone(),
            inner.view_model.clone(),
            inner.probe_running,
            inner.probe_error.clone(),
        )
    };

    let daemon = daemon_view
        .as_deref()
        .cloned()
        .unwrap_or_else(DaemonView::waiting);
    let observed_at = daemon.observed_at.clone();

    let ask_ready: Vec<String> = match &daemon.routes {
        Section::Loaded(routes) => routes
            .iter()
            .filter(|route| route.mode == "executes")
            .map(|route| route.harness.clone())
            .collect(),
        _ => Vec::new(),
    };

    let body = match section {
        ConsoleSectionName::Overview => {
            let active_snap = state.active_snapshot_if(project_key);
            let connection = active_snap
                .as_ref()
                .map(|snap| snap.connection.clone())
                .unwrap_or_else(|| vibemux_client::supervisor_model::ConnectionState {
                    status: ConnectionStatus::Connecting,
                    detail: Some(daemon.connection.clone()),
                    ..Default::default()
                });
            let ws_dto = match &workspace_state {
                WorkspaceState::NotLoaded | WorkspaceState::Loading => SectionDto::Waiting,
                WorkspaceState::Loaded(ws) => SectionDto::Loaded {
                    data: workspace_dto(ws),
                },
                WorkspaceState::Failed(code) => SectionDto::Unavailable {
                    code: code.clone(),
                    hint: "Run vibemuxctl workspace status in this folder for details.".to_owned(),
                },
            };
            let harnesses_summary = view_model.as_ref().map(|vm| {
                let detected = vm
                    .agents
                    .iter()
                    .filter(|agent| agent.launcher_state == ProbeState::Verified)
                    .count();
                serde_json::json!({
                    "detected": detected,
                    "total": vm.agents.len(),
                    "ask_ready": ask_ready,
                    "probed": vm.observed_at,
                })
            });
            serde_json::json!({
                "folder_name": vibemux_client::project_folder::display_name(&folder),
                "connection": connection,
                "harnesses": harnesses_summary,
                "workspace": ws_dto,
                "daemon": {
                    "status": daemon.connection,
                    "health": section_dto(&daemon.health, |h| serde_json::json!({"status": h.status, "schema": h.schema, "queue": h.queue})),
                    "routes_count": section_dto(&daemon.routes, Vec::len),
                    "tasks_count": section_dto(&daemon.tasks, |list| list.rows.len()),
                    "dsh_phase": section_dto(&daemon.dsh, |d| d.phase.clone()),
                    "workflow_readiness": section_dto(&daemon.workflow_readiness, |r| serde_json::json!({"configured": r.configured, "start_ready": r.start_ready, "blockers": r.blockers})),
                    "workflows_count": section_dto(&daemon.workflows, |list| list.rows.len()),
                    "decisions_count": section_dto(&daemon.decisions, Vec::len),
                }
            })
        }
        ConsoleSectionName::Harnesses => {
            let agents: Vec<AgentDto> = view_model
                .as_ref()
                .map(|vm| {
                    vm.agents
                        .iter()
                        .map(|agent| agent_dto(agent, &ask_ready))
                        .collect()
                })
                .unwrap_or_default();
            serde_json::json!({
                "probing": probe_running,
                "observed_at": view_model.as_ref().map(|vm| vm.observed_at.clone()),
                "probe_error": probe_error,
                "agents": agents,
            })
        }
        ConsoleSectionName::Workspace => {
            let ws_dto = match &workspace_state {
                WorkspaceState::NotLoaded | WorkspaceState::Loading => SectionDto::Waiting,
                WorkspaceState::Loaded(ws) => SectionDto::Loaded {
                    data: workspace_dto(ws),
                },
                WorkspaceState::Failed(code) => SectionDto::Unavailable {
                    code: code.clone(),
                    hint: "Run vibemuxctl workspace status in this folder for details.".to_owned(),
                },
            };
            serde_json::json!({ "workspace": ws_dto })
        }
        ConsoleSectionName::Tasks => serde_json::json!({
            "tasks": section_dto(&daemon.tasks, |list| serde_json::json!({
                "rows": list.rows.iter().map(|row| serde_json::json!({
                    "task_id": row.task_id,
                    "title": row.title,
                    "status": row.status,
                })).collect::<Vec<_>>(),
                "more": list.more,
            })),
            "task_detail": daemon.task_detail.as_ref().map(|detail| section_dto(detail, |d| serde_json::json!({
                "task_id": d.task_id,
                "title": d.title,
                "runs": d.runs,
                "events": d.events,
                "artifacts": d.artifacts,
                "truncated": d.truncated,
            }))),
        }),
        ConsoleSectionName::Daemon => serde_json::json!({
            "connection": daemon.connection,
            "health": section_dto(&daemon.health, |h| serde_json::json!({
                "status": h.status,
                "schema": h.schema,
                "queue": h.queue,
            })),
            "routes": section_dto(&daemon.routes, |routes| routes.iter().map(|r| serde_json::json!({
                "harness": r.harness,
                "protocol": r.protocol,
                "mode": r.mode,
            })).collect::<Vec<_>>()),
            "plugins": section_dto(&daemon.plugins, |plugins| plugins.iter().map(|p| serde_json::json!({
                "plugin_id": p.plugin_id,
                "state": p.state,
                "restarts": p.restarts,
                "last_error": p.last_error,
            })).collect::<Vec<_>>()),
        }),
        ConsoleSectionName::Sessions => serde_json::json!({
            "dsh": section_dto(&daemon.dsh, |d| serde_json::json!({
                "phase": d.phase,
                "provider": d.provider,
                "model": d.model,
                "turns": d.turns,
                "transport_open": d.transport_open,
            })),
            "workflow_readiness": section_dto(&daemon.workflow_readiness, |r| serde_json::json!({
                "configured": r.configured,
                "compiler_available": r.compiler_available,
                "start_ready": r.start_ready,
                "blockers": r.blockers,
            })),
            "workflows": section_dto(&daemon.workflows, |list| serde_json::json!({
                "rows": list.rows.iter().map(|w| serde_json::json!({
                    "workflow_id": w.workflow_id,
                    "short_id": w.short_id,
                    "workflow_key": w.workflow_key,
                    "phase": w.phase,
                    "version": w.version,
                    "evidence_class": w.evidence_class,
                    "updated_at_ms": w.updated_at_ms,
                    "failure_code": w.failure_code,
                })).collect::<Vec<_>>(),
                "more": list.more,
            })),
            "slots": section_dto(&daemon.slots, |s| serde_json::json!({
                "evidence_class": s.evidence_class,
                "rows": s.rows,
            })),
        }),
        ConsoleSectionName::Decisions => serde_json::json!({
            "decisions": section_dto(&daemon.decisions, |items| items.iter().map(|d| serde_json::json!({
                "decision_id": d.decision_id,
                "status": d.status,
                "chosen": d.chosen,
                "source": d.source,
                "created": d.created,
                "consumed": d.consumed,
                "created_sequence": d.created_sequence,
            })).collect::<Vec<_>>()),
        }),
    };

    Ok(ConsoleSection {
        section,
        observed_at,
        body,
    })
}

/// Returns known agent names from the last probe run, if any, for quick search.
pub(crate) fn cached_agent_names(state: &AppState) -> Vec<String> {
    state
        .console_service()
        .current_view_model()
        .map(|vm| vm.agents.into_iter().map(|a| a.name).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use vibemux_client::daemon_model::unavailable;

    use super::*;
    use crate::event_sink::RecordingEventSink;
    use crate::project_status::CliJobRunner;

    struct FakeClock {
        now: Mutex<Instant>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now: Mutex::new(Instant::now()),
            }
        }

        fn advance(&self, duration: Duration) {
            if let Ok(mut guard) = self.now.lock() {
                *guard += duration;
            }
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            *self.now.lock().expect("clock")
        }
    }

    #[test]
    fn section_dto_maps_each_state() {
        let waiting: Section<String> = Section::Waiting;
        assert_eq!(
            serde_json::to_value(section_dto(&waiting, |v| v.clone())).expect("json"),
            serde_json::json!({"state": "waiting"})
        );

        let loaded = Section::Loaded("ok".to_owned());
        assert_eq!(
            serde_json::to_value(section_dto(&loaded, |v| v.clone())).expect("json"),
            serde_json::json!({"state": "loaded", "data": "ok"})
        );

        let unavail: Section<String> = Section::Unavailable(unavailable("daemon_not_running"));
        let unavail_json =
            serde_json::to_value(section_dto(&unavail, |v| v.clone())).expect("json");
        assert_eq!(unavail_json["state"], "unavailable");
        assert_eq!(unavail_json["code"], "daemon_not_running");
        assert!(unavail_json["hint"].as_str().is_some_and(|h| !h.is_empty()));
    }

    #[test]
    fn a_second_probe_while_one_runs_is_busy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = AppState::new(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
        );
        {
            let mut inner = state.console_service().inner.lock().expect("lock");
            inner.probe_running = true;
        }
        let err = probe_rerun(&state).expect_err("second probe must be busy");
        assert_eq!(err.code, "probe_busy");
    }

    #[test]
    fn the_feed_stops_after_the_page_closes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let clock = Arc::new(FakeClock::new());
        let state = AppState::with_clock(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
            Arc::new(CliJobRunner),
            Arc::new(crate::ask_registry::WorkerAskSpawner),
            clock.clone(),
        );
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).expect("project dir");
        let (key, _) = project_registry::register_folder(&state, &project).expect("register");

        console_section(&state, &key, ConsoleSectionName::Daemon).expect("open console");
        assert!(state.console_service().has_active_feed());

        clock.advance(Duration::from_secs(29));
        assert!(!state.console_service().prune_idle());
        assert!(state.console_service().has_active_feed());

        clock.advance(Duration::from_secs(2));
        assert!(state.console_service().prune_idle());
        assert!(!state.console_service().has_active_feed());
    }
}
