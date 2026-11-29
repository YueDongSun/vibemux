//! Read-only projection from the daemon control pipe for the local web API.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::sync::{RwLock, Semaphore, watch};
use uuid::Uuid;
use vibemux_types::{TaskId, frontend::FrontendTasksQuery};
use vibemuxd::{
    control::{ControlClient, DaemonHealth},
    process::DaemonPaths,
};

use crate::content_label::{media_type_label, timestamp_label, web_label};

pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const MAX_BRIDGE_TASKS: usize = 256;
pub const MAX_TASK_TITLE_CHARS: usize = 160;
const MAX_CONTROL_PAGE: u32 = 32;
const REFRESH_DEADLINE: Duration = Duration::from_secs(30);
const MAX_CONCURRENT_DETAIL_READS: usize = 8;
const MAX_BACKOFF_FLOOR: Duration = Duration::from_secs(30);

/// Exponential backoff delay for consecutive offline polls, capped cleanly.
pub(crate) fn backoff_delay(base: Duration, consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return base;
    }
    let shift = (consecutive_failures - 1).min(4);
    let cap = base.saturating_mul(4).max(MAX_BACKOFF_FLOOR);
    base.saturating_mul(1u32 << shift).min(cap)
}

pub type SnapshotState = Arc<RwLock<BridgeSnapshot>>;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BridgeSnapshot {
    pub generation: Option<String>,
    pub observed_at: Option<String>,
    pub stale: bool,
    pub project_id: Option<String>,
    pub daemon: Option<BridgeHealth>,
    pub dsh_status: Option<BridgeDshStatus>,
    pub tasks: Vec<BridgeTask>,
    pub truncated: bool,
    /// Events and artifacts of each task in `tasks`, keyed by task id. Only
    /// the task detail route serves them.
    #[serde(default)]
    pub activity: BTreeMap<String, BridgeTaskActivity>,
}

impl Default for BridgeSnapshot {
    fn default() -> Self {
        Self {
            generation: None,
            observed_at: None,
            stale: true,
            project_id: None,
            daemon: None,
            dsh_status: None,
            tasks: Vec::new(),
            truncated: false,
            activity: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BridgeHealth {
    pub healthy: bool,
    pub store_schema_version: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BridgeDshStatus {
    pub phase: String,
    pub provider: String,
    pub model: String,
    pub turns_started: u64,
    pub completed_turns: u64,
    pub failed_turns: u64,
    pub cancelled_turns: u64,
    pub unverified_turns: u64,
    pub records: u64,
    pub transport_open: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BridgeTask {
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub kind: String,
    pub state: String,
    pub latest_sequence: u64,
    pub runs: Vec<BridgeRun>,
    pub dispatch: Option<BridgeLinkedStatus>,
    pub workflow: Option<BridgeLinkedStatus>,
}

/// A task's latest events and artifacts, without digests or worktree data.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BridgeTaskActivity {
    pub events: Vec<BridgeEvent>,
    pub artifacts: Vec<BridgeArtifact>,
    /// Whether the daemon cut the runs, events, or artifacts of the task.
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BridgeEvent {
    pub sequence: u64,
    pub event_type: String,
    pub at: String,
    pub run_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BridgeArtifact {
    pub artifact_id: String,
    pub run_id: String,
    pub media_type: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BridgeLinkedStatus {
    pub id: String,
    pub state: String,
    pub sequence: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrackedTaskLinks {
    pub task_id: String,
    pub dispatch_id: Option<String>,
    pub workflow_id: Option<String>,
}

/// Validate and canonicalize web-local resource links before any listener is opened.
pub fn normalize_task_links(
    mut task_links: Vec<TrackedTaskLinks>,
) -> Result<Vec<TrackedTaskLinks>, BridgeError> {
    if task_links.len() > 32 {
        return Err(BridgeError::InvalidLinks);
    }
    let mut task_ids = std::collections::HashSet::new();
    for link in &mut task_links {
        link.task_id = link
            .task_id
            .parse::<TaskId>()
            .map_err(|_| BridgeError::InvalidLinks)?
            .to_string();
        if !task_ids.insert(link.task_id.clone()) {
            return Err(BridgeError::InvalidLinks);
        }
        for value in [&mut link.dispatch_id, &mut link.workflow_id]
            .into_iter()
            .flatten()
        {
            *value = value
                .parse::<Uuid>()
                .map_err(|_| BridgeError::InvalidLinks)?
                .to_string();
        }
    }
    Ok(task_links)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BridgeRun {
    pub run_id: String,
    pub harness: String,
    pub role: String,
    pub state: String,
    pub latest_sequence: u64,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum BridgeError {
    #[error("daemon is unavailable")]
    DaemonUnavailable,
    #[error("control request failed")]
    ControlUnavailable,
    #[error("control refresh exceeded its deadline")]
    Deadline,
    #[error("control response exceeded the bridge bound")]
    Capacity,
    #[error("daemon generation changed during the snapshot")]
    GenerationChanged,
    #[error("tracked task links are invalid")]
    InvalidLinks,
}

impl BridgeError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::DaemonUnavailable => "daemon_unavailable",
            Self::ControlUnavailable => "control_unavailable",
            Self::Deadline => "bridge_deadline_exceeded",
            Self::Capacity => "bridge_capacity_exceeded",
            Self::GenerationChanged => "daemon_generation_changed",
            Self::InvalidLinks => "tracked_task_links_invalid",
        }
    }
}

#[derive(Clone)]
struct CachedBridgeTask {
    latest_sequence: u64,
    detail_revision: u64,
    task: BridgeTask,
    activity: BridgeTaskActivity,
}

pub struct BridgePoller {
    paths: DaemonPaths,
    poll_interval: Duration,
    last_client: Option<ControlClient>,
    cached_session: Option<(ControlClient, String)>,
    cached_generation: Option<String>,
    cached_project_id: Option<String>,
    cached_tasks: BTreeMap<String, CachedBridgeTask>,
    task_links: Vec<TrackedTaskLinks>,
}

impl BridgePoller {
    #[must_use]
    pub fn new(paths: DaemonPaths, poll_interval: Duration) -> Self {
        Self {
            paths,
            poll_interval: if poll_interval.is_zero() {
                DEFAULT_POLL_INTERVAL
            } else {
                poll_interval
            },
            last_client: None,
            cached_session: None,
            cached_generation: None,
            cached_project_id: None,
            cached_tasks: BTreeMap::new(),
            task_links: Vec::new(),
        }
    }

    pub fn with_task_links(
        mut self,
        task_links: Vec<TrackedTaskLinks>,
    ) -> Result<Self, BridgeError> {
        self.task_links = normalize_task_links(task_links)?;
        Ok(self)
    }

    pub async fn refresh(&mut self) -> Result<BridgeSnapshot, BridgeError> {
        let result = tokio::time::timeout(REFRESH_DEADLINE, self.refresh_inner())
            .await
            .map_err(|_| BridgeError::Deadline)?;
        if result.is_err() {
            self.cached_session = None;
        }
        result
    }

    pub async fn run(self, snapshot_state: SnapshotState, stop: watch::Receiver<bool>) {
        let (revision, _rx) = watch::channel(0_u64);
        self.run_with_notifier(snapshot_state, revision, stop).await;
    }

    /// Runs the bridge poll loop, publishing an incrementing revision number
    /// whenever a fresh snapshot is stored so downstream consumers such as
    /// `PushService` wake only when observations change.
    pub async fn run_with_notifier(
        mut self,
        snapshot_state: SnapshotState,
        revision: watch::Sender<u64>,
        mut stop: watch::Receiver<bool>,
    ) {
        let mut first_tick = true;
        let mut consecutive_failures: u32 = 0;
        let mut seq: u64 = 0;
        loop {
            if first_tick {
                first_tick = false;
                if *stop.borrow() {
                    break;
                }
            } else {
                let delay = backoff_delay(self.poll_interval, consecutive_failures);
                tokio::select! {
                    biased;
                    changed = stop.changed() => {
                        if changed.is_err() || *stop.borrow() { break; }
                        continue;
                    }
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            let result = tokio::select! {
                biased;
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() { break; }
                    continue;
                }
                result = self.refresh() => result,
            };
            match result {
                Ok(snapshot) => {
                    consecutive_failures = 0;
                    *snapshot_state.write().await = snapshot;
                    seq = seq.wrapping_add(1);
                    revision.send_replace(seq);
                }
                Err(_) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    let mut snapshot = snapshot_state.write().await;
                    snapshot.stale = true;
                    for task in &mut snapshot.tasks {
                        task.title = None;
                    }
                }
            }
        }
    }

    async fn refresh_inner(&mut self) -> Result<BridgeSnapshot, BridgeError> {
        let (client, descriptor_generation) =
            resolve_validated_client(&self.paths, &mut self.cached_session).await?;
        let generation_changed = self
            .last_client
            .as_ref()
            .is_some_and(|previous| !previous.same_generation(&client));
        let health = client
            .health()
            .await
            .map_err(|_| BridgeError::ControlUnavailable)?;
        if !health.healthy {
            return Err(BridgeError::ControlUnavailable);
        }
        let generation = generation_for(&health, &descriptor_generation);
        if self.cached_generation.as_deref() != Some(generation.as_str()) {
            self.cached_tasks.clear();
            self.cached_project_id = None;
            self.cached_generation = Some(generation.clone());
        }
        let dsh_status = match client.dsh_session_status().await {
            Ok(status) => Some(project_dsh_status(status)),
            Err(error)
                if matches!(
                    error.code(),
                    "dsh_session_not_found" | "dsh_session_unconfigured"
                ) =>
            {
                None
            }
            Err(_) => return Err(BridgeError::ControlUnavailable),
        };
        let mut summaries = Vec::new();
        let mut after = None;
        let mut truncated = false;
        let mut project_id = None;
        while summaries.len() < MAX_BRIDGE_TASKS {
            let query = FrontendTasksQuery {
                after,
                limit: MAX_CONTROL_PAGE.min((MAX_BRIDGE_TASKS - summaries.len()) as u32),
            };
            let page = client
                .frontend_tasks(query)
                .await
                .map_err(|_| BridgeError::ControlUnavailable)?;
            let page_project_id = page.project_id.map(|id| id.to_string());
            if let Some(observed_project_id) = page_project_id {
                if project_id
                    .as_ref()
                    .is_some_and(|previous| previous != &observed_project_id)
                {
                    return Err(BridgeError::ControlUnavailable);
                }
                project_id = Some(observed_project_id);
            }
            summaries.extend(page.tasks);
            if summaries.len() > MAX_BRIDGE_TASKS {
                summaries.truncate(MAX_BRIDGE_TASKS);
            }
            if let Some(cursor) = page.next_cursor {
                after = Some(cursor);
                if summaries.len() >= MAX_BRIDGE_TASKS {
                    truncated = true;
                    break;
                }
            } else {
                break;
            }
        }
        if self.cached_project_id != project_id {
            self.cached_tasks.clear();
            self.cached_project_id = project_id.clone();
        }
        let mut stale_ids = Vec::new();
        for summary in &summaries {
            let key = summary.task_id.to_string();
            let hit = self.cached_tasks.get(&key).is_some_and(|cached| {
                cached.latest_sequence == summary.latest_sequence
                    && cached.detail_revision == summary.detail_revision
                    && summary.detail_revision > 0
            });
            if !hit {
                stale_ids.push((
                    summary.task_id,
                    summary.latest_sequence,
                    summary.detail_revision,
                ));
            }
        }
        // Fetch changed or newly observed task details with bounded concurrency.
        let mut fetched: BTreeMap<String, (u64, u64, BridgeTask, BridgeTaskActivity)> =
            BTreeMap::new();
        if !stale_ids.is_empty() {
            let permits = Arc::new(Semaphore::new(MAX_CONCURRENT_DETAIL_READS));
            let mut in_flight = Vec::with_capacity(stale_ids.len());
            for (id, latest_sequence, detail_revision) in stale_ids {
                let permit = Arc::clone(&permits)
                    .acquire_owned()
                    .await
                    .map_err(|_| BridgeError::ControlUnavailable)?;
                let client = client.clone();
                in_flight.push(tokio::spawn(async move {
                    let _permit = permit;
                    let detail = client
                        .frontend_task(id)
                        .await
                        .map_err(|_| BridgeError::ControlUnavailable)?;
                    Ok::<_, BridgeError>((id, latest_sequence, detail_revision, detail))
                }));
            }
            for handle in in_flight {
                let (id, latest_sequence, detail_revision, detail) = handle
                    .await
                    .map_err(|_| BridgeError::ControlUnavailable)??;
                if let Some(detail) = detail {
                    let task_activity = project_activity(&detail);
                    let projected = project_task(detail);
                    fetched.insert(
                        id.to_string(),
                        (latest_sequence, detail_revision, projected, task_activity),
                    );
                }
            }
        }
        let mut next_cache = BTreeMap::new();
        let mut tasks = Vec::with_capacity(summaries.len());
        let mut activity = BTreeMap::new();
        for summary in summaries {
            let key = summary.task_id.to_string();
            let entry = if let Some((latest_sequence, detail_revision, projected, task_activity)) =
                fetched.remove(&key)
            {
                Some(CachedBridgeTask {
                    latest_sequence,
                    detail_revision,
                    task: projected,
                    activity: task_activity,
                })
            } else {
                self.cached_tasks.get(&key).cloned()
            };
            let Some(cached) = entry else {
                continue;
            };
            let mut projected = cached.task.clone();
            let task_activity = cached.activity.clone();
            if let Some(link) = self
                .task_links
                .iter()
                .find(|link| link.task_id == projected.task_id)
            {
                if let Some(dispatch_id) = &link.dispatch_id {
                    let status = client
                        .harness_dispatch_status(
                            dispatch_id.parse().map_err(|_| BridgeError::InvalidLinks)?,
                        )
                        .await
                        .map_err(|_| BridgeError::ControlUnavailable)?;
                    if status.task_id.to_string() != projected.task_id {
                        return Err(BridgeError::ControlUnavailable);
                    }
                    projected.dispatch = Some(BridgeLinkedStatus {
                        id: dispatch_id.clone(),
                        state: format!("{:?}", status.phase).to_ascii_lowercase(),
                        sequence: Some(status.version),
                    });
                }
                if let Some(workflow_id) = &link.workflow_id {
                    let workflow_id_parsed = workflow_id
                        .parse::<Uuid>()
                        .map_err(|_| BridgeError::InvalidLinks)?;
                    let status = client
                        .workflow_status(workflow_id_parsed)
                        .await
                        .map_err(|_| BridgeError::ControlUnavailable)?;
                    if status.get("workflow_id").and_then(|value| value.as_str())
                        != Some(workflow_id.as_str())
                    {
                        return Err(BridgeError::ControlUnavailable);
                    }
                    projected.workflow = Some(BridgeLinkedStatus {
                        id: workflow_id.clone(),
                        state: status
                            .get("phase")
                            .and_then(|value| value.as_str())
                            .ok_or(BridgeError::ControlUnavailable)?
                            .to_owned(),
                        sequence: status.get("version").and_then(|value| value.as_u64()),
                    });
                }
            }
            next_cache.insert(key.clone(), cached);
            activity.insert(key, task_activity);
            tasks.push(projected);
            if tasks.len() >= MAX_BRIDGE_TASKS {
                break;
            }
        }
        self.cached_tasks = next_cache;
        if tasks.len() > MAX_BRIDGE_TASKS {
            return Err(BridgeError::Capacity);
        }
        let descriptor_path = self.paths.descriptor_path().to_owned();
        let observed_generation =
            tokio::task::spawn_blocking(move || descriptor_fingerprint(&descriptor_path))
                .await
                .map_err(|_| BridgeError::DaemonUnavailable)?
                .map_err(|_| BridgeError::DaemonUnavailable)?;
        if observed_generation != descriptor_generation {
            self.cached_session = None;
            self.cached_tasks.clear();
            return Err(BridgeError::GenerationChanged);
        }
        self.last_client = Some(client);
        Ok(BridgeSnapshot {
            generation: Some(generation),
            observed_at: Some(now_rfc3339()),
            stale: false,
            project_id,
            daemon: Some(BridgeHealth {
                healthy: health.healthy,
                store_schema_version: health.store_schema_version,
            }),
            dsh_status,
            tasks,
            truncated: truncated && !generation_changed,
            activity,
        })
    }
}

/// Reuse a previously verified control client while the published descriptor
/// fingerprint stays identical, avoiding repeated runtime-dir / ACL walks on
/// every poll. Any missing file, fingerprint change, or failure forces full
/// re-verification.
pub(crate) async fn resolve_validated_client(
    paths: &DaemonPaths,
    cached: &mut Option<(ControlClient, String)>,
) -> Result<(ControlClient, String), BridgeError> {
    let descriptor_path = paths.descriptor_path().to_owned();
    let cached_generation = cached.as_ref().map(|(_, generation)| generation.clone());
    let paths_clone = paths.clone();
    let resolved = tokio::task::spawn_blocking(move || {
        if !descriptor_path.exists() {
            return Err(BridgeError::DaemonUnavailable);
        }
        if let Some(expected) = cached_generation
            && let Ok(current) = descriptor_fingerprint(&descriptor_path)
            && current == expected
        {
            return Ok(None);
        }
        load_validated_client(&paths_clone).map(Some)
    })
    .await
    .map_err(|_| BridgeError::DaemonUnavailable)?;
    match resolved {
        Ok(None) => {
            if let Some(existing) = cached.clone() {
                Ok(existing)
            } else {
                Err(BridgeError::DaemonUnavailable)
            }
        }
        Ok(Some(fresh)) => {
            *cached = Some(fresh.clone());
            Ok(fresh)
        }
        Err(error) => {
            *cached = None;
            Err(error)
        }
    }
}

pub(crate) fn load_validated_client(
    paths: &DaemonPaths,
) -> Result<(ControlClient, String), BridgeError> {
    if !paths.descriptor_path().exists() {
        return Err(BridgeError::DaemonUnavailable);
    }
    paths
        .validate_runtime_dir()
        .map_err(|_| BridgeError::DaemonUnavailable)?;
    #[cfg(windows)]
    paths
        .verify_control_security()
        .map_err(|_| BridgeError::DaemonUnavailable)?;
    let descriptor_generation = descriptor_fingerprint(paths.descriptor_path())?;
    let client = ControlClient::from_descriptor(paths.descriptor_path())
        .map_err(|_| BridgeError::DaemonUnavailable)?;
    if descriptor_fingerprint(paths.descriptor_path())? != descriptor_generation {
        return Err(BridgeError::GenerationChanged);
    }
    Ok((client, descriptor_generation))
}

pub(crate) fn descriptor_fingerprint(path: &std::path::Path) -> Result<String, BridgeError> {
    let contents = crate::private_state::read_bounded(path, 64 * 1024)
        .map_err(|_| BridgeError::DaemonUnavailable)?;
    Ok(hex(&Sha256::digest(contents)))
}

fn generation_for(health: &DaemonHealth, descriptor_generation: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"vibemux_web daemon generation v1\0");
    hasher.update(descriptor_generation.as_bytes());
    hasher.update(health.process_id.to_be_bytes());
    hasher.update(health.store_schema_version.to_be_bytes());
    let digest = hasher.finalize();
    hex(&digest[..16])
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

pub(crate) fn project_dsh_status(status: vibemuxd::control::DshSessionStatus) -> BridgeDshStatus {
    BridgeDshStatus {
        phase: format!("{:?}", status.phase).to_ascii_lowercase(),
        provider: sanitize_label(&status.provider),
        model: sanitize_label(&status.model),
        turns_started: status.turns_started,
        completed_turns: status.completed_turns,
        failed_turns: status.failed_turns,
        cancelled_turns: status.cancelled_turns,
        unverified_turns: status.unverified_turns,
        records: status.records,
        transport_open: status.transport_open,
    }
}

fn project_task(detail: vibemux_types::frontend::FrontendTaskDetail) -> BridgeTask {
    let task = detail.task;
    let events = detail.events;
    BridgeTask {
        task_id: task.task_id.to_string(),
        title: Some(truncate_chars(&task.title, MAX_TASK_TITLE_CHARS)),
        kind: "task".into(),
        state: task.status.as_str().into(),
        latest_sequence: task.latest_sequence,
        runs: detail
            .runs
            .into_iter()
            .map(|run| BridgeRun {
                run_id: run.run_id.to_string(),
                harness: sanitize_label(&run.harness),
                role: sanitize_label(&run.role),
                state: run.status.as_str().into(),
                latest_sequence: events
                    .iter()
                    .filter(|event| {
                        event
                            .run_id
                            .as_ref()
                            .is_some_and(|id| id.to_string() == run.run_id.to_string())
                    })
                    .map(|event| event.sequence)
                    .max()
                    .unwrap_or(task.latest_sequence),
            })
            .collect(),
        dispatch: None,
        workflow: None,
    }
}

fn project_activity(detail: &vibemux_types::frontend::FrontendTaskDetail) -> BridgeTaskActivity {
    BridgeTaskActivity {
        events: detail
            .events
            .iter()
            .map(|event| BridgeEvent {
                sequence: event.sequence,
                event_type: web_label(&event.event_type),
                at: timestamp_label(&event.at),
                run_id: event.run_id.as_ref().map(ToString::to_string),
            })
            .collect(),
        artifacts: detail
            .artifacts
            .iter()
            .map(|artifact| BridgeArtifact {
                artifact_id: artifact.artifact_id.to_string(),
                run_id: artifact.run_id.to_string(),
                media_type: media_type_label(&artifact.media_type),
                size_bytes: artifact.size_bytes,
            })
            .collect(),
        truncated: detail.has_more_runs || detail.has_more_events || detail.has_more_artifacts,
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let mut output: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        output.push('…');
    }
    output
}

fn sanitize_label(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(48)
        .collect()
}

pub(crate) fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibemuxd::control::DaemonHealth;

    #[test]
    fn generation_is_opaque_stable_and_bound_to_descriptor_identity() {
        let health = DaemonHealth {
            healthy: true,
            process_id: 42,
            store_schema_version: 5,
            queue_capacity: 16,
            queue_depth: 0,
            queue_high_watermark: 0,
            queue_saturated: false,
        };
        let first = generation_for(&health, "opaque descriptor identity");
        assert_eq!(first, generation_for(&health, "opaque descriptor identity"));
        assert_ne!(
            first,
            generation_for(&health, "replacement descriptor identity")
        );
        assert_eq!(first.len(), 32);
        assert_ne!(first, health.process_id.to_string());
    }

    #[test]
    fn title_truncation_keeps_utf8_boundaries() {
        let title = "é".repeat(MAX_TASK_TITLE_CHARS + 10);
        let truncated = truncate_chars(&title, MAX_TASK_TITLE_CHARS);
        assert_eq!(truncated.chars().count(), MAX_TASK_TITLE_CHARS + 1);
        assert!(truncated.ends_with('…'));
        assert!(truncated.is_char_boundary(truncated.len()));
    }

    #[test]
    fn task_links_require_unique_valid_ids_and_bound_count() {
        let temp = tempfile::tempdir().expect("temporary project");
        let paths = DaemonPaths::from_project_root(temp.path()).expect("daemon paths");
        let task_id = Uuid::new_v4().to_string();
        let valid = BridgePoller::new(paths.clone(), Duration::from_secs(5)).with_task_links(vec![
            TrackedTaskLinks {
                task_id: task_id.clone(),
                dispatch_id: Some(Uuid::new_v4().to_string()),
                workflow_id: None,
            },
        ]);
        assert!(valid.is_ok());
        let duplicate =
            BridgePoller::new(paths.clone(), Duration::from_secs(5)).with_task_links(vec![
                TrackedTaskLinks {
                    task_id: task_id.clone(),
                    dispatch_id: None,
                    workflow_id: None,
                },
                TrackedTaskLinks {
                    task_id,
                    dispatch_id: None,
                    workflow_id: None,
                },
            ]);
        assert_eq!(duplicate.err(), Some(BridgeError::InvalidLinks));
        let invalid = BridgePoller::new(paths, Duration::from_secs(5)).with_task_links(vec![
            TrackedTaskLinks {
                task_id: "not-a-task-id".into(),
                dispatch_id: None,
                workflow_id: None,
            },
        ]);
        assert_eq!(invalid.err(), Some(BridgeError::InvalidLinks));
    }
}
