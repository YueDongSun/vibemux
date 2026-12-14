//! Project daemon status tracking, start/stop jobs, and active project client.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use vibemux_client::{
    change_notifier::ChangeNotifier,
    daemon_control::{self, DaemonCommand, DaemonControlResult},
    daemon_session::DaemonSession,
    project_folder,
    supervisor_client::FrontendClient,
    supervisor_model::{ConnectionStatus, SupervisorAction, SupervisorSnapshot},
};
use vibemuxd::process::DaemonPaths;

use crate::app_state::AppState;
use crate::command_error::CommandError;
use crate::project_registry::{self, project_key_for};
use crate::ui_contract::{DaemonState, ProjectRow, UiEvent};

const STATUS_POLL_INTERVAL: Duration = Duration::from_secs(15);
const INSPECT_COOLDOWN: Duration = Duration::from_secs(60);

/// Runs `vibemuxctl daemon start|stop|inspect` for a project folder.
pub trait DaemonJobRunner: Send + Sync {
    fn run(&self, command: DaemonCommand, project_root: &Path) -> DaemonControlResult;

    fn inspect(&self, project_root: &Path) -> Option<String> {
        let _ = project_root;
        None
    }
}

/// Production job runner backed by `vibemux_client::daemon_control`.
#[derive(Debug, Default)]
pub struct CliJobRunner;

impl DaemonJobRunner for CliJobRunner {
    fn run(&self, command: DaemonCommand, project_root: &Path) -> DaemonControlResult {
        daemon_control::run(command, project_root)
    }

    fn inspect(&self, project_root: &Path) -> Option<String> {
        daemon_control::inspect(project_root)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CachedStatus {
    pub daemon: DaemonState,
    pub code: Option<String>,
    pub last_inspect: Option<Instant>,
}

impl Default for CachedStatus {
    fn default() -> Self {
        Self {
            daemon: DaemonState::Stopped,
            code: Some("daemon_not_running".to_owned()),
            last_inspect: None,
        }
    }
}

/// Coordinates per-project daemon status, in-flight jobs, and the non-active
/// polling worker.
pub(crate) struct StatusTracker {
    statuses: Mutex<HashMap<String, CachedStatus>>,
    in_flight: Mutex<HashMap<String, DaemonState>>,
    stop_state: Mutex<bool>,
    wake: Condvar,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl StatusTracker {
    pub(crate) fn new() -> Self {
        Self {
            statuses: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            stop_state: Mutex::new(false),
            wake: Condvar::new(),
            worker: Mutex::new(None),
        }
    }

    pub(crate) fn start_worker(&self, app_state: &Arc<AppState>) {
        let Ok(mut guard) = self.worker.lock() else {
            return;
        };
        if guard.is_some() {
            return;
        }
        let weak = Arc::downgrade(app_state);
        if let Ok(handle) = thread::Builder::new()
            .name("desktop_project_status".into())
            .spawn(move || {
                while let Some(state) = weak.upgrade() {
                    poll_non_active_projects(&state);
                    let Ok(guard) = state.status_tracker().stop_state.lock() else {
                        break;
                    };
                    if *guard {
                        break;
                    }
                    let (guard, _) = state
                        .status_tracker()
                        .wake
                        .wait_timeout(guard, STATUS_POLL_INTERVAL)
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

    pub(crate) fn stop_worker(&self) {
        if let Ok(mut guard) = self.stop_state.lock() {
            *guard = true;
        }
        self.wake.notify_all();
        if let Ok(mut guard) = self.worker.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }

    pub(crate) fn notify_poll(&self) {
        self.wake.notify_all();
    }

    pub(crate) fn cached(&self, project_key: &str) -> Option<CachedStatus> {
        self.statuses
            .lock()
            .ok()
            .and_then(|map| map.get(project_key).cloned())
    }

    pub(crate) fn set_cached(&self, project_key: String, status: CachedStatus) -> bool {
        let Ok(mut map) = self.statuses.lock() else {
            return false;
        };
        let changed = map
            .get(&project_key)
            .is_none_or(|prev| prev.daemon != status.daemon || prev.code != status.code);
        map.insert(project_key, status);
        changed
    }

    pub(crate) fn remove_cached(&self, project_key: &str) {
        if let Ok(mut map) = self.statuses.lock() {
            map.remove(project_key);
        }
    }

    pub(crate) fn in_flight_state(&self, project_key: &str) -> Option<DaemonState> {
        self.in_flight
            .lock()
            .ok()
            .and_then(|map| map.get(project_key).copied())
    }

    pub(crate) fn try_begin_job(&self, project_key: &str, state: DaemonState) -> bool {
        let Ok(mut map) = self.in_flight.lock() else {
            return false;
        };
        if map.contains_key(project_key) {
            return false;
        }
        map.insert(project_key.to_owned(), state);
        true
    }

    pub(crate) fn finish_job(&self, project_key: &str) {
        if let Ok(mut map) = self.in_flight.lock() {
            map.remove(project_key);
        }
    }
}

impl Drop for StatusTracker {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

struct ClientWakeNotifier {
    tx: mpsc::SyncSender<()>,
}

impl ChangeNotifier for ClientWakeNotifier {
    fn notify(&self) {
        let _ = self.tx.try_send(());
    }
}

pub(crate) struct ActiveClient {
    pub(crate) project_key: String,
    pub(crate) client: Arc<Mutex<FrontendClient>>,
    pub(crate) snapshot: Arc<Mutex<Arc<SupervisorSnapshot>>>,
    stop: Arc<Mutex<bool>>,
    tx: mpsc::SyncSender<()>,
    forwarder: Option<JoinHandle<()>>,
}

impl ActiveClient {
    pub(crate) fn stop_and_join(&mut self) {
        if let Ok(mut guard) = self.stop.lock() {
            *guard = true;
        }
        let _ = self.tx.try_send(());
        if let Some(handle) = self.forwarder.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ActiveClient {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

/// Lists every remembered project folder with its current daemon status.
#[must_use]
pub fn projects_list(state: &AppState) -> Vec<ProjectRow> {
    let settings = state.settings();
    let active_key = state.active_project_key();
    let confirmed_keys: HashSet<String> = settings
        .ask_confirmed_projects
        .iter()
        .map(|path| project_key_for(path))
        .collect();

    settings
        .project_folders
        .iter()
        .map(|folder| {
            let key = project_key_for(folder);
            let name = project_folder::display_name(folder);
            let missing = !folder.is_dir();
            let active = active_key.as_deref() == Some(key.as_str());
            let ask_confirmed = confirmed_keys.contains(&key);

            let (daemon, code) =
                if let Some(job_state) = state.status_tracker().in_flight_state(&key) {
                    (job_state, None)
                } else if missing {
                    (
                        DaemonState::Stopped,
                        Some("project_folder_missing".to_owned()),
                    )
                } else if active {
                    status_for_active(state, &key, folder)
                } else if let Some(cached) = state.status_tracker().cached(&key) {
                    (cached.daemon, cached.code)
                } else {
                    let probed = probe_project_status(state, &key, folder, None);
                    let res = (probed.daemon, probed.code.clone());
                    state.status_tracker().set_cached(key.clone(), probed);
                    res
                };

            ProjectRow {
                project_key: key,
                name,
                daemon,
                code,
                missing,
                active,
                ask_confirmed,
            }
        })
        .collect()
}

fn status_for_active(
    state: &AppState,
    project_key: &str,
    folder: &Path,
) -> (DaemonState, Option<String>) {
    if let Some(snapshot) = state.active_snapshot_if(project_key) {
        match snapshot.connection.status {
            ConnectionStatus::Connected => return (DaemonState::Running, None),
            ConnectionStatus::Connecting => {
                // Fall through to cached/probe so initial status doesn't claim Starting if stopped.
            }
            ConnectionStatus::Unavailable | ConnectionStatus::Disconnected => {
                if snapshot.connection.code.as_deref() == Some("daemon_not_running") {
                    return (DaemonState::Stopped, Some("daemon_not_running".to_owned()));
                }
                if let Some(cached) = state.status_tracker().cached(project_key)
                    && matches!(
                        cached.daemon,
                        DaemonState::Unreachable | DaemonState::Recoverable
                    )
                {
                    return (cached.daemon, cached.code);
                }
                let probed = probe_project_status(state, project_key, folder, None);
                let res = (probed.daemon, probed.code.clone());
                state
                    .status_tracker()
                    .set_cached(project_key.to_owned(), probed);
                return res;
            }
        }
    }
    if let Some(cached) = state.status_tracker().cached(project_key) {
        return (cached.daemon, cached.code);
    }
    let probed = probe_project_status(state, project_key, folder, None);
    let res = (probed.daemon, probed.code.clone());
    state
        .status_tracker()
        .set_cached(project_key.to_owned(), probed);
    res
}

fn probe_project_status(
    state: &AppState,
    _project_key: &str,
    folder: &Path,
    previous: Option<&CachedStatus>,
) -> CachedStatus {
    let Ok(paths) = DaemonPaths::from_project_root(folder) else {
        return CachedStatus {
            daemon: DaemonState::Unreachable,
            code: Some("daemon_paths_invalid".to_owned()),
            last_inspect: previous.and_then(|p| p.last_inspect),
        };
    };
    let mut session = DaemonSession::default();
    match session.connect(&paths) {
        Ok((_client, _)) => CachedStatus {
            daemon: DaemonState::Running,
            code: None,
            last_inspect: None,
        },
        Err(code) if code == "daemon_not_running" => CachedStatus {
            daemon: DaemonState::Stopped,
            code: Some(code),
            last_inspect: None,
        },
        Err(code) => {
            let now = Instant::now();
            let should_inspect = previous
                .and_then(|prev| prev.last_inspect)
                .is_none_or(|last| now.duration_since(last) >= INSPECT_COOLDOWN);
            if should_inspect {
                let inspected = state.job_runner().inspect(folder);
                let daemon = if inspected.as_deref() == Some("recoverable") {
                    DaemonState::Recoverable
                } else {
                    DaemonState::Unreachable
                };
                CachedStatus {
                    daemon,
                    code: Some(code),
                    last_inspect: Some(now),
                }
            } else if let Some(prev) = previous {
                CachedStatus {
                    daemon: prev.daemon,
                    code: Some(code),
                    last_inspect: prev.last_inspect,
                }
            } else {
                CachedStatus {
                    daemon: DaemonState::Unreachable,
                    code: Some(code),
                    last_inspect: None,
                }
            }
        }
    }
}

fn poll_non_active_projects(state: &AppState) {
    let active_key = state.active_project_key();
    let folders = state.settings().project_folders;
    let mut any_changed = false;
    for folder in folders {
        let key = project_key_for(&folder);
        if active_key.as_deref() == Some(key.as_str()) {
            continue;
        }
        if !folder.is_dir() {
            let next = CachedStatus {
                daemon: DaemonState::Stopped,
                code: Some("project_folder_missing".to_owned()),
                last_inspect: None,
            };
            if state.status_tracker().set_cached(key, next) {
                any_changed = true;
            }
            continue;
        }
        if state.status_tracker().in_flight_state(&key).is_some() {
            continue;
        }
        let prev = state.status_tracker().cached(&key);
        let next = probe_project_status(state, &key, &folder, prev.as_ref());
        if state.status_tracker().set_cached(key, next) {
            any_changed = true;
        }
    }
    if any_changed {
        state.sink().emit(UiEvent::ProjectsChanged);
    }
}

/// Opens the native folder dialog, registers the chosen folder, selects it,
/// and returns its row. Returns `Ok(None)` if the user cancelled.
pub fn project_pick(state: &AppState) -> Result<Option<ProjectRow>, CommandError> {
    if !project_folder::native_picker_available() {
        return Err(CommandError::new(
            "folder_dialog_unsupported",
            "Native folder selection is not supported on this platform.",
        ));
    }
    let start = state.active_folder();
    let Some(picked) = project_folder::pick_folder_native(start.as_deref()) else {
        return Ok(None);
    };
    let (key, _stored) = project_registry::register_folder(state, &picked)?;
    project_select(state, &key)?;
    let row = projects_list(state)
        .into_iter()
        .find(|row| row.project_key == key);
    Ok(row)
}

/// Selects a remembered project folder, starting its `FrontendClient` and
/// stopping any previous project's client.
pub fn project_select(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    if state.active_project_key().as_deref() == Some(project_key) {
        return Ok(());
    }

    // Stop previous active client and console feed for clean switch.
    state.clear_active_client();
    state.console_service().reset();

    let (tx, rx) = mpsc::sync_channel::<()>(8);
    let notifier = Arc::new(ClientWakeNotifier { tx: tx.clone() });
    let client = FrontendClient::start(folder.clone(), notifier).map_err(|error| {
        CommandError::new(
            "frontend_client_unavailable",
            format!("Could not start workspace observation client: {error}"),
        )
    })?;
    let mut initial_snapshot = SupervisorSnapshot::unavailable();
    initial_snapshot.connection.status = ConnectionStatus::Connecting;
    let initial = Arc::new(initial_snapshot);
    let client_arc = Arc::new(Mutex::new(client));
    let snapshot_arc = Arc::new(Mutex::new(initial));
    let stop = Arc::new(Mutex::new(false));

    let client_for_thread = Arc::clone(&client_arc);
    let snapshot_for_thread = Arc::clone(&snapshot_arc);
    let stop_for_thread = Arc::clone(&stop);
    let sink = Arc::clone(state.sink());
    let key_owned = project_key.to_owned();
    let folder_for_thread = folder.clone();
    let runner_for_thread = Arc::clone(state.job_runner());
    let tracker_for_thread = Arc::clone(state.status_tracker_arc());

    let forwarder = thread::Builder::new()
        .name("desktop_snapshot_forwarder".into())
        .spawn(move || {
            let mut last_daemon_state: Option<(DaemonState, Option<String>)> = None;
            loop {
                if rx.recv().is_err() {
                    break;
                }
                while rx.try_recv().is_ok() {}
                if stop_for_thread.lock().map(|g| *g).unwrap_or(true) {
                    break;
                }
                let next_snapshot = client_for_thread
                    .lock()
                    .ok()
                    .and_then(|mut c| c.take_snapshot());
                if let Some(snapshot) = next_snapshot {
                    let revision = snapshot
                        .tasks
                        .iter()
                        .map(|task| task.detail_revision)
                        .max()
                        .unwrap_or(0);
                    if let Ok(mut slot) = snapshot_for_thread.lock() {
                        *slot = Arc::clone(&snapshot);
                    }
                    let next_status = derive_active_daemon_status(
                        &snapshot,
                        &folder_for_thread,
                        runner_for_thread.as_ref(),
                        tracker_for_thread.cached(&key_owned).as_ref(),
                    );
                    let status_changed = last_daemon_state.as_ref().is_none_or(|prev| {
                        prev.0 != next_status.daemon || prev.1 != next_status.code
                    });
                    last_daemon_state = Some((next_status.daemon, next_status.code.clone()));
                    let cache_changed =
                        tracker_for_thread.set_cached(key_owned.clone(), next_status);
                    if status_changed || cache_changed {
                        sink.emit(UiEvent::ProjectsChanged);
                    }
                    sink.emit(UiEvent::SnapshotChanged {
                        project_key: key_owned.clone(),
                        revision,
                    });
                }
            }
        })
        .map_err(|error| {
            CommandError::new(
                "frontend_worker_unavailable",
                format!("Could not start snapshot forwarder: {error}"),
            )
        })?;

    state.set_active_client(ActiveClient {
        project_key: project_key.to_owned(),
        client: client_arc,
        snapshot: snapshot_arc,
        stop,
        tx,
        forwarder: Some(forwarder),
    });
    state.sink().emit(UiEvent::ProjectsChanged);
    Ok(())
}

fn derive_active_daemon_status(
    snapshot: &SupervisorSnapshot,
    folder: &Path,
    runner: &dyn DaemonJobRunner,
    previous: Option<&CachedStatus>,
) -> CachedStatus {
    match snapshot.connection.status {
        ConnectionStatus::Connected => CachedStatus {
            daemon: DaemonState::Running,
            code: None,
            last_inspect: None,
        },
        ConnectionStatus::Connecting => previous.cloned().unwrap_or(CachedStatus {
            daemon: DaemonState::Starting,
            code: None,
            last_inspect: None,
        }),
        ConnectionStatus::Unavailable | ConnectionStatus::Disconnected => {
            if snapshot.connection.code.as_deref() == Some("daemon_not_running") {
                CachedStatus {
                    daemon: DaemonState::Stopped,
                    code: Some("daemon_not_running".to_owned()),
                    last_inspect: None,
                }
            } else {
                let code = snapshot.connection.code.clone();
                let now = Instant::now();
                let should_inspect = previous
                    .and_then(|prev| prev.last_inspect)
                    .is_none_or(|last| now.duration_since(last) >= INSPECT_COOLDOWN);
                if should_inspect {
                    let daemon = if runner.inspect(folder).as_deref() == Some("recoverable") {
                        DaemonState::Recoverable
                    } else {
                        DaemonState::Unreachable
                    };
                    CachedStatus {
                        daemon,
                        code,
                        last_inspect: Some(now),
                    }
                } else if let Some(prev) = previous {
                    CachedStatus {
                        daemon: prev.daemon,
                        code,
                        last_inspect: prev.last_inspect,
                    }
                } else {
                    CachedStatus {
                        daemon: DaemonState::Unreachable,
                        code,
                        last_inspect: None,
                    }
                }
            }
        }
    }
}

/// Removes a saved project folder from settings, stopping its client if active.
pub fn project_forget(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    if state.active_project_key().as_deref() == Some(project_key) {
        state.clear_active_client();
        state.console_service().reset();
    }
    project_registry::forget_folder(state, project_key)?;
    state.status_tracker().remove_cached(project_key);
    state.sink().emit(UiEvent::ProjectsChanged);
    Ok(())
}

/// Starts the daemon for `project_key` in the background. Fails with
/// `daemon_job_busy` if another start or stop is already running for it.
pub fn daemon_start(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    launch_daemon_job(
        state,
        project_key,
        DaemonCommand::Start,
        DaemonState::Starting,
    )
}

/// Stops the daemon for `project_key` in the background. Fails with
/// `daemon_job_busy` if another start or stop is already running for it.
pub fn daemon_stop(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    launch_daemon_job(
        state,
        project_key,
        DaemonCommand::Stop,
        DaemonState::Stopping,
    )
}

fn launch_daemon_job(
    state: &AppState,
    project_key: &str,
    command: DaemonCommand,
    transient_state: DaemonState,
) -> Result<(), CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    if !state
        .status_tracker()
        .try_begin_job(project_key, transient_state)
    {
        return Err(CommandError::new(
            "daemon_job_busy",
            "A daemon start or stop is already running for this project.",
        ));
    }
    state.sink().emit(UiEvent::ProjectsChanged);

    let key = project_key.to_owned();
    let runner = Arc::clone(state.job_runner());
    let tracker = Arc::clone(state.status_tracker_arc());
    let sink = Arc::clone(state.sink());
    let active_client = state.active_client_handle(&key);

    let spawned = thread::Builder::new()
        .name("desktop_daemon_job".into())
        .spawn(move || {
            let result = runner.run(command, &folder);
            let next_status = match (&command, &result) {
                (DaemonCommand::Start, DaemonControlResult::Done { .. }) => CachedStatus {
                    daemon: DaemonState::Running,
                    code: None,
                    last_inspect: None,
                },
                (DaemonCommand::Stop, DaemonControlResult::Done { .. }) => CachedStatus {
                    daemon: DaemonState::Stopped,
                    code: Some("daemon_not_running".to_owned()),
                    last_inspect: None,
                },
                (_, DaemonControlResult::Failed { code, .. }) => CachedStatus {
                    daemon: if code == "daemon_not_running" {
                        DaemonState::Stopped
                    } else {
                        DaemonState::Unreachable
                    },
                    code: Some(code.clone()),
                    last_inspect: None,
                },
                (DaemonCommand::Inspect, _) => CachedStatus::default(),
            };
            tracker.finish_job(&key);
            tracker.set_cached(key.clone(), next_status);
            if let Some(client) = active_client
                && let Ok(guard) = client.lock()
            {
                let _ = guard.submit(SupervisorAction::Refresh);
            }
            sink.emit(UiEvent::ProjectsChanged);
        });

    if let Err(error) = spawned {
        state.status_tracker().finish_job(project_key);
        state.sink().emit(UiEvent::ProjectsChanged);
        return Err(CommandError::new(
            "daemon_job_spawn_failed",
            format!("Could not start daemon control worker: {error}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::*;
    use crate::event_sink::RecordingEventSink;

    struct BlockingRunner {
        entered: Arc<Barrier>,
        release: Arc<Barrier>,
    }

    impl DaemonJobRunner for BlockingRunner {
        fn run(&self, _command: DaemonCommand, _project_root: &Path) -> DaemonControlResult {
            self.entered.wait();
            self.release.wait();
            DaemonControlResult::Done {
                status: "started".into(),
            }
        }
    }

    #[test]
    fn status_of_a_folder_without_a_daemon_is_stopped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = AppState::new(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
        );
        let project = temp.path().join("project_a");
        std::fs::create_dir_all(&project).expect("project dir");
        let (key, _) = project_registry::register_folder(&state, &project).expect("register");

        let rows = projects_list(&state);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].project_key, key);
        assert_eq!(rows[0].daemon, DaemonState::Stopped);
        assert_eq!(rows[0].code.as_deref(), Some("daemon_not_running"));
    }

    #[test]
    fn a_second_start_while_one_runs_is_busy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let runner = Arc::new(BlockingRunner {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        });
        let state = AppState::with_runners(
            temp.path().join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
            runner,
            Arc::new(crate::ask_registry::WorkerAskSpawner),
        );
        let project = temp.path().join("project_b");
        std::fs::create_dir_all(&project).expect("project dir");
        let (key, _) = project_registry::register_folder(&state, &project).expect("register");

        daemon_start(&state, &key).expect("first start");
        entered.wait();
        let err = daemon_start(&state, &key).expect_err("second start must be busy");
        assert_eq!(err.code, "daemon_job_busy");

        release.wait();
    }
}
