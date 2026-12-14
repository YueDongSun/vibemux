//! The state the Tauri app owns: the settings file, project status tracker,
//! active project client, Ask registry, Console service, and event sink.
//!
//! The daemon credentials never live here. They stay inside
//! `vibemux_client`, which talks to the daemon over the local control
//! channel; the webview only sees the command results.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use vibemux_client::supervisor_client::FrontendClient;
use vibemux_client::supervisor_model::SupervisorSnapshot;

use crate::ask_registry::{AskRegistry, AskSpawner, WorkerAskSpawner};
use crate::console_service::{Clock, ConsoleService, SystemClock};
use crate::desktop_settings::{DesktopSettings, SettingsPatch, load_settings_at, save_settings_at};
use crate::event_sink::EventSink;
use crate::project_registry::project_key_for;
use crate::project_status::{ActiveClient, CliJobRunner, DaemonJobRunner, StatusTracker};

pub struct AppState {
    settings_path: PathBuf,
    settings: RwLock<DesktopSettings>,
    sink: Arc<dyn EventSink>,
    job_runner: Arc<dyn DaemonJobRunner>,
    ask_spawner: Arc<dyn AskSpawner>,
    status_tracker: Arc<StatusTracker>,
    active_client: Mutex<Option<ActiveClient>>,
    ask_registry: Arc<AskRegistry>,
    console_service: Arc<ConsoleService>,
}

impl AppState {
    #[must_use]
    pub fn new(settings_path: PathBuf, sink: Arc<dyn EventSink>) -> Self {
        Self::with_runners(
            settings_path,
            sink,
            Arc::new(CliJobRunner),
            Arc::new(WorkerAskSpawner),
        )
    }

    #[must_use]
    pub fn with_runners(
        settings_path: PathBuf,
        sink: Arc<dyn EventSink>,
        job_runner: Arc<dyn DaemonJobRunner>,
        ask_spawner: Arc<dyn AskSpawner>,
    ) -> Self {
        Self::with_clock(
            settings_path,
            sink,
            job_runner,
            ask_spawner,
            Arc::new(SystemClock),
        )
    }

    pub(crate) fn with_clock(
        settings_path: PathBuf,
        sink: Arc<dyn EventSink>,
        job_runner: Arc<dyn DaemonJobRunner>,
        ask_spawner: Arc<dyn AskSpawner>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let settings = load_settings_at(&settings_path);
        Self {
            settings_path,
            settings: RwLock::new(settings),
            sink,
            job_runner,
            ask_spawner,
            status_tracker: Arc::new(StatusTracker::new()),
            active_client: Mutex::new(None),
            ask_registry: Arc::new(AskRegistry::default()),
            console_service: Arc::new(ConsoleService::new(clock)),
        }
    }

    /// Starts the background status poll and console idle-reaper workers.
    pub fn start_background_workers(self: &Arc<Self>) {
        self.status_tracker.start_worker(self);
        self.console_service.start_reaper(self);
    }

    /// The current settings.
    #[must_use]
    pub fn settings(&self) -> DesktopSettings {
        self.settings
            .read()
            .map(|settings| settings.clone())
            .unwrap_or_default()
    }

    /// Where the settings file lives.
    #[must_use]
    pub fn settings_path(&self) -> &Path {
        &self.settings_path
    }

    /// Applies a patch and writes the file. The write lock is held across
    /// the whole transaction so overlapping calls serialize.
    pub fn apply_settings(&self, patch: &SettingsPatch) -> io::Result<()> {
        self.update_settings(|settings| settings.apply(patch))
    }

    /// Atomically updates and persists `DesktopSettings`.
    pub(crate) fn update_settings(
        &self,
        mutate: impl FnOnce(&mut DesktopSettings),
    ) -> io::Result<()> {
        let mut settings = self
            .settings
            .write()
            .map_err(|_| io::Error::other("the settings lock is poisoned"))?;
        let mut updated = settings.clone();
        mutate(&mut updated);
        let updated = updated.bounded();
        save_settings_at(&self.settings_path, &updated)?;
        *settings = updated;
        Ok(())
    }

    /// The sink the services emit their events to.
    #[must_use]
    pub fn sink(&self) -> &Arc<dyn EventSink> {
        &self.sink
    }

    #[must_use]
    pub fn job_runner(&self) -> &Arc<dyn DaemonJobRunner> {
        &self.job_runner
    }

    #[must_use]
    pub fn ask_spawner(&self) -> &Arc<dyn AskSpawner> {
        &self.ask_spawner
    }

    pub(crate) fn status_tracker(&self) -> &StatusTracker {
        &self.status_tracker
    }

    pub(crate) fn status_tracker_arc(&self) -> &Arc<StatusTracker> {
        &self.status_tracker
    }

    pub(crate) fn ask_registry(&self) -> &AskRegistry {
        &self.ask_registry
    }

    pub(crate) fn ask_registry_arc(&self) -> &Arc<AskRegistry> {
        &self.ask_registry
    }

    pub(crate) fn console_service(&self) -> &ConsoleService {
        &self.console_service
    }

    pub(crate) fn console_service_arc(&self) -> &Arc<ConsoleService> {
        &self.console_service
    }

    #[must_use]
    pub fn active_project_key(&self) -> Option<String> {
        self.active_client
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.project_key.clone()))
    }

    #[must_use]
    pub fn active_folder(&self) -> Option<PathBuf> {
        let active_key = self.active_project_key()?;
        self.settings()
            .project_folders
            .into_iter()
            .find(|folder| project_key_for(folder) == active_key)
    }

    #[must_use]
    pub fn active_snapshot_if(&self, project_key: &str) -> Option<Arc<SupervisorSnapshot>> {
        let slot = self.active_client.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .filter(|active| active.project_key == project_key)
                .map(|active| Arc::clone(&active.snapshot))
        })?;
        slot.lock().ok().map(|guard| Arc::clone(&guard))
    }

    pub(crate) fn active_client_handle(
        &self,
        project_key: &str,
    ) -> Option<Arc<Mutex<FrontendClient>>> {
        self.active_client.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .filter(|active| active.project_key == project_key)
                .map(|active| Arc::clone(&active.client))
        })
    }

    pub(crate) fn set_active_client(&self, next: ActiveClient) {
        let old = if let Ok(mut guard) = self.active_client.lock() {
            guard.replace(next)
        } else {
            None
        };
        drop(old);
        self.status_tracker.notify_poll();
    }

    pub(crate) fn clear_active_client(&self) {
        let old = if let Ok(mut guard) = self.active_client.lock() {
            guard.take()
        } else {
            None
        };
        drop(old);
        self.status_tracker.notify_poll();
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.console_service.shutdown();
        self.ask_registry.shutdown();
        self.status_tracker.stop_worker();
        self.clear_active_client();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_settings::{Appearance, Density};
    use crate::event_sink::RecordingEventSink;

    #[test]
    fn the_settings_file_is_read_at_construction() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("desktop_settings.json");
        let settings = DesktopSettings {
            appearance: Appearance::Dark,
            density: Density::Compact,
            ..DesktopSettings::default()
        };
        save_settings_at(&path, &settings).expect("saved");

        let state = AppState::new(path, Arc::new(RecordingEventSink::default()));
        assert_eq!(state.settings().appearance, Appearance::Dark);
        assert_eq!(state.settings().density, Density::Compact);
    }

    #[test]
    fn a_patch_is_written_to_the_file() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("desktop_settings.json");
        let state = AppState::new(path.clone(), Arc::new(RecordingEventSink::default()));
        let patch = SettingsPatch {
            appearance: Some(Appearance::Dark),
            ..SettingsPatch::default()
        };
        state.apply_settings(&patch).expect("applied");
        assert_eq!(state.settings().appearance, Appearance::Dark);
        let stored = load_settings_at(&path);
        assert_eq!(stored.appearance, Appearance::Dark);
    }

    #[test]
    fn overlapping_patches_are_both_applied() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("desktop_settings.json");
        let state = Arc::new(AppState::new(
            path.clone(),
            Arc::new(RecordingEventSink::default()),
        ));

        let appearance_state = Arc::clone(&state);
        let appearance = std::thread::spawn(move || {
            appearance_state.apply_settings(&SettingsPatch {
                appearance: Some(Appearance::Dark),
                ..SettingsPatch::default()
            })
        });
        let density_state = Arc::clone(&state);
        let density = std::thread::spawn(move || {
            density_state.apply_settings(&SettingsPatch {
                density: Some(Density::Compact),
                ..SettingsPatch::default()
            })
        });
        appearance.join().expect("thread").expect("applied");
        density.join().expect("thread").expect("applied");

        let stored = load_settings_at(&path);
        assert_eq!(stored.appearance, Appearance::Dark);
        assert_eq!(stored.density, Density::Compact);
    }

    #[test]
    fn independent_instances_save_complete_snapshots_without_staging_collisions() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("desktop_settings.json");
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let states = [
            AppState::new(path.clone(), Arc::new(RecordingEventSink::default())),
            AppState::new(path.clone(), Arc::new(RecordingEventSink::default())),
        ];
        let handles: Vec<_> = states
            .into_iter()
            .enumerate()
            .map(|(index, state)| {
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let patch = SettingsPatch {
                        appearance: Some(if index == 0 {
                            Appearance::Dark
                        } else {
                            Appearance::Light
                        }),
                        density: Some(if index == 0 {
                            Density::Compact
                        } else {
                            Density::Comfortable
                        }),
                        ..SettingsPatch::default()
                    };
                    let mut outcomes = Vec::new();
                    for _ in 0..32 {
                        barrier.wait();
                        outcomes.push(state.apply_settings(&patch));
                    }
                    for result in outcomes {
                        result.expect("independent settings save");
                    }
                    state.settings()
                })
            })
            .collect();
        let snapshots: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("writer"))
            .collect();
        let bytes = std::fs::read(&path).expect("settings file");
        let stored: DesktopSettings = serde_json::from_slice(&bytes).expect("complete JSON");
        assert!(snapshots.contains(&stored));
        assert_eq!(
            std::fs::read_dir(directory.path())
                .expect("entries")
                .count(),
            1
        );
    }
}
