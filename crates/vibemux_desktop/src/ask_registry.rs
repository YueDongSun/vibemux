//! Read-only Ask management, consent gates, and safe link opening.
//!
//! Vendor reply text is stored only in memory for the current app session
//! (capped at 32 Asks per project) and is returned solely by `ask_reply`.
//! Events and status payloads never carry vendor content.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

use url::Url;
use uuid::Uuid;
use vibemux_client::{
    ask::{
        AskEnd, AskHandle, AskPhase, SetupOutcome, UNCONFIGURED, routes,
        worker::{spawn_ask, spawn_catalog, spawn_setup},
    },
    change_notifier::{ChangeNotifier, NoopNotifier},
};
use vibemux_harness::{AgentKind, dispatch::request::MAX_PROMPT_BYTES};

use crate::app_state::AppState;
use crate::command_error::CommandError;
use crate::project_registry;
use crate::ui_contract::{AskReply, AskStatus, AskTarget, AskTargets, UiEvent};

pub const MAX_ASKS_PER_PROJECT: usize = 32;

/// Launches one read-only Ask and discovers available targets for a folder.
pub trait AskSpawner: Send + Sync {
    fn spawn(
        &self,
        project_root: PathBuf,
        harness: AgentKind,
        prompt: String,
        notifier: Arc<dyn ChangeNotifier>,
    ) -> io::Result<AskHandle>;

    fn catalog(&self, project_root: &Path) -> Result<Vec<AgentKind>, String> {
        let rx = spawn_catalog(project_root.to_path_buf(), Arc::new(NoopNotifier));
        rx.recv()
            .unwrap_or_else(|_| Err("frontend_worker_stopped".to_owned()))
    }
}

/// Production Ask spawner backed by `vibemux_client::ask::worker`.
#[derive(Debug, Default)]
pub struct WorkerAskSpawner;

impl AskSpawner for WorkerAskSpawner {
    fn spawn(
        &self,
        project_root: PathBuf,
        harness: AgentKind,
        prompt: String,
        notifier: Arc<dyn ChangeNotifier>,
    ) -> io::Result<AskHandle> {
        spawn_ask(project_root, harness, prompt, notifier)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AskRecord {
    pub ask_id: String,
    pub project_key: String,
    pub harness: String,
    pub label: String,
    pub prompt_preview: String,
    pub phase: AskPhase,
    pub end: Option<AskEnd>,
    pub reply: String,
    pub truncated: bool,
}

impl AskRecord {
    fn running(&self) -> bool {
        !matches!(self.phase, AskPhase::Finished) && self.end.is_none()
    }

    fn status(&self) -> AskStatus {
        let (end, end_code) = match &self.end {
            None => (None, None),
            Some(AskEnd::Completed) => (Some("completed".to_owned()), None),
            Some(AskEnd::Unverified) => (Some("unverified".to_owned()), None),
            Some(AskEnd::Cancelled) => (Some("cancelled".to_owned()), None),
            Some(AskEnd::Failed(code)) => (Some("failed".to_owned()), Some(code.clone())),
        };
        AskStatus {
            ask_id: self.ask_id.clone(),
            project_key: self.project_key.clone(),
            harness: self.harness.clone(),
            phase: phase_label(self.phase).to_owned(),
            end,
            end_code,
            truncated: self.truncated,
        }
    }
}

fn phase_label(phase: AskPhase) -> &'static str {
    match phase {
        AskPhase::Submitting => "submitting",
        AskPhase::Running => "running",
        AskPhase::Cancelling => "cancelling",
        AskPhase::Finished => "finished",
    }
}

struct AskEntry {
    record: AskRecord,
    cancel: Option<Arc<AtomicBool>>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct AskRegistry {
    by_project: Mutex<HashMap<String, Vec<String>>>,
    entries: Mutex<HashMap<String, AskEntry>>,
}

impl AskRegistry {
    pub(crate) fn session_entries_for(&self, project_key: &str) -> Vec<(String, String, String)> {
        let Ok(by_project) = self.by_project.lock() else {
            return Vec::new();
        };
        let Ok(entries) = self.entries.lock() else {
            return Vec::new();
        };
        let Some(ids) = by_project.get(project_key) else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| entries.get(id))
            .map(|entry| {
                (
                    entry.record.ask_id.clone(),
                    entry.record.prompt_preview.clone(),
                    entry.record.label.clone(),
                )
            })
            .collect()
    }

    fn has_running(&self, project_key: &str) -> bool {
        let Ok(by_project) = self.by_project.lock() else {
            return false;
        };
        let Ok(entries) = self.entries.lock() else {
            return false;
        };
        by_project.get(project_key).is_some_and(|ids| {
            ids.iter()
                .filter_map(|id| entries.get(id))
                .any(|entry| entry.record.running())
        })
    }

    fn insert(&self, record: AskRecord, cancel: Arc<AtomicBool>) {
        let ask_id = record.ask_id.clone();
        let project_key = record.project_key.clone();
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(
                ask_id.clone(),
                AskEntry {
                    record,
                    cancel: Some(cancel),
                    worker: None,
                },
            );
        }
        if let Ok(mut by_project) = self.by_project.lock() {
            let ids = by_project.entry(project_key).or_default();
            ids.push(ask_id);
            if ids.len() > MAX_ASKS_PER_PROJECT
                && let Ok(mut entries) = self.entries.lock()
            {
                while ids.len() > MAX_ASKS_PER_PROJECT {
                    if let Some(pos) = ids
                        .iter()
                        .position(|id| entries.get(id).is_some_and(|entry| !entry.record.running()))
                    {
                        let evicted = ids.remove(pos);
                        entries.remove(&evicted);
                    } else {
                        break;
                    }
                }
            }
        }
    }

    fn attach_worker(&self, ask_id: &str, worker: JoinHandle<()>) {
        if let Ok(mut entries) = self.entries.lock()
            && let Some(entry) = entries.get_mut(ask_id)
        {
            entry.worker = Some(worker);
        }
    }

    fn update_record(
        &self,
        ask_id: &str,
        phase: AskPhase,
        reply: String,
        truncated: bool,
        end: Option<AskEnd>,
    ) {
        if let Ok(mut entries) = self.entries.lock()
            && let Some(entry) = entries.get_mut(ask_id)
        {
            entry.record.phase = phase;
            entry.record.reply = reply;
            entry.record.truncated = truncated;
            if let Some(end) = end {
                entry.record.end = Some(end);
                entry.cancel = None;
            }
        }
    }

    fn cancel(&self, ask_id: &str) -> Result<(), CommandError> {
        let Ok(entries) = self.entries.lock() else {
            return Err(CommandError::new(
                "ask_state_unavailable",
                "Ask registry is unavailable.",
            ));
        };
        let entry = entries
            .get(ask_id)
            .ok_or_else(|| CommandError::new("ask_not_found", "Ask was not found."))?;
        if let Some(cancel) = entry.cancel.as_ref() {
            cancel.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn status(&self, ask_id: &str) -> Result<AskStatus, CommandError> {
        let Ok(entries) = self.entries.lock() else {
            return Err(CommandError::new(
                "ask_state_unavailable",
                "Ask registry is unavailable.",
            ));
        };
        entries
            .get(ask_id)
            .map(|entry| entry.record.status())
            .ok_or_else(|| CommandError::new("ask_not_found", "Ask was not found."))
    }

    fn reply(&self, ask_id: &str) -> Result<AskReply, CommandError> {
        let Ok(entries) = self.entries.lock() else {
            return Err(CommandError::new(
                "ask_state_unavailable",
                "Ask registry is unavailable.",
            ));
        };
        entries
            .get(ask_id)
            .map(|entry| AskReply {
                reply: entry.record.reply.clone(),
                truncated: entry.record.truncated,
            })
            .ok_or_else(|| CommandError::new("ask_not_found", "Ask was not found."))
    }

    pub(crate) fn shutdown(&self) {
        let workers: Vec<JoinHandle<()>> = {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            let mut handles = Vec::new();
            for entry in entries.values_mut() {
                if let Some(cancel) = entry.cancel.take() {
                    cancel.store(true, Ordering::Release);
                }
                if let Some(worker) = entry.worker.take() {
                    handles.push(worker);
                }
            }
            handles
        };
        for worker in workers {
            let _ = worker.join();
        }
    }
}

impl Drop for AskRegistry {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_harness(name: &str) -> Option<AgentKind> {
    let trimmed = name.trim();
    AgentKind::all().into_iter().find(|kind| {
        kind.command_name().eq_ignore_ascii_case(trimmed)
            || kind.display_name().eq_ignore_ascii_case(trimmed)
    })
}

fn is_ask_executable(kind: AgentKind) -> bool {
    matches!(kind, AgentKind::Claude | AgentKind::Codex)
}

fn prompt_preview(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or("").trim();
    let mut preview: String = first_line.chars().take(60).collect();
    if first_line.chars().count() > 60 {
        preview.push('…');
    }
    if preview.is_empty() {
        "Ask".to_owned()
    } else {
        preview
    }
}

/// Lists Ask targets (Claude Code and Codex plus probe-only harnesses) for
/// `project_key`, with reasons when unavailable.
pub fn ask_targets(state: &AppState, project_key: &str) -> Result<AskTargets, CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    match state.ask_spawner().catalog(&folder) {
        Ok(ready) => {
            let mut targets = Vec::new();
            for kind in [AgentKind::Claude, AgentKind::Codex] {
                let available = ready.contains(&kind);
                let reason = (!available).then(|| {
                    format!(
                        "No enabled {} route in .vibemux/harness_dispatch.json.",
                        kind.display_name()
                    )
                });
                targets.push(AskTarget {
                    harness: kind.command_name().to_owned(),
                    label: kind.display_name().to_owned(),
                    available,
                    reason,
                });
            }
            for kind in [AgentKind::OpenCode, AgentKind::Copilot, AgentKind::Grok] {
                targets.push(AskTarget {
                    harness: kind.command_name().to_owned(),
                    label: kind.display_name().to_owned(),
                    available: false,
                    reason: Some("Probe-only in Ask; ACP routes stay probe-only.".to_owned()),
                });
            }
            let setup_offered = ready.is_empty() && !routes::config_path(&folder).exists();
            Ok(AskTargets {
                targets,
                setup_offered,
                code: None,
            })
        }
        Err(code) => {
            let setup_offered = code == UNCONFIGURED;
            let targets = [
                AgentKind::Claude,
                AgentKind::Codex,
                AgentKind::OpenCode,
                AgentKind::Copilot,
                AgentKind::Grok,
            ]
            .into_iter()
            .map(|kind| AskTarget {
                harness: kind.command_name().to_owned(),
                label: kind.display_name().to_owned(),
                available: false,
                reason: Some(unavailable_target_reason(&code, kind)),
            })
            .collect();
            Ok(AskTargets {
                targets,
                setup_offered,
                code: Some(code),
            })
        }
    }
}

fn unavailable_target_reason(code: &str, kind: AgentKind) -> String {
    if !is_ask_executable(kind) {
        return "Probe-only in Ask; ACP routes stay probe-only.".to_owned();
    }
    match code {
        UNCONFIGURED => "Ask is not set up in this folder yet.".to_owned(),
        "daemon_not_running" => "Start VibeMux for this folder first.".to_owned(),
        "control_unsupported_version" => {
            "This daemon is too old for Ask (needs Control v5).".to_owned()
        }
        other => format!("Unavailable ({other})."),
    }
}

/// Writes default read-only routes for Claude Code and Codex in `project_key`.
pub fn ask_setup(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    let receiver = spawn_setup(folder, Arc::new(NoopNotifier));
    let outcome = receiver.recv().map_err(|_| {
        CommandError::new("ask_setup_failed", "The setup worker stopped unexpectedly.")
    })?;
    match outcome {
        SetupOutcome::Done { .. } => {
            state.sink().emit(UiEvent::ProjectsChanged);
            Ok(())
        }
        SetupOutcome::Failed(message) => Err(CommandError::new("ask_setup_failed", message)),
    }
}

/// Records once-per-folder confirmation for paid Ask inference.
pub fn ask_confirm(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    project_registry::confirm_ask(state, &folder)?;
    state.sink().emit(UiEvent::ProjectsChanged);
    Ok(())
}

/// Starts one read-only Ask turn for `project_key` and returns its `ask_id`.
pub fn ask_submit(
    state: &AppState,
    project_key: &str,
    harness: &str,
    prompt: &str,
) -> Result<String, CommandError> {
    let folder = project_registry::resolve_folder(state, project_key)?;
    let kind = parse_harness(harness)
        .filter(|kind| is_ask_executable(*kind))
        .ok_or_else(|| {
            CommandError::new(
                "invalid_harness",
                format!("Unsupported Ask harness: {harness}"),
            )
        })?;
    if prompt.trim().is_empty() {
        return Err(CommandError::new(
            "invalid_prompt",
            "Enter a message before sending.",
        ));
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(CommandError::new(
            "prompt_too_large",
            format!("Prompt exceeds the {} KiB limit.", MAX_PROMPT_BYTES / 1024),
        ));
    }
    if !project_registry::is_ask_confirmed(state, &folder) {
        return Err(CommandError::new(
            "ask_consent_required",
            "Confirm paid inference for this folder before sending.",
        ));
    }
    if state.ask_registry().has_running(project_key) {
        return Err(CommandError::new(
            "ask_busy",
            "Another Ask is already running in this project.",
        ));
    }

    let available = state.ask_spawner().catalog(&folder).map_err(|code| {
        CommandError::new(&code, format!("Ask targets are unavailable ({code})."))
    })?;
    if !available.contains(&kind) {
        return Err(CommandError::new(
            "harness_not_available",
            format!(
                "{} is not enabled for Ask in this folder.",
                kind.display_name()
            ),
        ));
    }

    let ask_id = Uuid::new_v4().to_string();
    let handle = state
        .ask_spawner()
        .spawn(folder, kind, prompt.to_owned(), Arc::new(NoopNotifier))
        .map_err(|error| {
            CommandError::new(
                "ask_spawn_failed",
                format!("Could not start Ask worker: {error}"),
            )
        })?;
    let cancel_flag = handle.cancel_flag();
    let updates = handle.updates;

    let record = AskRecord {
        ask_id: ask_id.clone(),
        project_key: project_key.to_owned(),
        harness: kind.command_name().to_owned(),
        label: kind.display_name().to_owned(),
        prompt_preview: prompt_preview(prompt),
        phase: AskPhase::Submitting,
        end: None,
        reply: String::new(),
        truncated: false,
    };

    state.ask_registry().insert(record, cancel_flag);
    state.sink().emit(UiEvent::AskChanged {
        ask_id: ask_id.clone(),
        phase: "submitting".to_owned(),
    });

    let registry = Arc::clone(state.ask_registry_arc());
    let sink = Arc::clone(state.sink());
    let ask_id_for_thread = ask_id.clone();

    if let Ok(worker) = thread::Builder::new()
        .name("desktop_ask_forwarder".into())
        .spawn(move || {
            let mut finished = false;
            while let Ok(update) = updates.recv() {
                let phase = phase_label(update.phase).to_owned();
                let is_end = update.end.is_some();
                registry.update_record(
                    &ask_id_for_thread,
                    update.phase,
                    update.reply,
                    update.truncated,
                    update.end,
                );
                sink.emit(UiEvent::AskChanged {
                    ask_id: ask_id_for_thread.clone(),
                    phase,
                });
                if is_end {
                    finished = true;
                    break;
                }
            }
            if !finished {
                registry.update_record(
                    &ask_id_for_thread,
                    AskPhase::Finished,
                    String::new(),
                    false,
                    Some(AskEnd::Failed("ask_worker_stopped".to_owned())),
                );
                sink.emit(UiEvent::AskChanged {
                    ask_id: ask_id_for_thread,
                    phase: "finished".to_owned(),
                });
            }
        })
    {
        state.ask_registry().attach_worker(&ask_id, worker);
    }

    Ok(ask_id)
}

/// Cancels a running Ask.
pub fn ask_cancel(state: &AppState, ask_id: &str) -> Result<(), CommandError> {
    validate_uuid(ask_id)?;
    state.ask_registry().cancel(ask_id)
}

/// Returns the content-free status of an Ask.
pub fn ask_status(state: &AppState, ask_id: &str) -> Result<AskStatus, CommandError> {
    validate_uuid(ask_id)?;
    state.ask_registry().status(ask_id)
}

/// Returns the reply text of an Ask (the only phase-1 command carrying vendor content).
pub fn ask_reply(state: &AppState, ask_id: &str) -> Result<AskReply, CommandError> {
    validate_uuid(ask_id)?;
    state.ask_registry().reply(ask_id)
}

/// Opens an `https://` URL in the default browser. Any other scheme is refused.
pub fn open_link(url: &str) -> Result<(), CommandError> {
    open_link_with(url, |target| {
        open::that_detached(target).map_err(|error| error.to_string())
    })
}

pub(crate) fn open_link_with(
    url: &str,
    opener: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), CommandError> {
    let parsed = Url::parse(url).map_err(|_| {
        CommandError::new("link_scheme_refused", "Only https:// links can be opened.")
    })?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(CommandError::new(
            "link_scheme_refused",
            "Only https:// links can be opened.",
        ));
    }
    opener(parsed.as_str()).map_err(|error| {
        CommandError::new("link_open_failed", format!("Could not open link: {error}"))
    })
}

fn validate_uuid(raw: &str) -> Result<(), CommandError> {
    Uuid::parse_str(raw)
        .map(|_| ())
        .map_err(|_| CommandError::new("invalid_identifier", "Identifier must be a valid UUID."))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use vibemux_client::ask::AskUpdate;

    use super::*;
    use crate::event_sink::RecordingEventSink;
    use crate::project_status::CliJobRunner;

    struct ScriptedAskSpawner {
        keep_open: bool,
        reply: String,
    }

    impl AskSpawner for ScriptedAskSpawner {
        fn catalog(&self, _project_root: &Path) -> Result<Vec<AgentKind>, String> {
            Ok(vec![AgentKind::Claude, AgentKind::Codex])
        }

        fn spawn(
            &self,
            _project_root: PathBuf,
            _harness: AgentKind,
            _prompt: String,
            _notifier: Arc<dyn ChangeNotifier>,
        ) -> io::Result<AskHandle> {
            let (tx, rx) = mpsc::sync_channel(8);
            let cancel = Arc::new(AtomicBool::new(false));
            if self.keep_open {
                let flag = Arc::clone(&cancel);
                thread::spawn(move || {
                    let _ = tx.send(AskUpdate {
                        request_id: Uuid::new_v4(),
                        phase: AskPhase::Running,
                        reply: String::new(),
                        truncated: false,
                        end: None,
                    });
                    while !flag.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(10));
                    }
                    let _ = tx.send(AskUpdate {
                        request_id: Uuid::new_v4(),
                        phase: AskPhase::Finished,
                        reply: String::new(),
                        truncated: false,
                        end: Some(AskEnd::Cancelled),
                    });
                });
            } else {
                let _ = tx.send(AskUpdate {
                    request_id: Uuid::new_v4(),
                    phase: AskPhase::Finished,
                    reply: self.reply.clone(),
                    truncated: false,
                    end: Some(AskEnd::Completed),
                });
            }
            Ok(AskHandle::new(rx, cancel))
        }
    }

    fn test_state(
        temp: &Path,
        spawner: Arc<dyn AskSpawner>,
    ) -> (AppState, Arc<RecordingEventSink>, String) {
        let sink = Arc::new(RecordingEventSink::default());
        let state = AppState::with_runners(
            temp.join("desktop_settings.json"),
            sink.clone(),
            Arc::new(CliJobRunner),
            spawner,
        );
        let project = temp.join("project");
        std::fs::create_dir_all(&project).expect("project dir");
        let (key, _) = project_registry::register_folder(&state, &project).expect("register");
        (state, sink, key)
    }

    #[test]
    fn submit_without_consent_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (state, _, key) = test_state(
            temp.path(),
            Arc::new(ScriptedAskSpawner {
                keep_open: false,
                reply: "ok".into(),
            }),
        );
        let err = ask_submit(&state, &key, "claude", "hello").expect_err("consent required");
        assert_eq!(err.code, "ask_consent_required");
    }

    #[test]
    fn a_second_ask_in_the_same_project_is_busy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (state, _, key) = test_state(
            temp.path(),
            Arc::new(ScriptedAskSpawner {
                keep_open: true,
                reply: String::new(),
            }),
        );
        ask_confirm(&state, &key).expect("confirm");
        let ask_id = ask_submit(&state, &key, "claude", "first").expect("first ask");
        let err = ask_submit(&state, &key, "codex", "second").expect_err("busy");
        assert_eq!(err.code, "ask_busy");
        ask_cancel(&state, &ask_id).expect("cancel");
    }

    #[test]
    fn an_unknown_harness_is_refused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (state, _, key) = test_state(
            temp.path(),
            Arc::new(ScriptedAskSpawner {
                keep_open: false,
                reply: String::new(),
            }),
        );
        ask_confirm(&state, &key).expect("confirm");
        let err = ask_submit(&state, &key, "unknown_agent", "hi").expect_err("invalid harness");
        assert_eq!(err.code, "invalid_harness");
    }

    #[test]
    fn status_and_events_carry_no_reply_text() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (state, sink, key) = test_state(
            temp.path(),
            Arc::new(ScriptedAskSpawner {
                keep_open: false,
                reply: "SECRET_REPLY".into(),
            }),
        );
        ask_confirm(&state, &key).expect("confirm");
        let ask_id = ask_submit(&state, &key, "claude", "hello").expect("submit");

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = ask_status(&state, &ask_id).expect("status");
            if status.phase == "finished" {
                let status_json = serde_json::to_string(&status).expect("json");
                assert!(!status_json.contains("SECRET_REPLY"));
                break;
            }
            assert!(Instant::now() < deadline, "ask did not finish");
            thread::sleep(Duration::from_millis(10));
        }

        let events_json = serde_json::to_string(&sink.events()).expect("events json");
        assert!(!events_json.contains("SECRET_REPLY"));

        let reply = ask_reply(&state, &ask_id).expect("reply");
        assert_eq!(reply.reply, "SECRET_REPLY");
    }

    #[test]
    fn open_link_refuses_other_schemes() {
        for bad in [
            "http://example.com",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "not a url",
        ] {
            let mut called = false;
            let err = open_link_with(bad, |_| {
                called = true;
                Ok(())
            })
            .expect_err("bad scheme must fail");
            assert_eq!(err.code, "link_scheme_refused", "url: {bad}");
            assert!(!called, "opener must not be called for {bad}");
        }

        let mut opened = None;
        open_link_with("https://example.com/docs", |url| {
            opened = Some(url.to_owned());
            Ok(())
        })
        .expect("https allowed");
        assert_eq!(opened.as_deref(), Some("https://example.com/docs"));
    }
}
