//! Pinned operator workflow configuration (ADR 031 §7).
//!
//! The daemon reads `<state dir>/workflow_config.json` once at startup and
//! pins it with the digest of the exact bytes, like the dispatch route
//! config: a changed file takes effect only after a restart. It names the
//! worker and reviewer slots (each bound to a harness whose dispatch route
//! may execute and to one AAG route role), the trusted verifier, the Git
//! executable for worktrees and candidate collection, the optional AAG
//! gateway, and the timing and size limits.
//!
//! The Git executable, the verifier executable, and the verifier directory
//! must be absolute and must resolve outside the project root, so a
//! repository cannot ship the code that collects or judges its own
//! candidates. The verifier directory is hashed at startup; a workflow
//! records that digest and every verification re-checks it.

use std::{
    collections::BTreeMap,
    fmt,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use vibemux_harness::AgentKind;
use vibemux_workflow::{
    Sha256Digest, SpecIdentifier, canonical_json::canonical_digest, gateway::GatewayConfig,
    gateway::RouteRole, planning_templates::PlanningTemplateSet, policy::OperatorPolicy,
    slots::EvidenceClass, task_spec::WorkflowMode,
};

use super::error::WorkflowError;

pub const WORKFLOW_CONFIG_FILE_NAME: &str = "workflow_config.json";
pub const WORKFLOW_CONFIG_SCHEMA_VERSION: u32 = 1;
const CONFIG_DIGEST_DOMAIN: &str = "vibemux.workflow.config.v1";
const VERIFIER_DIGEST_DOMAIN: &str = "vibemux.workflow.verifier_files.v1";
const MAX_WORKFLOW_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_VERIFIER_FILES: usize = 512;
const MAX_VERIFIER_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VERIFIER_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_VERIFIER_DEPTH: usize = 8;
pub const MIN_HEARTBEAT_MS: u64 = 1_000;
pub const MAX_HEARTBEAT_MS: u64 = 600_000;
pub const MIN_VERIFIER_TIMEOUT_MS: u64 = 1_000;
pub const MAX_VERIFIER_TIMEOUT_MS: u64 = 1_800_000;
const MAX_SLOTS: usize = 8;
const MAX_SUITES: usize = 16;
const MAX_SUITE_ARGUMENTS: usize = 32;
const MAX_ARGUMENT_BYTES: usize = 1024;
const MAX_RETENTION_DAYS: u32 = 365;
const MAX_ENVIRONMENT_NAMES: usize = 16;
/// Placeholders a suite argument may contain.
pub const VERIFIER_DIR_PLACEHOLDER: &str = "{verifier_dir}";
pub const CANDIDATE_PLACEHOLDER: &str = "{candidate}";
pub const OUT_PLACEHOLDER: &str = "{out}";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowConfig {
    pub schema_version: u32,
    /// The class of every slot's evidence and of every workflow result:
    /// fixture workers can never produce live evidence.
    pub evidence_class: EvidenceClass,
    pub git_executable: PathBuf,
    pub slots: Vec<SlotConfig>,
    pub verifier: VerifierConfig,
    #[serde(default)]
    pub gateway: Option<GatewayConfig>,
    /// Explicit compiler-only native route. It never qualifies writable slots.
    #[serde(default)]
    pub native_compiler: Option<super::native_provider::NativeProviderConfig>,
    /// Use locally configured native worker routes after explicit live
    /// qualification. Default false retains the existing AAG route contract.
    #[serde(default)]
    pub native_workers: bool,
    pub heartbeat_ms: u64,
    pub candidate_limits: CandidateLimits,
    /// Opt-in private content retention; `None` keeps no content.
    #[serde(default)]
    pub content_retention_days: Option<u32>,
    /// Optional planning profiles. Empty disables the planning entrypoint.
    #[serde(default)]
    pub planning_profiles: Vec<PlanningProfileConfig>,
}

pub const MAX_PLANNING_PROFILES: usize = 16;
pub const MAX_PLANNING_TASKS: usize = 8;
const MAX_PLANNING_WORKER_SLOTS: usize = 8;
const PLANNING_PROFILE_DIGEST_DOMAIN: &str = "vibemux.workflow.planning_profile.v1";

/// One pinned planning profile. It names slots, suites, the task
/// assignment shape, the operator policy every planned request is admitted
/// under, and an execution permission; request text and request UUIDs
/// arrive only with a request.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanningProfileConfig {
    pub profile_id: SpecIdentifier,
    pub workflow_key: SpecIdentifier,
    pub mode: WorkflowMode,
    pub worker_slots: Vec<SpecIdentifier>,
    pub reviewer_slot: SpecIdentifier,
    pub integration_suites: Vec<SpecIdentifier>,
    /// Task key to the worker slot(s) that run it. Cooperative tasks name
    /// one slot each; the single compare task names every competitor.
    pub task_assignments: Vec<PlanningTaskAssignment>,
    /// The operator policy every request under this profile is admitted
    /// through. The profile digest (via the config digest) pins it, so a
    /// replayed request can never be admitted under a changed policy.
    pub policy: serde_json::Value,
    pub max_tasks: usize,
    pub allow_execution: bool,
    /// The compiler system prompt this profile's requests are compiled
    /// under. `builtin_v1` unless the operator pins the spec-kit-derived
    /// `sdd_v1`; the name set is closed and parsing fails closed.
    #[serde(default = "default_planning_template_set")]
    pub template_set: PlanningTemplateSet,
    /// This revision admits fixture planning only: the live model-compiler
    /// admission (BoundReceiptV2) is not present on this branch.
    pub fixture: bool,
}

fn default_planning_template_set() -> PlanningTemplateSet {
    PlanningTemplateSet::BuiltinV1
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanningTaskAssignment {
    pub task_key: SpecIdentifier,
    pub slots: Vec<SpecIdentifier>,
}

#[derive(Serialize)]
struct PlanningProfileDigest<'a> {
    profile: &'a PlanningProfileConfig,
    config_digest: Sha256Digest,
}

impl PlanningProfileConfig {
    /// The digest binds the profile to the pinned config digest.
    pub fn digest(&self, config_digest: Sha256Digest) -> Result<Sha256Digest, WorkflowError> {
        canonical_digest(
            PLANNING_PROFILE_DIGEST_DOMAIN,
            &PlanningProfileDigest {
                profile: self,
                config_digest,
            },
        )
        .map_err(|_| WorkflowError::Internal)
    }
}

/// One worker or reviewer slot.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SlotConfig {
    pub slot_id: SpecIdentifier,
    pub harness: AgentKind,
    /// The AAG role this slot's model traffic is bound to: `worker_a`,
    /// `worker_b`, or `reviewer`.
    pub route_role: RouteRole,
}

impl SlotConfig {
    #[must_use]
    pub fn is_reviewer(&self) -> bool {
        self.route_role == RouteRole::Reviewer
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerifierConfig {
    pub directory: PathBuf,
    pub executable: PathBuf,
    /// Suite ID to argv after the executable.
    pub suites: BTreeMap<SpecIdentifier, Vec<String>>,
    pub timeout_ms: u64,
    /// Daemon environment names forwarded to the verifier besides the
    /// system names (for example `LOCALAPPDATA` for a browser suite).
    #[serde(default)]
    pub environment_names: Vec<String>,
}

/// An operator verifier pinned independently of the workflow's slot configuration.
#[derive(Clone)]
pub(crate) struct PinnedVerifier {
    pub(super) config: VerifierConfig,
    pub(super) directory: PathBuf,
    pub(super) executable: PathBuf,
    pub(crate) digest: Sha256Digest,
}

impl fmt::Debug for PinnedVerifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PinnedVerifier")
            .field("digest", &self.digest)
            .finish_non_exhaustive()
    }
}

impl PinnedVerifier {
    pub(crate) fn load(
        config: &VerifierConfig,
        canonical_root: &Path,
    ) -> Result<Self, WorkflowError> {
        validate_verifier(config)?;
        let executable = trusted_file(&config.executable, canonical_root)?;
        let directory = trusted_directory(&config.directory, canonical_root)?;
        let digest = verifier_digest(&directory, config)?;
        Ok(Self {
            config: config.clone(),
            directory,
            executable,
            digest,
        })
    }

    pub(crate) fn check_unchanged(&self) -> Result<(), WorkflowError> {
        check_verifier_digest(&self.directory, &self.config, self.digest)
    }
}

fn validate_verifier(config: &VerifierConfig) -> Result<(), WorkflowError> {
    if !(MIN_VERIFIER_TIMEOUT_MS..=MAX_VERIFIER_TIMEOUT_MS).contains(&config.timeout_ms)
        || config.suites.is_empty()
        || config.suites.len() > MAX_SUITES
    {
        return Err(WorkflowError::ConfigInvalid);
    }
    if config.environment_names.len() > MAX_ENVIRONMENT_NAMES
        || !config.environment_names.iter().all(|name| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        })
    {
        return Err(WorkflowError::ConfigInvalid);
    }
    for arguments in config.suites.values() {
        if arguments.is_empty()
            || arguments.len() > MAX_SUITE_ARGUMENTS
            || arguments.iter().any(|argument| {
                argument.is_empty()
                    || argument.len() > MAX_ARGUMENT_BYTES
                    || argument.chars().any(char::is_control)
            })
            || !arguments
                .iter()
                .any(|argument| argument.contains(CANDIDATE_PLACEHOLDER))
            || !arguments
                .iter()
                .any(|argument| argument.contains(OUT_PLACEHOLDER))
        {
            return Err(WorkflowError::ConfigInvalid);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateLimits {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

/// A validated config with its canonical paths and pinned digests.
pub struct LoadedWorkflowConfig {
    pub config: WorkflowConfig,
    pub digest: Sha256Digest,
    pub verifier_digest: Sha256Digest,
    pub git_executable: PathBuf,
    pub verifier_directory: PathBuf,
    pub verifier_executable: PathBuf,
}

impl fmt::Debug for LoadedWorkflowConfig {
    /// Redacted: paths never reach a log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoadedWorkflowConfig")
            .field("digest", &self.digest)
            .field("verifier_digest", &self.verifier_digest)
            .field("slots", &self.config.slots.len())
            .finish_non_exhaustive()
    }
}

impl LoadedWorkflowConfig {
    #[must_use]
    pub fn slot(&self, slot_id: &SpecIdentifier) -> Option<&SlotConfig> {
        self.config
            .slots
            .iter()
            .find(|slot| &slot.slot_id == slot_id)
    }

    /// The explicit native route, AAG role binding, or fixture label.
    /// A native label is an operator route choice, not provider attestation.
    #[must_use]
    pub fn route_label(&self, slot: &SlotConfig) -> String {
        if self.config.native_workers {
            return format!(
                "native:{}:{}",
                slot.harness.command_name(),
                slot.route_role.as_str()
            );
        }
        match self
            .config
            .gateway
            .as_ref()
            .and_then(|gateway| gateway.binding(slot.route_role))
        {
            Some(binding) => format!("aag:{}:{}", slot.route_role.as_str(), binding.model_alias),
            None => format!("fixture:{}", slot.route_role.as_str()),
        }
    }

    /// Recomputes the verifier digest; a difference means the trusted
    /// verifier changed under a running daemon.
    pub fn check_verifier_unchanged(&self) -> Result<(), WorkflowError> {
        check_verifier_digest(
            &self.verifier_directory,
            &self.config.verifier,
            self.verifier_digest,
        )
    }

    pub(super) fn pinned_verifier(&self) -> PinnedVerifier {
        PinnedVerifier {
            config: self.config.verifier.clone(),
            directory: self.verifier_directory.clone(),
            executable: self.verifier_executable.clone(),
            digest: self.verifier_digest,
        }
    }
}

/// Reads, validates, and pins the config. A missing file means workflows
/// are not configured.
pub fn load_workflow_config(
    config_path: &Path,
    canonical_root: &Path,
) -> Result<LoadedWorkflowConfig, WorkflowError> {
    let bytes = read_regular_file(config_path, MAX_WORKFLOW_CONFIG_BYTES)?;
    let config: WorkflowConfig =
        serde_json::from_slice(&bytes).map_err(|_| WorkflowError::ConfigInvalid)?;
    validate(&config)?;
    let git_executable = trusted_file(&config.git_executable, canonical_root)?;
    let verifier = PinnedVerifier::load(&config.verifier, canonical_root)?;
    if let Some(native) = &config.native_compiler {
        trusted_file(&native.executable, canonical_root)?;
        trusted_file(&native.trampoline, canonical_root)?;
        trusted_directory(&native.working_directory, canonical_root)?;
        native
            .validate()
            .map_err(|_| WorkflowError::ConfigInvalid)?;
    }
    let digest = Sha256Digest::of_fields(CONFIG_DIGEST_DOMAIN, &[&bytes]);
    Ok(LoadedWorkflowConfig {
        config,
        digest,
        verifier_digest: verifier.digest,
        git_executable,
        verifier_directory: verifier.directory,
        verifier_executable: verifier.executable,
    })
}

fn validate(config: &WorkflowConfig) -> Result<(), WorkflowError> {
    let invalid = || WorkflowError::ConfigInvalid;
    if config.schema_version != WORKFLOW_CONFIG_SCHEMA_VERSION
        || config.slots.is_empty()
        || config.slots.len() > MAX_SLOTS
        || !(MIN_HEARTBEAT_MS..=MAX_HEARTBEAT_MS).contains(&config.heartbeat_ms)
        || config
            .content_retention_days
            .is_some_and(|days| days == 0 || days > MAX_RETENTION_DAYS)
    {
        return Err(invalid());
    }
    // Native workers are an explicit independent route class. This config
    // alone never qualifies a slot; the live probe must still pass.
    if (config.evidence_class == EvidenceClass::Live
        && config.gateway.is_none()
        && !config.native_workers)
        || (config.native_workers && config.evidence_class != EvidenceClass::Live)
    {
        return Err(invalid());
    }
    let limits = config.candidate_limits;
    if limits.max_files == 0
        || limits.max_files > 4096
        || limits.max_file_bytes == 0
        || limits.max_file_bytes > 16 * 1024 * 1024
        || limits.max_total_bytes < limits.max_file_bytes
        || limits.max_total_bytes > 256 * 1024 * 1024
    {
        return Err(invalid());
    }
    let mut ids: Vec<&SpecIdentifier> = config.slots.iter().map(|slot| &slot.slot_id).collect();
    ids.sort();
    ids.dedup();
    if ids.len() != config.slots.len() {
        return Err(invalid());
    }
    for slot in &config.slots {
        if !matches!(
            slot.route_role,
            RouteRole::WorkerA | RouteRole::WorkerB | RouteRole::Reviewer
        ) {
            return Err(invalid());
        }
    }
    if let Some(gateway) = &config.gateway {
        gateway.validate().map_err(|_| invalid())?;
        // Every slot's role must be bound: a slot never falls back to a
        // gateway default.
        for slot in &config.slots {
            if !config.native_workers && gateway.binding(slot.route_role).is_none() {
                return Err(invalid());
            }
        }
        if config.native_compiler.is_some() && gateway.binding(RouteRole::Compiler).is_some() {
            return Err(invalid());
        }
    }
    if config.planning_profiles.len() > MAX_PLANNING_PROFILES {
        return Err(invalid());
    }
    let mut profile_ids: Vec<&SpecIdentifier> = config
        .planning_profiles
        .iter()
        .map(|profile| &profile.profile_id)
        .collect();
    profile_ids.sort();
    profile_ids.dedup();
    if profile_ids.len() != config.planning_profiles.len() {
        return Err(invalid());
    }
    for profile in &config.planning_profiles {
        if !profile.fixture
            || profile.worker_slots.is_empty()
            || profile.worker_slots.len() > MAX_PLANNING_WORKER_SLOTS
            || profile.max_tasks == 0
            || profile.max_tasks > MAX_PLANNING_TASKS
            || profile.worker_slots.contains(&profile.reviewer_slot)
            || profile.integration_suites.is_empty()
            || profile.integration_suites.len() > MAX_SUITES
        {
            return Err(invalid());
        }
        let mut workers = profile.worker_slots.clone();
        workers.sort();
        workers.dedup();
        if workers.len() != profile.worker_slots.len() {
            return Err(invalid());
        }
        for worker in &profile.worker_slots {
            let Some(slot) = config.slots.iter().find(|slot| &slot.slot_id == worker) else {
                return Err(invalid());
            };
            if !matches!(slot.route_role, RouteRole::WorkerA | RouteRole::WorkerB) {
                return Err(invalid());
            }
        }
        let Some(reviewer) = config
            .slots
            .iter()
            .find(|slot| slot.slot_id == profile.reviewer_slot)
        else {
            return Err(invalid());
        };
        if reviewer.route_role != RouteRole::Reviewer {
            return Err(invalid());
        }
        for suite in &profile.integration_suites {
            if !config.verifier.suites.contains_key(suite) {
                return Err(invalid());
            }
        }
        validate_planning_profile_shape(profile)?;
    }
    Ok(())
}

/// Assignment and pinned-policy shape shared by every profile.
fn validate_planning_profile_shape(profile: &PlanningProfileConfig) -> Result<(), WorkflowError> {
    if profile.task_assignments.is_empty() || profile.task_assignments.len() > profile.max_tasks {
        return Err(WorkflowError::ConfigInvalid);
    }
    let mut task_keys: Vec<&SpecIdentifier> = profile
        .task_assignments
        .iter()
        .map(|assignment| &assignment.task_key)
        .collect();
    task_keys.sort();
    task_keys.dedup();
    if task_keys.len() != profile.task_assignments.len() {
        return Err(WorkflowError::ConfigInvalid);
    }
    let mut used_slots: Vec<&SpecIdentifier> = Vec::new();
    for assignment in &profile.task_assignments {
        if assignment.slots.is_empty() {
            return Err(WorkflowError::ConfigInvalid);
        }
        let mut slots = assignment.slots.clone();
        slots.sort();
        slots.dedup();
        if slots.len() != assignment.slots.len() {
            return Err(WorkflowError::ConfigInvalid);
        }
        for slot in &assignment.slots {
            if !profile.worker_slots.contains(slot) {
                return Err(WorkflowError::ConfigInvalid);
            }
            used_slots.push(slot);
        }
    }
    // Every declared worker slot runs exactly one planned task.
    used_slots.sort();
    used_slots.dedup();
    if used_slots.len() != profile.worker_slots.len() {
        return Err(WorkflowError::ConfigInvalid);
    }
    // The pinned policy must parse and must declare every integration suite
    // as a trusted verifier suite.
    let policy_bytes =
        serde_json::to_vec(&profile.policy).map_err(|_| WorkflowError::ConfigInvalid)?;
    let policy = OperatorPolicy::parse(&policy_bytes).map_err(|_| WorkflowError::ConfigInvalid)?;
    for suite in &profile.integration_suites {
        if !policy
            .verifier_suites
            .iter()
            .any(|declared| &declared.suite_id == suite)
        {
            return Err(WorkflowError::ConfigInvalid);
        }
    }
    Ok(())
}

/// Absolute, regular, and outside the project root once resolved.
fn trusted_file(path: &Path, canonical_root: &Path) -> Result<PathBuf, WorkflowError> {
    if !path.is_absolute() {
        return Err(WorkflowError::Untrusted);
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| WorkflowError::Untrusted)?;
    let metadata = std::fs::metadata(&canonical).map_err(|_| WorkflowError::Untrusted)?;
    if !metadata.is_file() || canonical.starts_with(canonical_root) {
        return Err(WorkflowError::Untrusted);
    }
    Ok(canonical)
}

fn trusted_directory(path: &Path, canonical_root: &Path) -> Result<PathBuf, WorkflowError> {
    if !path.is_absolute() {
        return Err(WorkflowError::Untrusted);
    }
    let link = std::fs::symlink_metadata(path).map_err(|_| WorkflowError::Untrusted)?;
    if !link.is_dir() {
        return Err(WorkflowError::Untrusted);
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| WorkflowError::Untrusted)?;
    if canonical.starts_with(canonical_root) || canonical_root.starts_with(&canonical) {
        return Err(WorkflowError::Untrusted);
    }
    Ok(canonical)
}

fn check_verifier_digest(
    directory: &Path,
    config: &VerifierConfig,
    expected: Sha256Digest,
) -> Result<(), WorkflowError> {
    if verifier_digest(directory, config)? == expected {
        Ok(())
    } else {
        Err(WorkflowError::VerifierChanged)
    }
}

/// Digest of every verifier file (relative path and content hash) and the
/// suite argv templates. Symlinks and special files are refused.
fn verifier_digest(
    directory: &Path,
    verifier: &VerifierConfig,
) -> Result<Sha256Digest, WorkflowError> {
    let mut files = Vec::new();
    let mut total = 0_u64;
    collect_verifier_files(directory, "", 0, &mut files, &mut total)?;
    files.sort();
    let executable_name = verifier
        .executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    canonical_digest(
        VERIFIER_DIGEST_DOMAIN,
        &json!({
            "files": files,
            "executable_name": executable_name,
            "suites": verifier.suites,
        }),
    )
    .map_err(|_| WorkflowError::Untrusted)
}

fn collect_verifier_files(
    directory: &Path,
    prefix: &str,
    depth: usize,
    files: &mut Vec<(String, String)>,
    total: &mut u64,
) -> Result<(), WorkflowError> {
    if depth > MAX_VERIFIER_DEPTH {
        return Err(WorkflowError::Untrusted);
    }
    let entries = std::fs::read_dir(directory).map_err(|_| WorkflowError::Untrusted)?;
    for entry in entries {
        let entry = entry.map_err(|_| WorkflowError::Untrusted)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| WorkflowError::Untrusted)?;
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let metadata =
            std::fs::symlink_metadata(entry.path()).map_err(|_| WorkflowError::Untrusted)?;
        if metadata.is_dir() {
            collect_verifier_files(&entry.path(), &relative, depth + 1, files, total)?;
        } else if metadata.is_file() {
            let bytes = read_regular_file(&entry.path(), MAX_VERIFIER_FILE_BYTES)
                .map_err(|_| WorkflowError::Untrusted)?;
            *total += bytes.len() as u64;
            if files.len() >= MAX_VERIFIER_FILES || *total > MAX_VERIFIER_TOTAL_BYTES {
                return Err(WorkflowError::Untrusted);
            }
            files.push((relative, Sha256Digest::of(&bytes).to_hex()));
        } else {
            return Err(WorkflowError::Untrusted);
        }
    }
    Ok(())
}

fn read_regular_file(path: &Path, maximum: u64) -> Result<Vec<u8>, WorkflowError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(WorkflowError::Unconfigured);
        }
        Err(_) => return Err(WorkflowError::ConfigInvalid),
    };
    if !metadata.is_file() || metadata.len() > maximum {
        return Err(WorkflowError::ConfigInvalid);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(maximum + 1).read_to_end(&mut bytes))
        .map_err(|_| WorkflowError::ConfigInvalid)?;
    if bytes.len() as u64 > maximum {
        return Err(WorkflowError::ConfigInvalid);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_json(verifier_dir: &Path, executable: &Path) -> serde_json::Value {
        json!({
            "schema_version": 1,
            "evidence_class": "fixture",
            "git_executable": executable,
            "slots": [
                {"slot_id": "slot_a", "harness": "claude", "route_role": "worker_a"},
                {"slot_id": "review", "harness": "codex", "route_role": "reviewer"},
            ],
            "verifier": {
                "directory": verifier_dir,
                "executable": executable,
                "suites": {"api": ["{verifier_dir}/run.mjs", "--candidate", "{candidate}", "--out", "{out}"]},
                "timeout_ms": 60_000,
            },
            "heartbeat_ms": 30_000,
            "candidate_limits": {"max_files": 64, "max_file_bytes": 262_144, "max_total_bytes": 1_048_576},
        })
    }

    #[test]
    fn verifier_and_executables_must_live_outside_the_project_root() {
        let outside = tempfile::tempdir().expect("outside");
        let project = tempfile::tempdir().expect("project");
        let root = std::fs::canonicalize(project.path()).expect("root");
        let verifier = outside.path().join("verifier");
        std::fs::create_dir(&verifier).expect("verifier dir");
        std::fs::write(verifier.join("run.mjs"), b"// trusted").expect("verifier file");
        let executable = outside.path().join("tool.exe");
        std::fs::write(&executable, b"binary").expect("executable");
        let path = root.join(WORKFLOW_CONFIG_FILE_NAME);
        std::fs::write(&path, config_json(&verifier, &executable).to_string()).expect("config");
        let loaded = load_workflow_config(&path, &root).expect("valid config");
        loaded.check_verifier_unchanged().expect("unchanged");
        std::fs::write(verifier.join("run.mjs"), b"// edited").expect("edit verifier");
        assert_eq!(
            loaded.check_verifier_unchanged(),
            Err(WorkflowError::VerifierChanged)
        );

        let inside = root.join("verifier");
        std::fs::create_dir(&inside).expect("inside dir");
        std::fs::write(&path, config_json(&inside, &executable).to_string()).expect("config");
        assert_eq!(
            load_workflow_config(&path, &root).map(|_| ()),
            Err(WorkflowError::Untrusted)
        );
    }

    #[test]
    fn standalone_verifier_requires_trusted_paths_and_rechecks_its_files() {
        let parent = tempfile::tempdir().expect("scratch");
        let root = parent.path().join("project");
        let directory = parent.path().join("suites");
        std::fs::create_dir(&root).expect("project");
        std::fs::create_dir(&directory).expect("suites");
        let root = root.canonicalize().expect("canonical project");
        let executable = parent.path().join("interpreter");
        std::fs::write(&executable, b"fixture").expect("interpreter");
        let script = directory.join("run.mjs");
        std::fs::write(&script, b"first suite").expect("suite");
        let mut config: VerifierConfig =
            serde_json::from_value(config_json(&directory, &executable)["verifier"].clone())
                .expect("verifier config");
        let pinned = PinnedVerifier::load(&config, &root).expect("standalone pin");
        pinned.check_unchanged().expect("unchanged");
        std::fs::write(script, b"new suite").expect("replace suite");
        assert_eq!(
            pinned.check_unchanged(),
            Err(WorkflowError::VerifierChanged)
        );
        config.directory = root.clone();
        assert!(matches!(
            PinnedVerifier::load(&config, &root),
            Err(WorkflowError::Untrusted)
        ));
        config.directory = directory;
        config.environment_names = vec!["invalid name".to_string()];
        assert!(matches!(
            PinnedVerifier::load(&config, &root),
            Err(WorkflowError::ConfigInvalid)
        ));
    }

    #[test]
    fn slots_must_bind_worker_or_reviewer_roles_and_suites_need_placeholders() {
        let outside = tempfile::tempdir().expect("outside");
        let executable = outside.path().join("tool.exe");
        let mut value = config_json(outside.path(), &executable);
        value["slots"][0]["route_role"] = json!("supervisor");
        let config: WorkflowConfig = serde_json::from_value(value).expect("shape");
        assert_eq!(validate(&config), Err(WorkflowError::ConfigInvalid));
        let mut value = config_json(outside.path(), &executable);
        value["verifier"]["suites"]["api"] = json!(["run.mjs"]);
        let config: WorkflowConfig = serde_json::from_value(value).expect("shape");
        assert_eq!(
            validate_verifier(&config.verifier),
            Err(WorkflowError::ConfigInvalid)
        );
        let mut value = config_json(outside.path(), &executable);
        value["unknown"] = json!(true);
        assert!(serde_json::from_value::<WorkflowConfig>(value).is_err());
    }

    fn profile_policy() -> serde_json::Value {
        json!({
            "schema_version": 1,
            "policy_version": "fixture_policy_v1",
            "writable_roots": ["src/**", "tests/worker_store/**"],
            "protected_paths": ["package.json", "CONTRACT.md"],
            "allowed_tools": ["read_files", "search_files", "edit_files", "write_files",
                "run_dev_tests"],
            "verifier_suites": [{"suite_id": "api", "description": "Trusted api suite."}],
            "budget_caps": {"max_turns": 6, "max_repairs": 2, "max_elapsed_seconds": 1800,
                "max_model_requests": 40},
            "max_parallel_slots": 2,
            "max_supervisor_decisions": 16,
            "max_optimizer_candidates": 4,
            "content_store_opt_in": false,
            "aag_only": true,
        })
    }

    fn planning_profile() -> serde_json::Value {
        json!({
            "profile_id": "fixture_small",
            "workflow_key": "taskboard",
            "mode": "cooperate",
            "worker_slots": ["slot_a"],
            "reviewer_slot": "review",
            "integration_suites": ["api"],
            "task_assignments": [{"task_key": "store", "slots": ["slot_a"]}],
            "policy": profile_policy(),
            "max_tasks": 1,
            "allow_execution": true,
            "template_set": "sdd_v1",
            "fixture": true,
        })
    }

    #[test]
    fn planning_profile_digest_binds_the_profile_to_the_config() {
        let profile: PlanningProfileConfig =
            serde_json::from_value(planning_profile()).expect("shape");
        let config_a = Sha256Digest::of(b"config-a");
        let config_b = Sha256Digest::of(b"config-b");
        let digest = profile.digest(config_a).expect("digest");
        assert_eq!(digest, profile.digest(config_a).expect("stable"));
        assert_eq!(digest.to_hex().len(), 64);
        assert_ne!(digest, profile.digest(config_b).expect("config bound"));
        let mut changed = profile.clone();
        changed.max_tasks = 2;
        assert_ne!(digest, changed.digest(config_a).expect("profile bound"));
    }

    #[test]
    fn planning_profiles_must_pin_fixture_roles_and_known_suites() {
        let outside = tempfile::tempdir().expect("outside");
        let executable = outside.path().join("tool.exe");
        let profile = planning_profile();
        let with_profile = |mutate: &dyn Fn(&mut serde_json::Value)| {
            let mut value = config_json(outside.path(), &executable);
            let mut entry = profile.clone();
            mutate(&mut entry);
            value["planning_profiles"] = json!([entry]);
            value
        };
        let config: WorkflowConfig = serde_json::from_value(with_profile(&|_| {})).expect("shape");
        validate(&config).expect("valid profile");

        let mut rejected: Vec<serde_json::Value> = vec![
            with_profile(&|entry| entry["fixture"] = json!(false)),
            with_profile(&|entry| entry["task_assignments"] = json!([])),
            with_profile(&|entry| {
                entry["task_assignments"] = json!([
                    {"task_key": "store", "slots": ["slot_a"]},
                    {"task_key": "extra", "slots": ["slot_a"]},
                ])
            }),
            with_profile(&|entry| {
                entry["task_assignments"] = json!([
                    {"task_key": "store", "slots": []},
                ])
            }),
            with_profile(&|entry| {
                entry["task_assignments"] = json!([
                    {"task_key": "store", "slots": ["review"]},
                ])
            }),
            with_profile(&|entry| entry["policy"] = json!({"schema_version": 2})),
            with_profile(&|entry| entry["policy"]["verifier_suites"] = json!([])),
            with_profile(&|entry| entry["worker_slots"] = json!(["review"])),
            with_profile(&|entry| entry["reviewer_slot"] = json!("slot_a")),
            with_profile(&|entry| entry["integration_suites"] = json!(["unknown"])),
            with_profile(&|entry| entry["integration_suites"] = json!([])),
            with_profile(&|entry| entry["worker_slots"] = json!([])),
            with_profile(&|entry| entry["worker_slots"] = json!(["slot_a", "slot_a"])),
            with_profile(&|entry| entry["max_tasks"] = json!(0)),
            with_profile(&|entry| entry["max_tasks"] = json!(9)),
        ];
        let mut duplicate = with_profile(&|_| {});
        duplicate["planning_profiles"] = json!([profile, profile]);
        rejected.push(duplicate);
        let mut extra_field = with_profile(&|_| {});
        extra_field["planning_profiles"][0]["request_text"] = json!("not config");
        assert!(serde_json::from_value::<WorkflowConfig>(extra_field).is_err());
        // The template name set is closed: parsing fails before validation.
        let mut unknown_template = with_profile(&|_| {});
        unknown_template["planning_profiles"][0]["template_set"] = json!("constitution_v9");
        assert!(serde_json::from_value::<WorkflowConfig>(unknown_template).is_err());
        for value in rejected {
            let config: WorkflowConfig = serde_json::from_value(value).expect("shape");
            assert_eq!(validate(&config), Err(WorkflowError::ConfigInvalid));
        }
    }
}
