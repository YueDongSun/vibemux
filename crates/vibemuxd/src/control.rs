//! Versioned, authenticated local control transport for the daemon writer.

use std::{
    fmt,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use thiserror::Error;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

#[cfg(windows)]
use tokio::time::{Instant, sleep};

use crate::decision::{DecisionService, DecisionServiceSettings};
use crate::dsh_session::DshSessionService;
use crate::harness_dispatch::{
    DispatchOutputPage, DispatchServiceSettings, HarnessDispatchService, ProbeReport,
};
use crate::plugin_configuration::PluginStartup;
use crate::plugin_registry::{
    PluginRegistry, PluginRegistryError, PluginStatus, PluginStatusReader,
};
#[cfg(windows)]
use crate::process::DaemonPaths;
use crate::supervisor_service::{SupervisorService, SupervisorServiceConfig};
use crate::terminal_observer::{TerminalBinding, TerminalObserver, TerminalSnapshot};
use crate::workflow::{WorkflowService, WorkflowServiceSettings};
use crate::{CompatibilityLock, WriterError, WriterHealth, WriterWorker};
use vibemux_harness::{
    HarnessDetection, HarnessRefreshScope, HarnessRow, dispatch::route_config::DispatchCatalogEntry,
};
use vibemux_probe::{cache::DetectionCache, version_only::LauncherObservation};
#[path = "control_capabilities.rs"]
mod capabilities_ops;
#[path = "control_decision.rs"]
mod decision_ops;
#[path = "control_dsh_session.rs"]
mod dsh_session_ops;
#[path = "control_harness_dispatch.rs"]
mod harness_dispatch_ops;
#[path = "control_terminal.rs"]
mod terminal;
pub use crate::dsh_session::{
    DshSessionOpenRequest, DshSessionPollPage, DshSessionPollQuery, DshSessionPromptRequest,
    DshSessionRecord, DshSessionStatus,
};
#[path = "control_workflow.rs"]
mod workflow_ops;
pub use capabilities_ops::{
    CapabilityAccess, CapabilityCatalog, CapabilityOperation, CapabilityRuntime,
};
pub use decision_ops::{
    DECISION_ADVISE_DEADLINE, DecisionAdviseArgument, DecisionDispatchArgument, DecisionListQuery,
    DecisionLookup, DecisionPage, DecisionView,
};
pub use harness_dispatch_ops::{
    HARNESS_DISPATCH_PROBE_DEADLINE, HarnessDispatchLookup, HarnessDispatchOutputQuery,
    HarnessDispatchReceipt, HarnessDispatchStatus, HarnessDispatchTarget,
};
use vibemux_types::{
    TaskId,
    frontend::{
        FrontendEventsPage, FrontendEventsQuery, FrontendTaskDetail, FrontendTaskQuery,
        FrontendTasksPage, FrontendTasksQuery, MAX_FRONTEND_EVENT_PAGE, MAX_FRONTEND_TASKS,
    },
};
pub use workflow_ops::{
    WORKFLOW_QUALIFICATION_DEADLINE, WORKFLOW_SLOW_DEADLINE, WorkflowEvaluateArgument,
    WorkflowExportQuery, WorkflowIndexQuery, WorkflowLookup, WorkflowOperationLookup,
    WorkflowPrepareArgument, WorkflowPromptQuery, WorkflowReportsQuery, WorkflowSessionLookup,
    WorkflowShareArgument, WorkflowStartArgument,
};

pub const CONTROL_PROTOCOL_VERSION: u32 = CONTROL_PROTOCOL_V18;
/// V18 adds durable async goals, operation lookup, index and readiness.
/// Versions 12–17 belong to an incompatible, unmerged native-session branch.
pub const CONTROL_PROTOCOL_V18: u32 = 18;
/// V11 adds operator intake, follow-ups, and structured worker report reads.
pub const CONTROL_PROTOCOL_V11: u32 = 11;
/// V10 adds explicit operator contract-edit successor admission.
pub const CONTROL_PROTOCOL_V10: u32 = 10;
/// V9 adds explicit model-supervisor start and bounded supervisor status.
pub const CONTROL_PROTOCOL_V9: u32 = 9;
/// V8 adds the advisory decision operations (ADR 034 §11).
pub const CONTROL_PROTOCOL_V8: u32 = 8;
/// V7 adds DSH session operations (ADR 032); workflow operations retain V6.
pub const CONTROL_PROTOCOL_V7: u32 = 7;
/// V6 adds the dual-track workflow operations (ADR 031 §8).
pub const CONTROL_PROTOCOL_V6: u32 = 6;
/// V5 added harness request dispatch (ADR 029 §7).
pub const CONTROL_PROTOCOL_V5: u32 = 5;
/// V4 added the frontend queries and terminal operations.
pub const CONTROL_PROTOCOL_V4: u32 = 4;
pub const CONTROL_PROTOCOL_V3: u32 = 3;
/// V2 is grandfathered for `Health`/`PluginStatus` exactly like v1 is for
/// `Health`/`Shutdown`; the harness surface still requires v3.
pub const CONTROL_PROTOCOL_V2: u32 = 2;
pub const LEGACY_CONTROL_PROTOCOL_VERSION: u32 = 1;
/// The daemon executes no harness binaries itself; it consumes the trusted
/// `vibemux_probe` cache written by an explicit probe run. This keeps the
/// writer thread free of process spawns and reuses the probe's verified
/// `--version` detection instead of trusting a bare PATH hit. The actual
/// file name is owned by `vibemux_probe::cache::PROBE_CACHE_FILE_NAME`.
pub const MAX_CONTROL_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_DESCRIPTOR_BYTES: usize = 4 * 1024;
pub const CONTROL_DEADLINE: Duration = Duration::from_secs(10);
pub const DESCRIPTOR_FILE_NAME: &str = "control.json";
const PEER_CLOSE_DEADLINE: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlOperation {
    Health,
    PluginStatus,
    HarnessRefresh,
    HarnessSnapshot,
    HarnessSwitch,
    FrontendTasks,
    FrontendTask,
    FrontendEvents,
    TerminalInspect,
    TerminalLink,
    TerminalFocus,
    TerminalUnlink,
    HarnessDispatchCatalog,
    HarnessDispatchProbe,
    HarnessDispatchSubmit,
    HarnessDispatchStatus,
    HarnessDispatchOutput,
    HarnessDispatchCancel,
    DshSessionOpen,
    DshSessionPrompt,
    DshSessionPoll,
    DshSessionStatus,
    DshSessionCancel,
    DshSessionClose,
    WorkflowPrepare,
    WorkflowIntake,
    WorkflowFollowup,
    WorkflowReports,
    WorkflowSubmit,
    WorkflowOperation,
    WorkflowList,
    WorkflowReadiness,
    WorkflowQualify,
    WorkflowStart,
    WorkflowSupervisorStart,
    WorkflowSupervisorStatus,
    WorkflowContractEdit,
    WorkflowPlanningProfiles,
    WorkflowPlanRequest,
    WorkflowPlanningObservation,
    WorkflowStatus,
    WorkflowPause,
    WorkflowCancel,
    WorkflowExport,
    WorkflowSlots,
    WorkflowShare,
    WorkflowSessionInspect,
    WorkflowSessionPrompt,
    WorkflowSessionAttach,
    WorkflowPolicyVersions,
    WorkflowPolicyRollback,
    WorkflowPolicyEvaluate,
    WorkflowPurgeContent,
    DecisionAdvise,
    DecisionList,
    DecisionShow,
    DecisionDispatchSubmit,
    Capabilities,
    Shutdown,
}

impl ControlOperation {
    /// Minimum control protocol version each operation requires. Centralized
    /// table so both the dispatch (server) and the gating helpers (client)
    /// share one truth.
    #[must_use]
    pub const fn minimum_protocol_version(&self) -> u32 {
        match self {
            Self::TerminalInspect
            | Self::TerminalLink
            | Self::TerminalFocus
            | Self::TerminalUnlink => CONTROL_PROTOCOL_V4,
            Self::Health => 1,
            Self::Shutdown => 1,
            Self::PluginStatus => 2,
            Self::HarnessRefresh | Self::HarnessSnapshot | Self::HarnessSwitch => {
                CONTROL_PROTOCOL_V3
            }
            Self::FrontendTasks | Self::FrontendTask => CONTROL_PROTOCOL_V4,
            Self::HarnessDispatchCatalog
            | Self::HarnessDispatchProbe
            | Self::HarnessDispatchSubmit
            | Self::HarnessDispatchStatus
            | Self::HarnessDispatchOutput
            | Self::HarnessDispatchCancel => CONTROL_PROTOCOL_V5,
            Self::DshSessionOpen
            | Self::DshSessionPrompt
            | Self::DshSessionPoll
            | Self::DshSessionStatus
            | Self::DshSessionCancel
            | Self::DshSessionClose => CONTROL_PROTOCOL_V7,
            Self::WorkflowSupervisorStart | Self::WorkflowSupervisorStatus => CONTROL_PROTOCOL_V9,
            Self::WorkflowContractEdit
            | Self::WorkflowPlanningProfiles
            | Self::WorkflowPlanRequest
            | Self::WorkflowPlanningObservation => CONTROL_PROTOCOL_V10,
            Self::WorkflowSubmit
            | Self::WorkflowOperation
            | Self::WorkflowList
            | Self::WorkflowReadiness
            | Self::WorkflowQualify => CONTROL_PROTOCOL_V18,
            Self::WorkflowIntake | Self::WorkflowFollowup | Self::WorkflowReports => {
                CONTROL_PROTOCOL_V11
            }
            Self::WorkflowPrepare
            | Self::WorkflowStart
            | Self::WorkflowStatus
            | Self::WorkflowPause
            | Self::WorkflowCancel
            | Self::WorkflowExport
            | Self::WorkflowSlots
            | Self::WorkflowShare
            | Self::WorkflowSessionInspect
            | Self::WorkflowSessionPrompt
            | Self::WorkflowSessionAttach
            | Self::WorkflowPolicyVersions
            | Self::WorkflowPolicyRollback
            | Self::WorkflowPolicyEvaluate
            | Self::WorkflowPurgeContent => CONTROL_PROTOCOL_V6,
            Self::DecisionAdvise
            | Self::DecisionList
            | Self::DecisionShow
            | Self::DecisionDispatchSubmit => CONTROL_PROTOCOL_V8,
            Self::Capabilities => CONTROL_PROTOCOL_V10,
            Self::FrontendEvents => CONTROL_PROTOCOL_V10,
        }
    }

    /// Every operation this daemon dispatches, in declaration order.
    ///
    /// `Capabilities` is additive at v10: the descriptor version is unchanged,
    /// so v1-v10 clients keep connecting, and an older v10 daemon that does not
    /// know the variant rejects it as an invalid frame. Consumers must treat
    /// that rejection as "discovery unavailable" and fall back to the legacy
    /// read operations.
    pub const ALL: &'static [Self] = &[
        Self::Health,
        Self::PluginStatus,
        Self::HarnessRefresh,
        Self::HarnessSnapshot,
        Self::HarnessSwitch,
        Self::FrontendTasks,
        Self::FrontendTask,
        Self::FrontendEvents,
        Self::TerminalInspect,
        Self::TerminalLink,
        Self::TerminalFocus,
        Self::TerminalUnlink,
        Self::HarnessDispatchCatalog,
        Self::HarnessDispatchProbe,
        Self::HarnessDispatchSubmit,
        Self::HarnessDispatchStatus,
        Self::HarnessDispatchOutput,
        Self::HarnessDispatchCancel,
        Self::DshSessionOpen,
        Self::DshSessionPrompt,
        Self::DshSessionPoll,
        Self::DshSessionStatus,
        Self::DshSessionCancel,
        Self::DshSessionClose,
        Self::WorkflowPrepare,
        Self::WorkflowIntake,
        Self::WorkflowFollowup,
        Self::WorkflowReports,
        Self::WorkflowSubmit,
        Self::WorkflowOperation,
        Self::WorkflowList,
        Self::WorkflowReadiness,
        Self::WorkflowQualify,
        Self::WorkflowStart,
        Self::WorkflowSupervisorStart,
        Self::WorkflowSupervisorStatus,
        Self::WorkflowContractEdit,
        Self::WorkflowPlanningProfiles,
        Self::WorkflowPlanRequest,
        Self::WorkflowPlanningObservation,
        Self::WorkflowStatus,
        Self::WorkflowPause,
        Self::WorkflowCancel,
        Self::WorkflowExport,
        Self::WorkflowSlots,
        Self::WorkflowShare,
        Self::WorkflowSessionInspect,
        Self::WorkflowSessionPrompt,
        Self::WorkflowSessionAttach,
        Self::WorkflowPolicyVersions,
        Self::WorkflowPolicyEvaluate,
        Self::WorkflowPolicyRollback,
        Self::WorkflowPurgeContent,
        Self::DecisionAdvise,
        Self::DecisionList,
        Self::DecisionShow,
        Self::DecisionDispatchSubmit,
        Self::Capabilities,
        Self::Shutdown,
    ];

    /// The stable wire name from the serde representation.
    #[must_use]
    pub fn wire_name(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Read operations have no state effect. Anything that writes, starts a
    /// process, or changes a session is mutating; an unknown future variant
    /// therefore defaults to the safer `true`.
    #[must_use]
    pub const fn is_mutating(&self) -> bool {
        !matches!(
            self,
            Self::Health
                | Self::PluginStatus
                | Self::HarnessSnapshot
                | Self::FrontendTasks
                | Self::FrontendTask
                | Self::FrontendEvents
                | Self::TerminalInspect
                | Self::HarnessDispatchCatalog
                | Self::HarnessDispatchStatus
                | Self::HarnessDispatchOutput
                | Self::DshSessionPoll
                | Self::DshSessionStatus
                | Self::WorkflowReports
                | Self::WorkflowOperation
                | Self::WorkflowList
                | Self::WorkflowReadiness
                | Self::WorkflowStatus
                | Self::WorkflowSupervisorStatus
                | Self::WorkflowSlots
                | Self::WorkflowSessionInspect
                | Self::WorkflowPolicyVersions
                | Self::WorkflowPlanningProfiles
                | Self::WorkflowPlanningObservation
                | Self::DecisionList
                | Self::DecisionShow
                | Self::Capabilities
        )
    }

    /// The module that owns the handler. Exhaustive so a new operation must
    /// name its owner.
    #[must_use]
    pub const fn handler_group(&self) -> &'static str {
        match self {
            Self::Health
            | Self::PluginStatus
            | Self::HarnessRefresh
            | Self::HarnessSnapshot
            | Self::HarnessSwitch
            | Self::FrontendTasks
            | Self::FrontendTask
            | Self::FrontendEvents
            | Self::Capabilities
            | Self::Shutdown => "control",
            Self::TerminalInspect
            | Self::TerminalLink
            | Self::TerminalFocus
            | Self::TerminalUnlink => "control_terminal",
            Self::HarnessDispatchCatalog
            | Self::HarnessDispatchProbe
            | Self::HarnessDispatchSubmit
            | Self::HarnessDispatchStatus
            | Self::HarnessDispatchOutput
            | Self::HarnessDispatchCancel => "control_harness_dispatch",
            Self::DshSessionOpen
            | Self::DshSessionPrompt
            | Self::DshSessionPoll
            | Self::DshSessionStatus
            | Self::DshSessionCancel
            | Self::DshSessionClose => "control_dsh_session",
            Self::WorkflowPrepare
            | Self::WorkflowIntake
            | Self::WorkflowFollowup
            | Self::WorkflowReports
            | Self::WorkflowSubmit
            | Self::WorkflowOperation
            | Self::WorkflowList
            | Self::WorkflowReadiness
            | Self::WorkflowQualify
            | Self::WorkflowStart
            | Self::WorkflowSupervisorStart
            | Self::WorkflowSupervisorStatus
            | Self::WorkflowContractEdit
            | Self::WorkflowPlanningProfiles
            | Self::WorkflowPlanRequest
            | Self::WorkflowPlanningObservation
            | Self::WorkflowStatus
            | Self::WorkflowPause
            | Self::WorkflowCancel
            | Self::WorkflowExport
            | Self::WorkflowSlots
            | Self::WorkflowShare
            | Self::WorkflowSessionInspect
            | Self::WorkflowSessionPrompt
            | Self::WorkflowSessionAttach
            | Self::WorkflowPolicyVersions
            | Self::WorkflowPolicyRollback
            | Self::WorkflowPolicyEvaluate
            | Self::WorkflowPurgeContent => "control_workflow",
            Self::DecisionAdvise
            | Self::DecisionList
            | Self::DecisionShow
            | Self::DecisionDispatchSubmit => "control_decision",
        }
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest {
    pub version: u32,
    pub request_id: String,
    pub token: String,
    pub operation: ControlOperation,
    /// Optional operation argument (e.g. the harness name for
    /// `harness_switch`). Absent for parameterless operations; validated
    /// against the operation before dispatch. May carry a prompt, so it is
    /// redacted from `Debug`.
    #[serde(default)]
    pub argument: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DaemonHealth {
    pub healthy: bool,
    pub process_id: u32,
    pub store_schema_version: u32,
    pub queue_capacity: usize,
    #[serde(default)]
    pub queue_depth: usize,
    #[serde(default)]
    pub queue_high_watermark: usize,
    #[serde(default)]
    pub queue_saturated: bool,
}

impl DaemonHealth {
    fn from_writer(process_id: u32, writer: WriterHealth) -> Self {
        Self {
            healthy: writer.healthy,
            process_id,
            store_schema_version: writer.store_schema_version,
            queue_capacity: writer.queue_capacity,
            queue_depth: writer.queue_depth,
            queue_high_watermark: writer.queue_high_watermark,
            queue_saturated: writer.queue_saturated,
        }
    }
}

impl fmt::Debug for ControlRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ControlRequest")
            .field("version", &self.version)
            .field("request_id", &self.request_id)
            .field("token", &"[redacted]")
            .field("operation", &self.operation)
            .field("argument_bytes", &self.argument.as_ref().map(String::len))
            .finish()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "data")]
pub enum ControlPayload {
    TerminalSnapshot(TerminalSnapshot),
    TerminalBinding(TerminalBinding),
    TerminalFocused,
    TerminalUnlinked,
    Health(DaemonHealth),
    PluginStatus(Vec<PluginStatus>),
    HarnessSnapshot(Vec<HarnessRow>),
    HarnessSwitched {
        from: String,
        to: String,
    },
    FrontendTasks(FrontendTasksPage),
    FrontendTask(Option<FrontendTaskDetail>),
    /// Answer to the additive v10 paged event read.
    FrontendEvents(Box<FrontendEventsPage>),
    HarnessDispatchCatalog(Vec<DispatchCatalogEntry>),
    HarnessDispatchProbe(ProbeReport),
    HarnessDispatchReceipt(HarnessDispatchReceipt),
    /// Answer to both the status and the cancel operation.
    HarnessDispatchStatus(Box<HarnessDispatchStatus>),
    HarnessDispatchOutput(DispatchOutputPage),
    /// Answer to open, prompt, status, cancel, and close: the session's
    /// content-free status. `dsh_session_poll` is the only DSH answer that
    /// carries runtime content.
    DshSessionStatus(Box<DshSessionStatus>),
    DshSessionPoll(DshSessionPollPage),
    /// Answer to every workflow operation: the service's serialized view.
    Workflow(Box<serde_json::Value>),
    /// Answer to advise and show: the allowlisted decision view. A decided
    /// submission answers with `HarnessDispatchReceipt`.
    Decision(Box<DecisionView>),
    DecisionPage(DecisionPage),
    /// Answer to the additive v10 `capabilities` read.
    Capabilities(Box<CapabilityCatalog>),
    ShutdownAccepted,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ControlResponse {
    pub version: u32,
    pub request_id: String,
    pub payload: Option<ControlPayload>,
    pub error_code: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlEndpointKind {
    WindowsNamedPipe,
    UnixSocket,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ControlArtifactInfo {
    pub protocol_version: u32,
    pub process_id: u32,
    pub endpoint_kind: ControlEndpointKind,
}

impl ControlResponse {
    fn success(request_id: String, payload: ControlPayload) -> Self {
        Self {
            version: CONTROL_PROTOCOL_VERSION,
            request_id,
            payload: Some(payload),
            error_code: None,
        }
    }

    fn error(request_id: String, error: &ControlError) -> Self {
        Self {
            version: CONTROL_PROTOCOL_VERSION,
            request_id,
            payload: None,
            error_code: Some(error.code().to_string()),
        }
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ControlDescriptor {
    version: u32,
    process_id: u32,
    endpoint: String,
    token: String,
}

impl fmt::Debug for ControlDescriptor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ControlDescriptor")
            .field("version", &self.version)
            .field("process_id", &self.process_id)
            .field("endpoint", &self.endpoint)
            .field("token", &"[redacted]")
            .finish()
    }
}

pub struct ControlArtifactSnapshot {
    path: PathBuf,
    encoded: Vec<u8>,
    #[cfg(unix)]
    descriptor: ControlDescriptor,
    info: ControlArtifactInfo,
}

impl fmt::Debug for ControlArtifactSnapshot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ControlArtifactSnapshot")
            .field("info", &self.info)
            .field("endpoint", &"[redacted]")
            .field("token", &"[redacted]")
            .finish()
    }
}

impl ControlArtifactSnapshot {
    #[must_use]
    pub const fn info(&self) -> ControlArtifactInfo {
        self.info
    }

    #[must_use]
    pub fn binding_digest(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(b"vibemux-control-artifact-v1\0");
        hasher.update(&self.encoded);
        hasher.finalize().into()
    }

    pub fn remove_if_unchanged(&self) -> Result<(), ControlError> {
        self.require_unchanged()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;

            let socket_path = Path::new(&self.descriptor.endpoint);
            match std::fs::symlink_metadata(socket_path) {
                Ok(metadata) if metadata.file_type().is_socket() => {
                    self.require_unchanged()?;
                    std::fs::remove_file(socket_path)
                        .map_err(|_| ControlError::ArtifactCleanupFailed)?;
                }
                Ok(_) => return Err(ControlError::UnsafeArtifact),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(ControlError::ArtifactCleanupFailed),
            }
        }
        self.require_unchanged()?;
        std::fs::remove_file(&self.path).map_err(|_| ControlError::ArtifactCleanupFailed)
    }

    fn require_unchanged(&self) -> Result<(), ControlError> {
        let (encoded, _) = read_descriptor_with_bytes(&self.path)?;
        if encoded == self.encoded {
            Ok(())
        } else {
            Err(ControlError::ArtifactChanged)
        }
    }
}

pub fn inspect_control_artifact(
    path: &Path,
) -> Result<Option<ControlArtifactSnapshot>, ControlError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ControlError::DescriptorInvalid),
    }
    let (encoded, descriptor) = read_descriptor_with_bytes(path)?;
    let info = ControlArtifactInfo {
        protocol_version: descriptor.version,
        process_id: descriptor.process_id,
        endpoint_kind: endpoint_kind(&descriptor.endpoint),
    };
    Ok(Some(ControlArtifactSnapshot {
        path: path.to_path_buf(),
        encoded,
        #[cfg(unix)]
        descriptor,
        info,
    }))
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ControlError {
    #[error("local control descriptor already exists")]
    DescriptorExists,
    #[error("local control descriptor is invalid")]
    DescriptorInvalid,
    #[error("local control endpoint is unavailable")]
    EndpointUnavailable,
    #[error("local control frame exceeds the configured limit")]
    FrameTooLarge,
    #[error("local control frame is invalid")]
    InvalidFrame,
    #[error("local control request is invalid")]
    InvalidRequest,
    #[error("local control authentication failed")]
    Unauthorized,
    #[error("local control protocol version is unsupported")]
    UnsupportedVersion,
    #[error("local control authentication token could not be generated")]
    TokenUnavailable,
    #[error("local control runtime artifact path is unsafe")]
    UnsafeArtifact,
    #[error("local control runtime artifact changed after inspection")]
    ArtifactChanged,
    #[error("local control runtime artifact cleanup failed")]
    ArtifactCleanupFailed,
    #[error("local control runtime generation conflicts with legacy artifacts")]
    RuntimeGenerationConflict,
    #[error("daemon control runtime access policy is invalid")]
    ControlRuntimeSecurityInvalid,
    #[error("daemon writer operation failed: {code}")]
    Writer { code: String },
    #[error("daemon plugin operation failed: {code}")]
    Plugin { code: String },
    #[error("local control operation exceeded its deadline")]
    Deadline,
    #[error("local control server terminated unexpectedly")]
    ServerTerminated,
    #[error("local control peer returned an error: {code}")]
    Remote { code: String },
}

impl ControlError {
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::DescriptorExists => "control_descriptor_exists",
            Self::DescriptorInvalid => "control_descriptor_invalid",
            Self::EndpointUnavailable => "control_endpoint_unavailable",
            Self::FrameTooLarge => "control_frame_too_large",
            Self::InvalidFrame => "control_invalid_frame",
            Self::InvalidRequest => "control_invalid_request",
            Self::Unauthorized => "control_unauthorized",
            Self::UnsupportedVersion => "control_unsupported_version",
            Self::TokenUnavailable => "control_token_unavailable",
            Self::UnsafeArtifact => "control_artifact_unsafe_path",
            Self::ArtifactChanged => "control_artifact_changed",
            Self::ArtifactCleanupFailed => "control_artifact_cleanup_failed",
            Self::RuntimeGenerationConflict => "control_runtime_generation_conflict",
            // String-identical to `DaemonPathError::ControlRuntimeSecurityInvalid`
            // so clients see one code for one condition regardless of which
            // layer caught it (issue #7).
            Self::ControlRuntimeSecurityInvalid => "daemon_control_runtime_security_invalid",
            Self::Writer { code } | Self::Plugin { code } | Self::Remote { code } => code,
            Self::Deadline => "control_deadline_exceeded",
            Self::ServerTerminated => "control_server_terminated",
        }
    }
}

impl From<WriterError> for ControlError {
    fn from(error: WriterError) -> Self {
        Self::Writer {
            code: error.code().to_string(),
        }
    }
}

impl From<PluginRegistryError> for ControlError {
    fn from(error: PluginRegistryError) -> Self {
        Self::Plugin {
            code: error.code().to_string(),
        }
    }
}

struct DescriptorGuard {
    path: PathBuf,
    descriptor: ControlDescriptor,
}

impl DescriptorGuard {
    fn publish(path: &Path, descriptor: ControlDescriptor) -> Result<Self, ControlError> {
        let encoded =
            serde_json::to_vec(&descriptor).map_err(|_| ControlError::DescriptorInvalid)?;
        if encoded.len() > MAX_DESCRIPTOR_BYTES {
            return Err(ControlError::DescriptorInvalid);
        }

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                ControlError::DescriptorExists
            } else {
                ControlError::EndpointUnavailable
            }
        })?;
        if file
            .write_all(&encoded)
            .and_then(|()| file.flush())
            .and_then(|()| file.sync_all())
            .is_err()
        {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(ControlError::EndpointUnavailable);
        }

        Ok(Self {
            path: path.to_path_buf(),
            descriptor,
        })
    }
}

impl Drop for DescriptorGuard {
    fn drop(&mut self) {
        let matches = read_descriptor(&self.path)
            .ok()
            .is_some_and(|current| current == self.descriptor);
        if matches {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(unix)]
struct SocketPathGuard {
    path: PathBuf,
    owner: Option<(PathBuf, ControlDescriptor)>,
}

#[cfg(unix)]
impl SocketPathGuard {
    fn unpublished(path: PathBuf) -> Self {
        Self { path, owner: None }
    }

    fn bind_owner(&mut self, descriptor_path: PathBuf, descriptor: ControlDescriptor) {
        self.owner = Some((descriptor_path, descriptor));
    }
}

#[cfg(unix)]
impl Drop for SocketPathGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::FileTypeExt;

        let is_socket = std::fs::symlink_metadata(&self.path)
            .ok()
            .is_some_and(|metadata| metadata.file_type().is_socket());
        let owner_matches = self
            .owner
            .as_ref()
            .is_none_or(|(descriptor_path, descriptor)| {
                read_descriptor(descriptor_path)
                    .ok()
                    .is_some_and(|current| current == *descriptor)
            });
        if is_socket && owner_matches {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

struct ServerState {
    terminal: TerminalObserver,
    /// Harness dispatch (ADR 029), reached by the Control v5 operations;
    /// its attempts are joined at shutdown.
    dispatch: HarnessDispatchService,
    /// DSH session (ADR 032), reached by the Control v7 operations. At most
    /// one live session per project; joined at shutdown so no vendor process
    /// outlives the daemon.
    dsh: DshSessionService,
    /// The dual-track workflow service (ADR 031), reached by the Control
    /// v6 operations; its coordinators stop before dispatch shuts down.
    workflow: WorkflowService,
    /// Advisory decisions (ADR 034), reached by the Control v8 operations.
    /// Owns no background work: a peer exchange belongs to its request.
    decision: DecisionService,
    writer: Mutex<Option<WriterWorker>>,
    plugins: PluginStatusReader,
    process_id: u32,
    token: String,
    probe_cache_path: PathBuf,
}

pub struct DaemonControlServer {
    descriptor_path: PathBuf,
    writer_lock_path: PathBuf,
    task: Option<JoinHandle<Result<(), ControlError>>>,
    stop: tokio::sync::watch::Sender<bool>,
    a2a_base_url: Option<String>,
    a2a_grpc_base_url: Option<String>,
}

impl DaemonControlServer {
    pub async fn start_for_paths(
        paths: &crate::process::DaemonPaths,
    ) -> Result<Self, ControlError> {
        Self::start_for_paths_with_plugins(paths, PluginStartup::default()).await
    }

    pub async fn start_for_paths_with_plugins(
        paths: &crate::process::DaemonPaths,
        plugins: PluginStartup,
    ) -> Result<Self, ControlError> {
        paths
            .validate_daemon_start()
            .map_err(|_| ControlError::RuntimeGenerationConflict)?;
        Self::start_with_writer_locks(
            paths.database_path(),
            paths.runtime_dir(),
            paths.writer_lock_path(),
            paths
                .has_distinct_legacy_runtime()
                .then(|| paths.legacy_writer_lock_path()),
            plugins,
            None,
            paths.probe_cache_path(),
            Some(execution_settings_for(paths)),
            Some(paths),
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }

    /// Explicit trusted startup configuration; never called from status IPC.
    pub async fn start_with_plugins(
        database_path: &Path,
        runtime_dir: &Path,
        plugins: PluginStartup,
    ) -> Result<Self, ControlError> {
        let writer_lock_path = crate::writer_lock_path_for_database(database_path);
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        let probe_cache_path = crate::process::probe_cache_path_for_state_dir(state_dir);
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            &writer_lock_path,
            None,
            plugins,
            None,
            probe_cache_path,
            None,
            None,
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }

    pub async fn start(database_path: &Path, runtime_dir: &Path) -> Result<Self, ControlError> {
        let writer_lock_path = crate::writer_lock_path_for_database(database_path);
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        let probe_cache_path = crate::process::probe_cache_path_for_state_dir(state_dir);
        Self::start_with_writer_lock(
            database_path,
            runtime_dir,
            &writer_lock_path,
            probe_cache_path,
        )
        .await
    }

    pub async fn start_with_writer_lock(
        database_path: &Path,
        runtime_dir: &Path,
        writer_lock_path: &Path,
        probe_cache_path: PathBuf,
    ) -> Result<Self, ControlError> {
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            writer_lock_path,
            None,
            PluginStartup::default(),
            None,
            probe_cache_path,
            None,
            None,
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }

    pub async fn start_with_writer_and_compatibility_lock(
        database_path: &Path,
        runtime_dir: &Path,
        writer_lock_path: &Path,
        compatibility_lock_path: &Path,
        probe_cache_path: PathBuf,
    ) -> Result<Self, ControlError> {
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            writer_lock_path,
            Some(compatibility_lock_path),
            PluginStartup::default(),
            None,
            probe_cache_path,
            None,
            None,
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }

    /// Like [`Self::start`] with a harness dispatch service configured from
    /// `settings`, so tests reach Control v5 dispatch without the trusted
    /// project layout.
    #[cfg(feature = "test_helpers")]
    pub async fn start_with_dispatch(
        database_path: &Path,
        runtime_dir: &Path,
        settings: DispatchServiceSettings,
    ) -> Result<Self, ControlError> {
        let writer_lock_path = crate::writer_lock_path_for_database(database_path);
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        let probe_cache_path = crate::process::probe_cache_path_for_state_dir(state_dir);
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            &writer_lock_path,
            None,
            PluginStartup::default(),
            None,
            probe_cache_path,
            Some(ExecutionSettings {
                dispatch: settings,
                workflow: None,
                decision: None,
            }),
            None,
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }

    /// Like [`Self::start_with_dispatch`] with the workflow service
    /// configured too, so tests reach Control v6 without the trusted
    /// project layout.
    #[cfg(feature = "test_helpers")]
    pub async fn start_with_execution(
        database_path: &Path,
        runtime_dir: &Path,
        settings: ExecutionSettings,
    ) -> Result<Self, ControlError> {
        let writer_lock_path = crate::writer_lock_path_for_database(database_path);
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        let probe_cache_path = crate::process::probe_cache_path_for_state_dir(state_dir);
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            &writer_lock_path,
            None,
            PluginStartup::default(),
            None,
            probe_cache_path,
            Some(settings),
            None,
            None,
        )
        .await
    }

    /// Fixture execution is available only to a harness that owns registered worker images.
    #[cfg(feature = "test_helpers")]
    pub async fn start_with_fixture_execution(
        database_path: &Path,
        runtime_dir: &Path,
        settings: ExecutionSettings,
        guard: vibemux_harness::dispatch::fixture_guard::FixtureLaunchGuard,
    ) -> Result<Self, ControlError> {
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            &crate::writer_lock_path_for_database(database_path),
            None,
            PluginStartup::default(),
            None,
            crate::process::probe_cache_path_for_state_dir(state_dir),
            Some(settings),
            None,
            Some(FixtureExecution {
                guard,
                models: None,
            }),
        )
        .await
    }

    #[cfg(feature = "test_helpers")]
    pub async fn start_with_model_fixture_execution(
        database_path: &Path,
        runtime_dir: &Path,
        settings: ExecutionSettings,
        guard: vibemux_harness::dispatch::fixture_guard::FixtureLaunchGuard,
        models: std::sync::Arc<dyn crate::workflow::model_compiler::WorkflowModelGatewayFactory>,
    ) -> Result<Self, ControlError> {
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?;
        Self::start_with_writer_locks(
            database_path,
            runtime_dir,
            &crate::writer_lock_path_for_database(database_path),
            None,
            PluginStartup::default(),
            None,
            crate::process::probe_cache_path_for_state_dir(state_dir),
            Some(settings),
            None,
            Some(FixtureExecution {
                guard,
                models: Some(models),
            }),
        )
        .await
    }

    pub async fn start_for_paths_with_supervisor(
        paths: &crate::process::DaemonPaths,
        plugins: PluginStartup,
        supervisor: SupervisorServiceConfig,
    ) -> Result<Self, ControlError> {
        let configured_root = std::fs::canonicalize(&supervisor.supervisor.project_root)
            .map_err(|_| ControlError::InvalidRequest)?;
        if configured_root != paths.project_root() {
            return Err(ControlError::InvalidRequest);
        }
        paths
            .validate_daemon_start()
            .map_err(|_| ControlError::RuntimeGenerationConflict)?;
        Self::start_with_writer_locks(
            paths.database_path(),
            paths.runtime_dir(),
            paths.writer_lock_path(),
            paths
                .has_distinct_legacy_runtime()
                .then(|| paths.legacy_writer_lock_path()),
            plugins,
            Some(supervisor),
            paths.probe_cache_path(),
            Some(execution_settings_for(paths)),
            Some(paths),
            #[cfg(feature = "test_helpers")]
            None,
        )
        .await
    }
}

/// One phase of the two-phase trusted-start ACL verification (ADR 025):
/// run `verify` on a cloned `DaemonPaths` through `spawn_blocking` and,
/// when it fails (or its join panics - unverifiable means invalid), take
/// the writer from `writer`, join it via [`join_writer`], and fail
/// closed with [`ControlError::ControlRuntimeSecurityInvalid`]. On success
/// the writer is left in place for the caller's next step. `security ==
/// None` (raw test-tempdir constructors) skips the phase entirely.
#[cfg(windows)]
async fn verify_control_phase(
    security: Option<&crate::process::DaemonPaths>,
    writer: &mut Option<WriterWorker>,
    verify: fn(&crate::process::DaemonPaths) -> Result<(), crate::process::DaemonPathError>,
) -> Result<(), ControlError> {
    let Some(paths) = security else {
        return Ok(());
    };
    // Clone for the `'static` closure: `spawn_blocking` cannot hold the
    // caller's borrow across the task boundary, and `DaemonPaths` is a
    // cheap value type.
    let paths = paths.clone();
    let verified = tokio::task::spawn_blocking(move || verify(&paths).is_ok())
        .await
        .unwrap_or(false);
    if !verified {
        let _ = join_writer(writer.take()).await;
        return Err(ControlError::ControlRuntimeSecurityInvalid);
    }
    Ok(())
}

/// Trusted inputs of the execution services one daemon start owns.
#[derive(Clone, Debug)]
pub struct ExecutionSettings {
    pub dispatch: DispatchServiceSettings,
    /// `None` leaves the workflow service unconfigured.
    pub workflow: Option<WorkflowServiceSettings>,
    /// `None` leaves decisions unconfigured.
    pub decision: Option<DecisionServiceSettings>,
}

#[cfg(feature = "test_helpers")]
struct FixtureExecution {
    guard: vibemux_harness::dispatch::fixture_guard::FixtureLaunchGuard,
    models:
        Option<std::sync::Arc<dyn crate::workflow::model_compiler::WorkflowModelGatewayFactory>>,
}

/// Production execution inputs: the operator route and workflow configs
/// live in the validated state directory.
fn execution_settings_for(paths: &crate::process::DaemonPaths) -> ExecutionSettings {
    ExecutionSettings {
        dispatch: DispatchServiceSettings::for_project(paths.project_root(), paths.state_dir()),
        workflow: Some(WorkflowServiceSettings::for_project(
            paths.project_root(),
            paths.state_dir(),
        )),
        decision: Some(DecisionServiceSettings::for_project(paths.state_dir())),
    }
}

/// The execution services one daemon start owns.
struct ExecutionServices {
    dispatch: HarnessDispatchService,
    workflow: WorkflowService,
    decision: DecisionService,
}

/// Harness dispatch (ADR 029), the workflow service (ADR 031), and the
/// decision service (ADR 034) for one daemon start. Without settings (the
/// raw constructors) all are unconfigured. The workflow and decision
/// services start after dispatch: they pin the dispatch routes they use.
async fn start_execution(
    writer: &WriterWorker,
    settings: Option<ExecutionSettings>,
    #[cfg(feature = "test_helpers")] fixture_execution: Option<FixtureExecution>,
) -> Result<ExecutionServices, WriterError> {
    let handle = writer.handle()?;
    #[cfg(feature = "test_helpers")]
    let (fixture_guard, model_factory) = fixture_execution
        .map(|fixture| (Some(fixture.guard), fixture.models))
        .unwrap_or((None, None));
    let (dispatch_settings, workflow_settings, decision_settings) = match settings {
        Some(settings) => (
            Some(settings.dispatch),
            settings.workflow,
            settings.decision,
        ),
        None => (None, None, None),
    };
    let dispatch = match dispatch_settings {
        Some(settings) => {
            #[cfg(feature = "test_helpers")]
            if let Some(guard) = fixture_guard {
                HarnessDispatchService::start_with_fixture_guard(handle.clone(), settings, guard)
                    .await
            } else {
                HarnessDispatchService::start(handle.clone(), settings).await
            }
            #[cfg(not(feature = "test_helpers"))]
            HarnessDispatchService::start(handle.clone(), settings).await
        }
        None => HarnessDispatchService::unconfigured(handle.clone()),
    };
    let workflow = match workflow_settings {
        Some(settings) => WorkflowService::start(handle.clone(), dispatch.clone(), settings).await,
        None => WorkflowService::unconfigured(handle.clone(), dispatch.clone()),
    };
    #[cfg(feature = "test_helpers")]
    let workflow = match model_factory {
        Some(factory) => workflow
            .with_model_factory(factory)
            .map_err(|_| WriterError::Store {
                code: "workflow_internal".into(),
            })?,
        None => workflow,
    };
    let decision = match decision_settings {
        Some(settings) => DecisionService::start(handle, dispatch.clone(), settings).await,
        None => DecisionService::unconfigured(handle, dispatch.clone()),
    };
    Ok(ExecutionServices {
        dispatch,
        workflow,
        decision,
    })
}

/// The last step of a clean trusted Windows shutdown, after the writer is
/// joined and the descriptor removed: release the empty runtime leaf, THEN
/// the compatibility lock that made this generation the leaf's only owner.
/// The leaf is released only while that lock still carries this
/// generation's nonce, so no other generation can have created or be using
/// it. Without a held compatibility lock nothing is released.
#[cfg(windows)]
fn release_owned_runtime_dir(
    paths: Option<&DaemonPaths>,
    compatibility_lock: Option<CompatibilityLock>,
) {
    #[cfg(feature = "test_helpers")]
    if let Some(paths) = paths {
        test_hooks::wait_at_leaf_release(paths.runtime_dir());
    }
    let owned = compatibility_lock
        .as_ref()
        .is_some_and(CompatibilityLock::is_held);
    if let Some(paths) = paths.filter(|_| owned) {
        paths.release_runtime_dir();
    }
    drop(compatibility_lock);
}

/// Test-only pause point in a clean trusted Windows shutdown, right before
/// the leaf release (after the writer join and the descriptor removal), so
/// a test can run a concurrent start inside that window deterministically.
/// A gate is keyed by its runtime leaf, so parallel tests never share one.
#[cfg(all(windows, feature = "test_helpers"))]
pub mod test_hooks {
    use std::{
        path::{Path, PathBuf},
        sync::{Mutex, PoisonError, mpsc},
        time::Duration,
    };

    /// A paused shutdown continues on its own after this, so a broken
    /// test cannot hang the runtime.
    const PAUSE_DEADLINE: Duration = Duration::from_secs(30);

    type ArmedGate = (PathBuf, mpsc::Sender<()>, mpsc::Receiver<()>);

    static ARMED_GATES: Mutex<Vec<ArmedGate>> = Mutex::new(Vec::new());

    /// Held by the test. Dropping it (or [`Self::proceed`]) lets the
    /// paused shutdown continue.
    pub struct LeafReleaseGate {
        reached: mpsc::Receiver<()>,
        proceed: mpsc::Sender<()>,
    }

    impl LeafReleaseGate {
        /// Blocks until the shutdown of the gated leaf reaches the pause
        /// point; `false` when it does not within `deadline`.
        #[must_use]
        pub fn wait_until_reached(&self, deadline: Duration) -> bool {
            self.reached.recv_timeout(deadline).is_ok()
        }

        pub fn proceed(self) {
            let _ = self.proceed.send(());
        }
    }

    /// Arm a one-shot pause for the next clean shutdown that releases
    /// `runtime_dir`.
    #[must_use]
    pub fn pause_before_leaf_release(runtime_dir: &Path) -> LeafReleaseGate {
        let (reached_sender, reached) = mpsc::channel();
        let (proceed, proceed_receiver) = mpsc::channel();
        ARMED_GATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((runtime_dir.to_path_buf(), reached_sender, proceed_receiver));
        LeafReleaseGate { reached, proceed }
    }

    pub(super) fn wait_at_leaf_release(runtime_dir: &Path) {
        let armed = {
            let mut gates = ARMED_GATES.lock().unwrap_or_else(PoisonError::into_inner);
            gates
                .iter()
                .position(|(gated, _, _)| gated == runtime_dir)
                .map(|index| gates.swap_remove(index))
        };
        if let Some((_, reached, proceed)) = armed {
            let _ = reached.send(());
            let _ = proceed.recv_timeout(PAUSE_DEADLINE);
        }
    }
}

/// Join the writer worker so the lifecycle locks are removed
/// deterministically before a failed start returns; `WriterWorker::Drop`
/// would only try_send a signal and detach, leaving stale locks behind.
/// The join runs through `spawn_blocking` because it blocks on a thread.
#[cfg(windows)]
async fn join_writer(writer: Option<WriterWorker>) {
    if let Some(writer) = writer {
        let _ = tokio::task::spawn_blocking(move || writer.shutdown()).await;
    }
}

impl DaemonControlServer {
    /// `security` is the trusted-path context (`Some` only from the
    /// `start_for_paths*` constructors, which are reached after
    /// `DaemonPaths::ensure_runtime_dir` validated the project layout).
    /// On Windows it triggers the fail-closed two-phase re-verification of
    /// the control-runtime ACL surface (ADR 020/025, issues #7/#8): see
    /// `DaemonPaths::verify_control_pre_publish` (phase 1, before the
    /// token-bearing descriptor exists) and
    /// `DaemonPaths::verify_control_descriptor_acl` (phase 2, after
    /// publication). Raw-path constructors pass `None` because their
    /// runtime directories (often plain test tempdirs) are not part of the
    /// protected surface.
    ///
    /// Lock order: a distinct compatibility lock is acquired first, then the
    /// runtime leaf is created and canonicalized, then the writer acquires
    /// the primary lock inside it. Shutdown reverses that: writer joined
    /// (primary lock removed), descriptor removed, leaf released (trusted
    /// Windows starts only), compatibility lock removed.
    #[allow(clippy::too_many_arguments)] // nine params is the honest signature of a trusted start
    async fn start_with_writer_locks(
        database_path: &Path,
        runtime_dir: &Path,
        writer_lock_path: &Path,
        compatibility_lock_path: Option<&Path>,
        plugins: PluginStartup,
        supervisor: Option<SupervisorServiceConfig>,
        probe_cache_path: PathBuf,
        execution: Option<ExecutionSettings>,
        security: Option<&crate::process::DaemonPaths>,
        #[cfg(feature = "test_helpers")] fixture_execution: Option<FixtureExecution>,
    ) -> Result<Self, ControlError> {
        plugins.validate()?;
        // `.vibemux/` is the project state dir; its parent is the project
        // root. The trusted constructors hand the real `DaemonPaths` in, so
        // the derivation only affects raw-path constructors (tests), where DSH
        // stays unconfigured and every DSH operation fails closed.
        let state_dir = database_path
            .parent()
            .ok_or(ControlError::EndpointUnavailable)?
            .to_path_buf();
        let project_root = security
            .map(|paths| paths.project_root().to_path_buf())
            .or_else(|| state_dir.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| state_dir.clone());
        // A live or crashed daemon's descriptor is still reported ahead of
        // its locks. This read-only probe creates and removes nothing; the
        // check under the compatibility lock below is authoritative.
        if runtime_dir.join(DESCRIPTOR_FILE_NAME).exists() {
            return Err(ControlError::DescriptorExists);
        }
        // Leaf ownership is generation-bound: only the holder of the
        // project's compatibility lock may create, validate, or remove the
        // runtime leaf, so a shutting-down generation can never remove a
        // leaf this start is using. A held lock fails the start with
        // `writer_lock_held` before the leaf is touched.
        let compatibility_lock =
            match compatibility_lock_path.filter(|path| *path != writer_lock_path) {
                Some(path) => {
                    let path = path.to_path_buf();
                    Some(
                        tokio::task::spawn_blocking(move || CompatibilityLock::acquire(&path))
                            .await
                            .map_err(|_| ControlError::ServerTerminated)??,
                    )
                }
                None => None,
            };
        std::fs::create_dir_all(runtime_dir).map_err(|_| ControlError::EndpointUnavailable)?;
        let runtime_dir =
            std::fs::canonicalize(runtime_dir).map_err(|_| ControlError::EndpointUnavailable)?;
        let descriptor_path = runtime_dir.join(DESCRIPTOR_FILE_NAME);
        if descriptor_path.exists() {
            return Err(ControlError::DescriptorExists);
        }
        let database_path = database_path.to_path_buf();
        let writer_lock_path = writer_lock_path.to_path_buf();
        let endpoint = endpoint_name(&runtime_dir);
        // Generate the token BEFORE starting the writer: this keeps the
        // fallible step outside the writer-ownership window, so a failure
        // here can never strand a started worker behind a `?` early return
        // (`WriterWorker::Drop` detaches instead of joining and would leave
        // the lifecycle locks behind).
        let token = control_token()?;
        let writer_compatibility_lock = compatibility_lock.clone();
        let writer = tokio::task::spawn_blocking(move || match writer_compatibility_lock {
            Some(lock) => WriterWorker::start_with_held_compatibility_lock(
                &database_path,
                &writer_lock_path,
                lock,
            ),
            None => WriterWorker::start_with_lock_path(&database_path, &writer_lock_path),
        })
        .await
        .map_err(|_| ControlError::ServerTerminated)??;
        let writer_lock_path = writer.lock_path().to_path_buf();
        let descriptor = ControlDescriptor {
            version: CONTROL_PROTOCOL_VERSION,
            process_id: std::process::id(),
            endpoint: endpoint.clone(),
            token,
        };

        #[cfg(windows)]
        {
            // ADR 020/025, issues #7/#8: the ACL marker is a contents-only
            // idempotency record, so a valid fast path in
            // `ensure_runtime_dir` proves nothing about the CURRENT ACLs.
            // Trusted starts therefore re-verify in two phases around the
            // descriptor publication - see
            // `DaemonPaths::verify_control_pre_publish` and
            // `DaemonPaths::verify_control_descriptor_acl` for the surfaces
            // and ordering rationale. EVERY failure path in this branch
            // joins the writer through `join_writer`:
            // `WriterWorker::shutdown` JOINS the worker thread so the
            // lifecycle locks are removed deterministically, while `Drop`
            // would only try_send a signal and detach, leaving stale locks
            // behind. The verifications and shutdowns run through
            // `spawn_blocking` because LSA/filesystem reads and a thread
            // join are blocking work; a join panic counts as a
            // verification failure: unverifiable means invalid.
            let mut writer = Some(writer);
            // PHASE 1: root/leaf/marker/writer.lock BEFORE the token-bearing
            // descriptor exists.
            verify_control_phase(
                security,
                &mut writer,
                DaemonPaths::verify_control_pre_publish,
            )
            .await?;
            let listener = match windows_server_options(true).create(&endpoint) {
                Ok(listener) => listener,
                Err(_) => {
                    let _ = join_writer(writer.take()).await;
                    return Err(ControlError::EndpointUnavailable);
                }
            };
            let descriptor_guard =
                match DescriptorGuard::publish(&descriptor_path, descriptor.clone()) {
                    Ok(guard) => guard,
                    Err(error) => {
                        let _ = join_writer(writer.take()).await;
                        return Err(error);
                    }
                };
            // PHASE 2: the just-published descriptor (the writer lock was
            // verified by phase 1 and nothing between the phases rewrites
            // it).
            verify_control_phase(
                security,
                &mut writer,
                DaemonPaths::verify_control_descriptor_acl,
            )
            .await?;
            let mut registry = match PluginRegistry::new(plugins.registry_config.clone()) {
                Ok(registry) => registry,
                Err(error) => {
                    let _ = join_writer(writer.take()).await;
                    return Err(error.into());
                }
            };
            for (config, policy) in plugins.registrations {
                if let Err(error) = registry.register(config, policy) {
                    let _ = registry.shutdown().await;
                    // Same writer-shutdown rule as every other failure path
                    // in this branch: join the worker, never detach it.
                    let _ = join_writer(writer.take()).await;
                    return Err(error.into());
                }
            }
            let Some(writer) = writer else {
                // Unreachable in practice: every path above that takes the
                // writer returns early, so a healthy start still owns it.
                return Err(ControlError::ServerTerminated);
            };
            let services = match start_execution(
                &writer,
                execution,
                #[cfg(feature = "test_helpers")]
                fixture_execution,
            )
            .await
            {
                Ok(services) => services,
                Err(error) => {
                    let _ = registry.shutdown().await;
                    let _ = join_writer(Some(writer)).await;
                    return Err(ControlError::Writer {
                        code: error.code().to_string(),
                    });
                }
            };
            let supervisor = match supervisor {
                Some(config) => {
                    let handle = match writer.handle() {
                        Ok(handle) => handle,
                        Err(error) => {
                            let _ = registry.shutdown().await;
                            let _ = join_writer(Some(writer)).await;
                            return Err(ControlError::Plugin {
                                code: error.code().to_string(),
                            });
                        }
                    };
                    match SupervisorService::start(handle, config).await {
                        Ok(service) => Some(service),
                        Err(error) => {
                            let _ = registry.shutdown().await;
                            let _ = join_writer(Some(writer)).await;
                            return Err(ControlError::Plugin {
                                code: error.code().to_string(),
                            });
                        }
                    }
                }
                None => None,
            };
            let a2a_base_url = supervisor
                .as_ref()
                .map(|service| service.base_url().to_string());
            let a2a_grpc_base_url = supervisor.as_ref().map(SupervisorService::grpc_base_url);
            // DSH is opt-in: the service reads `.vibemux/dsh_session.json` only
            // when an operation asks for it, so an unconfigured project pays
            // nothing and every DSH operation fails closed.
            let dsh_service = DshSessionService::new(&project_root, &state_dir);
            let (stop, stop_receiver) = tokio::sync::watch::channel(false);
            let state = Arc::new(ServerState {
                terminal: TerminalObserver::new(registry.request_client()),
                dispatch: services.dispatch,
                dsh: dsh_service,
                workflow: services.workflow,
                decision: services.decision,
                writer: Mutex::new(Some(writer)),
                plugins: registry.status_reader(),
                process_id: descriptor.process_id,
                token: descriptor.token,
                probe_cache_path: probe_cache_path.clone(),
            });
            // Only a trusted start owns the protected per-project leaf;
            // raw-path constructors run in arbitrary directories.
            let runtime_owner = security.cloned();
            let task = tokio::spawn(async move {
                let result = serve_owned(
                    run_server(listener, endpoint, state.clone()),
                    state,
                    registry,
                    stop_receiver,
                    supervisor,
                )
                .await;
                // The descriptor goes first (owner-matched), then the leaf it
                // lived in, then the compatibility lock that owned the leaf.
                // `serve_owned` has already joined the writer, which removed
                // the writer lock. Any shutdown error keeps the leaf for
                // diagnosis. The release is best-effort and reports nothing
                // (see `release_runtime_dir`). A join error (a panic, or
                // cancellation by a shutting-down runtime) is contained here:
                // it must not turn a clean shutdown into an error. Either way
                // the closure drops the compatibility lock last.
                drop(descriptor_guard);
                let release_owner = runtime_owner.filter(|_| result.is_ok());
                let _ = tokio::task::spawn_blocking(move || {
                    release_owned_runtime_dir(release_owner.as_ref(), compatibility_lock);
                })
                .await;
                result
            });
            return Ok(Self {
                descriptor_path,
                writer_lock_path,
                task: Some(task),
                stop,
                a2a_base_url,
                a2a_grpc_base_url,
            });
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            use tokio::net::UnixListener;

            // The ACL re-verification is Windows-only (ADR 020); keep the
            // parameter honest on unix without changing behavior.
            let _ = security;
            let socket_path = PathBuf::from(&endpoint);
            let listener =
                UnixListener::bind(&socket_path).map_err(|_| ControlError::EndpointUnavailable)?;
            // The socket lives in the shared system temp dir; restrict it to
            // the owner like the 0600 descriptor. Every frame still requires
            // the descriptor-held token, so this is hygiene, not the boundary.
            if std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))
                .is_err()
            {
                let _ = std::fs::remove_file(&socket_path);
                return Err(ControlError::EndpointUnavailable);
            }
            let mut socket_guard = SocketPathGuard::unpublished(socket_path);
            let descriptor_guard = DescriptorGuard::publish(&descriptor_path, descriptor.clone())?;
            socket_guard.bind_owner(descriptor_path.clone(), descriptor.clone());
            let mut registry = PluginRegistry::new(plugins.registry_config.clone())?;
            for (config, policy) in plugins.registrations {
                if let Err(error) = registry.register(config, policy) {
                    let _ = registry.shutdown().await;
                    // Join the writer (deterministic lifecycle-lock removal)
                    // instead of letting WriterWorker::Drop detach it.
                    let _ = tokio::task::spawn_blocking(move || writer.shutdown()).await;
                    return Err(error.into());
                }
            }
            let services = match start_execution(
                &writer,
                execution,
                #[cfg(feature = "test_helpers")]
                fixture_execution,
            )
            .await
            {
                Ok(services) => services,
                Err(error) => {
                    let _ = registry.shutdown().await;
                    let _ = tokio::task::spawn_blocking(move || writer.shutdown()).await;
                    return Err(ControlError::Writer {
                        code: error.code().to_string(),
                    });
                }
            };
            let supervisor = match supervisor {
                Some(config) => match SupervisorService::start(writer.handle()?, config).await {
                    Ok(service) => Some(service),
                    Err(error) => {
                        let _ = registry.shutdown().await;
                        let _ = tokio::task::spawn_blocking(move || writer.shutdown()).await;
                        return Err(ControlError::Plugin {
                            code: error.code().to_string(),
                        });
                    }
                },
                None => None,
            };
            let a2a_base_url = supervisor
                .as_ref()
                .map(|service| service.base_url().to_string());
            let a2a_grpc_base_url = supervisor.as_ref().map(SupervisorService::grpc_base_url);
            // DSH is opt-in: the service reads `.vibemux/dsh_session.json` only
            // when an operation asks for it, so an unconfigured project pays
            // nothing and every DSH operation fails closed.
            let dsh_service = DshSessionService::new(&project_root, &state_dir);
            let (stop, stop_receiver) = tokio::sync::watch::channel(false);
            let state = Arc::new(ServerState {
                terminal: TerminalObserver::new(registry.request_client()),
                dispatch: services.dispatch,
                dsh: dsh_service,
                workflow: services.workflow,
                decision: services.decision,
                writer: Mutex::new(Some(writer)),
                plugins: registry.status_reader(),
                process_id: descriptor.process_id,
                token: descriptor.token,
                probe_cache_path: probe_cache_path.clone(),
            });
            let task = tokio::spawn(async move {
                // Declared first, so it is dropped last.
                let _compatibility_lock = compatibility_lock;
                let _descriptor_guard = descriptor_guard;
                let _socket_guard = socket_guard;
                serve_owned(
                    run_server(listener, state.clone()),
                    state,
                    registry,
                    stop_receiver,
                    supervisor,
                )
                .await
            });
            return Ok(Self {
                descriptor_path,
                writer_lock_path,
                task: Some(task),
                stop,
                a2a_base_url,
                a2a_grpc_base_url,
            });
        }

        #[allow(unreachable_code)]
        Err(ControlError::EndpointUnavailable)
    }

    #[must_use]
    pub fn a2a_base_url(&self) -> Option<&str> {
        self.a2a_base_url.as_deref()
    }

    #[must_use]
    pub fn a2a_grpc_base_url(&self) -> Option<&str> {
        self.a2a_grpc_base_url.as_deref()
    }

    pub fn descriptor_path(&self) -> &Path {
        &self.descriptor_path
    }

    #[must_use]
    pub fn writer_lock_path(&self) -> &Path {
        &self.writer_lock_path
    }

    pub async fn shutdown(mut self) -> Result<(), ControlError> {
        self.stop.send_replace(true);
        self.join().await
    }

    pub async fn wait(mut self) -> Result<(), ControlError> {
        self.join().await
    }

    async fn join(&mut self) -> Result<(), ControlError> {
        // Keep ownership during await: cancellation drops Self and signals stop.
        let task = self.task.as_mut().ok_or(ControlError::ServerTerminated)?;
        let result = task.await.map_err(|_| ControlError::ServerTerminated)?;
        self.task.take();
        result
    }
}

impl Drop for DaemonControlServer {
    fn drop(&mut self) {
        // Never abort the owner while it is reaping children. Explicit wait/shutdown
        // joins cleanup; Drop is a cancellation signal, not a completion receipt.
        self.stop.send_replace(true);
    }
}

async fn serve_owned(
    server: impl std::future::Future<Output = Result<(), ControlError>>,
    state: Arc<ServerState>,
    mut registry: PluginRegistry,
    mut stop: tokio::sync::watch::Receiver<bool>,
    supervisor: Option<SupervisorService>,
) -> Result<(), ControlError> {
    let mut server = Box::pin(server);
    let result = tokio::select! {
        biased;
        _ = stop.changed() => Ok(()),
        result = &mut server => result,
    };
    // An external decision peer is killed and reaped while the connection
    // task that started it still runs; dropping the server afterwards aborts
    // the remaining connection tasks.
    state.decision.shutdown().await;
    drop(server);
    // Workflow coordinators stop first, then dispatch attempts end: both
    // finish through the writer. Cancellation of running turns starts
    // before the coordinators are awaited so none waits out a long turn.
    state.workflow.begin_shutdown();
    state.dispatch.begin_shutdown();
    state.workflow.shutdown().await;
    state.dispatch.shutdown().await;
    // Then the DSH runtime, so no vendor process outlives the daemon and its
    // exit is observed before the writer's state is finalized.
    let dsh_result = state
        .dsh
        .shutdown()
        .await
        .map_err(|error| ControlError::Remote {
            code: error.code().to_string(),
        });
    // Signal all plugins together, join their cleanup, then release the one writer.
    let supervisor_result = match supervisor {
        Some(service) => service
            .shutdown()
            .await
            .map_err(|error| ControlError::Plugin {
                code: error.code().to_string(),
            }),
        None => Ok(()),
    };
    let plugins_result = registry.shutdown().await.map_err(ControlError::from);
    let writer_result = shutdown_writer(state).await;
    result
        .and(dsh_result)
        .and(supervisor_result)
        .and(plugins_result)
        .and(writer_result)
}

#[derive(Clone, Debug)]
pub struct ControlClient {
    descriptor: ControlDescriptor,
}

/// Non-secret identity of one daemon runtime generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ControlGeneration {
    pub version: u32,
    pub process_id: u32,
    pub endpoint: String,
}

impl ControlClient {
    /// Compare runtime generations without exposing endpoint or bearer material.
    #[must_use]
    pub fn same_generation(&self, other: &Self) -> bool {
        self.descriptor == other.descriptor
    }

    /// Non-secret runtime identity (protocol version, daemon pid, endpoint).
    ///
    /// Lets a long-lived client notice that the daemon behind the descriptor
    /// was replaced — and therefore that its cached security verification no
    /// longer applies — without re-reading or comparing the bearer token. The
    /// endpoint is a local IPC name, never a credential.
    #[must_use]
    pub fn generation(&self) -> ControlGeneration {
        ControlGeneration {
            version: self.descriptor.version,
            process_id: self.descriptor.process_id,
            endpoint: self.descriptor.endpoint.clone(),
        }
    }

    pub fn from_descriptor(path: &Path) -> Result<Self, ControlError> {
        let descriptor = read_descriptor(path)?;
        if !supported_control_version(descriptor.version) {
            return Err(ControlError::UnsupportedVersion);
        }
        Ok(Self { descriptor })
    }

    pub async fn health(&self) -> Result<DaemonHealth, ControlError> {
        self.health_with_deadline(CONTROL_DEADLINE).await
    }

    pub async fn health_with_deadline(
        &self,
        deadline: Duration,
    ) -> Result<DaemonHealth, ControlError> {
        match self.request(ControlOperation::Health, deadline).await? {
            ControlPayload::Health(health) => Ok(health),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn plugin_status(&self) -> Result<Vec<PluginStatus>, ControlError> {
        if self.descriptor.version < ControlOperation::PluginStatus.minimum_protocol_version() {
            return Err(ControlError::UnsupportedVersion);
        }
        match self
            .request(ControlOperation::PluginStatus, CONTROL_DEADLINE)
            .await?
        {
            ControlPayload::PluginStatus(statuses) => Ok(statuses),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn shutdown(&self) -> Result<(), ControlError> {
        self.shutdown_with_deadline(CONTROL_DEADLINE).await
    }

    pub async fn shutdown_with_deadline(&self, deadline: Duration) -> Result<(), ControlError> {
        match self.request(ControlOperation::Shutdown, deadline).await? {
            ControlPayload::ShutdownAccepted => Ok(()),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    fn require_operation(&self, operation: ControlOperation) -> Result<(), ControlError> {
        if self.descriptor.version < operation.minimum_protocol_version() {
            return Err(ControlError::UnsupportedVersion);
        }
        Ok(())
    }

    pub async fn harness_refresh(&self) -> Result<Vec<HarnessRow>, ControlError> {
        self.require_operation(ControlOperation::HarnessRefresh)?;
        match self
            .request(ControlOperation::HarnessRefresh, CONTROL_DEADLINE)
            .await?
        {
            ControlPayload::HarnessSnapshot(rows) => Ok(rows),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn harness_snapshot(&self) -> Result<Vec<HarnessRow>, ControlError> {
        self.require_operation(ControlOperation::HarnessSnapshot)?;
        match self
            .request(ControlOperation::HarnessSnapshot, CONTROL_DEADLINE)
            .await?
        {
            ControlPayload::HarnessSnapshot(rows) => Ok(rows),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn harness_switch(&self, name: &str) -> Result<(String, String), ControlError> {
        self.require_operation(ControlOperation::HarnessSwitch)?;
        match self
            .request_with_argument(
                ControlOperation::HarnessSwitch,
                Some(name.to_string()),
                CONTROL_DEADLINE,
            )
            .await?
        {
            ControlPayload::HarnessSwitched { from, to } => Ok((from, to)),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn frontend_tasks(
        &self,
        query: FrontendTasksQuery,
    ) -> Result<FrontendTasksPage, ControlError> {
        self.require_operation(ControlOperation::FrontendTasks)?;
        if query.limit == 0 || query.limit > MAX_FRONTEND_TASKS {
            return Err(ControlError::InvalidRequest);
        }
        let argument = serde_json::to_string(&query).map_err(|_| ControlError::InvalidRequest)?;
        match self
            .request_with_argument(
                ControlOperation::FrontendTasks,
                Some(argument),
                CONTROL_DEADLINE,
            )
            .await?
        {
            ControlPayload::FrontendTasks(page) => Ok(page),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn frontend_task(
        &self,
        task_id: TaskId,
    ) -> Result<Option<FrontendTaskDetail>, ControlError> {
        self.require_operation(ControlOperation::FrontendTask)?;
        let argument = serde_json::to_string(&FrontendTaskQuery { task_id })
            .map_err(|_| ControlError::InvalidRequest)?;
        match self
            .request_with_argument(
                ControlOperation::FrontendTask,
                Some(argument),
                CONTROL_DEADLINE,
            )
            .await?
        {
            ControlPayload::FrontendTask(detail) => Ok(detail),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn frontend_events(
        &self,
        query: FrontendEventsQuery,
    ) -> Result<FrontendEventsPage, ControlError> {
        self.require_operation(ControlOperation::FrontendEvents)?;
        if query.limit == 0 || query.limit > MAX_FRONTEND_EVENT_PAGE {
            return Err(ControlError::InvalidRequest);
        }
        let argument = serde_json::to_string(&query).map_err(|_| ControlError::InvalidRequest)?;
        match self
            .request_with_argument(
                ControlOperation::FrontendEvents,
                Some(argument),
                CONTROL_DEADLINE,
            )
            .await?
        {
            ControlPayload::FrontendEvents(page) => Ok(*page),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    pub async fn capabilities(&self) -> Result<CapabilityCatalog, ControlError> {
        self.require_operation(ControlOperation::Capabilities)?;
        match self
            .request(ControlOperation::Capabilities, CONTROL_DEADLINE)
            .await?
        {
            ControlPayload::Capabilities(catalog) => Ok(*catalog),
            _ => Err(ControlError::InvalidFrame),
        }
    }

    async fn request(
        &self,
        operation: ControlOperation,
        deadline: Duration,
    ) -> Result<ControlPayload, ControlError> {
        self.request_with_argument(operation, None, deadline).await
    }

    async fn request_with_argument(
        &self,
        operation: ControlOperation,
        argument: Option<String>,
        deadline: Duration,
    ) -> Result<ControlPayload, ControlError> {
        self.request_raw_with_deadline(
            ControlRequest {
                version: self.descriptor.version,
                request_id: Uuid::new_v4().to_string(),
                token: self.descriptor.token.clone(),
                operation,
                argument,
            },
            deadline,
        )
        .await
    }

    #[cfg(test)]
    async fn request_raw(&self, request: ControlRequest) -> Result<ControlPayload, ControlError> {
        self.request_raw_with_deadline(request, CONTROL_DEADLINE)
            .await
    }

    async fn request_raw_with_deadline(
        &self,
        request: ControlRequest,
        deadline: Duration,
    ) -> Result<ControlPayload, ControlError> {
        let response = timeout(
            deadline,
            request_over_local_transport(&self.descriptor.endpoint, &request, deadline),
        )
        .await
        .map_err(|_| ControlError::Deadline)??;
        if response.version != request.version {
            return Err(ControlError::UnsupportedVersion);
        }
        if response.request_id != request.request_id {
            return Err(ControlError::InvalidFrame);
        }
        if let Some(code) = response.error_code {
            return Err(remote_error(code));
        }
        response.payload.ok_or(ControlError::InvalidFrame)
    }
}

async fn handle_connection<S>(stream: &mut S, state: Arc<ServerState>) -> bool
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let request = match timeout(CONTROL_DEADLINE, read_frame::<ControlRequest, _>(stream)).await {
        Ok(Ok(request)) => request,
        Ok(Err(error)) => {
            send_response(stream, &ControlResponse::error(String::new(), &error)).await;
            return false;
        }
        Err(_) => {
            send_response(
                stream,
                &ControlResponse::error(String::new(), &ControlError::Deadline),
            )
            .await;
            return false;
        }
    };
    if !constant_time_token_eq(&state.token, &request.token) {
        let mut response = ControlResponse::error(request.request_id, &ControlError::Unauthorized);
        response.version = request.version;
        send_response(stream, &response).await;
        return false;
    }
    if !valid_request_id(&request.request_id) {
        let mut response =
            ControlResponse::error(request.request_id, &ControlError::InvalidRequest);
        response.version = request.version;
        send_response(stream, &response).await;
        return false;
    }
    if !supported_control_version(request.version)
        || request.version < request.operation.minimum_protocol_version()
    {
        let mut response =
            ControlResponse::error(request.request_id, &ControlError::UnsupportedVersion);
        response.version = request.version;
        send_response(stream, &response).await;
        return false;
    }

    let request_id = request.request_id;
    let (mut response, should_shutdown) = match request.operation {
        operation @ (ControlOperation::TerminalInspect
        | ControlOperation::TerminalLink
        | ControlOperation::TerminalFocus
        | ControlOperation::TerminalUnlink) => {
            let result = terminal::dispatch(state, operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        operation @ (ControlOperation::HarnessDispatchCatalog
        | ControlOperation::HarnessDispatchProbe
        | ControlOperation::HarnessDispatchSubmit
        | ControlOperation::HarnessDispatchStatus
        | ControlOperation::HarnessDispatchOutput
        | ControlOperation::HarnessDispatchCancel) => {
            let result = harness_dispatch_ops::dispatch(&state, operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        operation @ (ControlOperation::DshSessionOpen
        | ControlOperation::DshSessionPrompt
        | ControlOperation::DshSessionPoll
        | ControlOperation::DshSessionStatus
        | ControlOperation::DshSessionCancel
        | ControlOperation::DshSessionClose) => {
            let result = dsh_session_ops::dispatch(&state.dsh, operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        operation @ (ControlOperation::WorkflowPrepare
        | ControlOperation::WorkflowIntake
        | ControlOperation::WorkflowFollowup
        | ControlOperation::WorkflowReports
        | ControlOperation::WorkflowSubmit
        | ControlOperation::WorkflowOperation
        | ControlOperation::WorkflowList
        | ControlOperation::WorkflowReadiness
        | ControlOperation::WorkflowQualify
        | ControlOperation::WorkflowStart
        | ControlOperation::WorkflowSupervisorStart
        | ControlOperation::WorkflowSupervisorStatus
        | ControlOperation::WorkflowContractEdit
        | ControlOperation::WorkflowPlanningProfiles
        | ControlOperation::WorkflowPlanRequest
        | ControlOperation::WorkflowPlanningObservation
        | ControlOperation::WorkflowStatus
        | ControlOperation::WorkflowPause
        | ControlOperation::WorkflowCancel
        | ControlOperation::WorkflowExport
        | ControlOperation::WorkflowSlots
        | ControlOperation::WorkflowShare
        | ControlOperation::WorkflowSessionInspect
        | ControlOperation::WorkflowSessionPrompt
        | ControlOperation::WorkflowSessionAttach
        | ControlOperation::WorkflowPolicyVersions
        | ControlOperation::WorkflowPolicyRollback
        | ControlOperation::WorkflowPolicyEvaluate
        | ControlOperation::WorkflowPurgeContent) => {
            let result = workflow_ops::dispatch(&state, operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        operation @ (ControlOperation::DecisionAdvise
        | ControlOperation::DecisionList
        | ControlOperation::DecisionShow
        | ControlOperation::DecisionDispatchSubmit) => {
            let result = decision_ops::dispatch(&state.decision, operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        ControlOperation::Health => match writer_health(state).await {
            Ok(health) => (
                ControlResponse::success(request_id, ControlPayload::Health(health)),
                false,
            ),
            Err(error) => (ControlResponse::error(request_id, &error), false),
        },
        ControlOperation::PluginStatus => (
            ControlResponse::success(
                request_id,
                ControlPayload::PluginStatus(state.plugins.statuses()),
            ),
            false,
        ),
        ControlOperation::HarnessRefresh => match harness_refresh(state.clone()).await {
            Ok(rows) => (
                ControlResponse::success(request_id, ControlPayload::HarnessSnapshot(rows)),
                false,
            ),
            Err(error) => (ControlResponse::error(request_id, &error), false),
        },
        ControlOperation::HarnessSnapshot => match harness_snapshot(state.clone()).await {
            Ok(rows) => (
                ControlResponse::success(request_id, ControlPayload::HarnessSnapshot(rows)),
                false,
            ),
            Err(error) => (ControlResponse::error(request_id, &error), false),
        },
        ControlOperation::HarnessSwitch => {
            let Some(name) = request.argument.as_deref() else {
                let response = ControlResponse::error(request_id, &ControlError::InvalidRequest);
                send_response(stream, &response).await;
                return false;
            };
            match harness_switch(state.clone(), name).await {
                Ok((from, to)) => (
                    ControlResponse::success(
                        request_id,
                        ControlPayload::HarnessSwitched { from, to },
                    ),
                    false,
                ),
                Err(error) => (ControlResponse::error(request_id, &error), false),
            }
        }
        ControlOperation::FrontendTasks => {
            let query = request
                .argument
                .as_deref()
                .and_then(|argument| serde_json::from_str::<FrontendTasksQuery>(argument).ok())
                .filter(|query| query.limit > 0 && query.limit <= MAX_FRONTEND_TASKS);
            match query {
                Some(query) => match frontend_tasks(state.clone(), query).await {
                    Ok(page) => (
                        ControlResponse::success(request_id, ControlPayload::FrontendTasks(page)),
                        false,
                    ),
                    Err(error) => (ControlResponse::error(request_id, &error), false),
                },
                None => (
                    ControlResponse::error(request_id, &ControlError::InvalidRequest),
                    false,
                ),
            }
        }
        ControlOperation::FrontendTask => {
            let query = request
                .argument
                .as_deref()
                .and_then(|argument| serde_json::from_str::<FrontendTaskQuery>(argument).ok());
            match query {
                Some(query) => match frontend_task(state.clone(), query.task_id).await {
                    Ok(detail) => (
                        ControlResponse::success(request_id, ControlPayload::FrontendTask(detail)),
                        false,
                    ),
                    Err(error) => (ControlResponse::error(request_id, &error), false),
                },
                None => (
                    ControlResponse::error(request_id, &ControlError::InvalidRequest),
                    false,
                ),
            }
        }
        ControlOperation::FrontendEvents => {
            let query = request
                .argument
                .as_deref()
                .and_then(|argument| serde_json::from_str::<FrontendEventsQuery>(argument).ok())
                .filter(|query| query.limit > 0 && query.limit <= MAX_FRONTEND_EVENT_PAGE);
            match query {
                Some(query) => match frontend_events(state.clone(), query).await {
                    Ok(page) => (
                        ControlResponse::success(
                            request_id,
                            ControlPayload::FrontendEvents(Box::new(page)),
                        ),
                        false,
                    ),
                    Err(error) => (ControlResponse::error(request_id, &error), false),
                },
                None => (
                    ControlResponse::error(request_id, &ControlError::InvalidRequest),
                    false,
                ),
            }
        }
        // Acceptance only. The owner joins plugins before releasing the writer.
        // Dispatch and decision-peer cancellation start now, so a connection
        // waiting on a probe or an external decision ends before the server
        // drains connections.
        ControlOperation::Capabilities => {
            let result =
                capabilities_ops::dispatch(&state, request.operation, request.argument).await;
            (
                match result {
                    Ok(payload) => ControlResponse::success(request_id, payload),
                    Err(error) => ControlResponse::error(request_id, &error),
                },
                false,
            )
        }
        ControlOperation::Shutdown => {
            state.workflow.begin_shutdown();
            state.dispatch.begin_shutdown();
            state.decision.begin_shutdown();
            (
                ControlResponse::success(request_id, ControlPayload::ShutdownAccepted),
                true,
            )
        }
    };
    response.version = request.version;
    send_response(stream, &response).await;
    should_shutdown
}

async fn send_response<S>(stream: &mut S, response: &ControlResponse)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if matches!(
        timeout(CONTROL_DEADLINE, write_frame(stream, response)).await,
        Ok(Ok(()))
    ) {
        let mut peer_data = [0_u8; 1];
        let _ = timeout(PEER_CLOSE_DEADLINE, stream.read(&mut peer_data)).await;
    }
}

async fn writer_health(state: Arc<ServerState>) -> Result<DaemonHealth, ControlError> {
    let process_id = state.process_id;
    let writer_health = tokio::task::spawn_blocking(move || {
        let guard = state
            .writer
            .lock()
            .map_err(|_| ControlError::ServerTerminated)?;
        guard
            .as_ref()
            .ok_or(ControlError::ServerTerminated)?
            .health()
            .map_err(ControlError::from)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)??;
    Ok(DaemonHealth::from_writer(process_id, writer_health))
}

async fn shutdown_writer(state: Arc<ServerState>) -> Result<(), ControlError> {
    tokio::task::spawn_blocking(move || {
        let writer = {
            let mut guard = state
                .writer
                .lock()
                .map_err(|_| ControlError::ServerTerminated)?;
            guard.take().ok_or(ControlError::ServerTerminated)?
        };
        writer.shutdown().map_err(ControlError::from)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

/// Read the trusted probe cache and build per-harness detection inputs.
/// The cache is written by an explicit `vibemux_probe --write-cache` run;
/// the hardened cache reader rejects missing/unsafe/oversized/invalid files
/// before any trust is granted, and only `verified` launcher states count as
/// detected (a bare PATH hit never does). A single agent's invalid
/// version/path DEGRADES that agent to `detected = false` (fail-closed) and
/// never aborts the whole refresh, so one bad row cannot block the daemon
/// from committing the rest.
fn load_probe_detections(
    path: &Path,
) -> Result<
    (
        HarnessRefreshScope,
        std::collections::BTreeMap<String, HarnessDetection>,
    ),
    ControlError,
> {
    let cache = vibemux_probe::cache::read_detection_cache(path).map_err(|error| match error {
        vibemux_probe::cache::CacheError::Missing => ControlError::Remote {
            code: "harness_probe_cache_missing".to_string(),
        },
        vibemux_probe::cache::CacheError::UnsafeArtifact => ControlError::UnsafeArtifact,
        vibemux_probe::cache::CacheError::TooLarge => ControlError::InvalidRequest,
        vibemux_probe::cache::CacheError::Invalid => ControlError::InvalidRequest,
        vibemux_probe::cache::CacheError::Io => ControlError::InvalidRequest,
    })?;
    let (scope, observations) = match cache {
        DetectionCache::Full(report) => (
            HarnessRefreshScope::Full,
            report
                .agents
                .into_iter()
                .map(|agent| LauncherObservation {
                    agent: agent.agent,
                    launcher_state: agent.launcher_state,
                    launcher: agent.launcher,
                    path: agent.path,
                    version: agent.version,
                })
                .collect(),
        ),
        DetectionCache::VersionOnly(report) => {
            (HarnessRefreshScope::ObservedOnly, vec![report.observation])
        }
    };
    let mut detections = std::collections::BTreeMap::new();
    for observation in observations {
        // Fail-closed: one bad agent row degrades only itself.
        let detection = vibemux_harness::detection_from_probe(
            observation.launcher_state,
            observation.launcher,
            observation.version.as_deref(),
            observation.path.as_deref(),
        )
        .unwrap_or(HarnessDetection {
            detected: false,
            path: None,
            launcher: None,
            version: None,
        });
        detections.insert(observation.agent.command_name().to_string(), detection);
    }
    Ok((scope, detections))
}

async fn harness_refresh(state: Arc<ServerState>) -> Result<Vec<HarnessRow>, ControlError> {
    let probe_cache_path = state.probe_cache_path.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<HarnessRow>, ControlError> {
        let (scope, detections) = load_probe_detections(&probe_cache_path)?;
        let writer = {
            let guard = state
                .writer
                .lock()
                .map_err(|_| ControlError::ServerTerminated)?;
            guard
                .as_ref()
                .ok_or(ControlError::ServerTerminated)?
                .handle()?
        };
        // ONE writer round-trip: the snapshot outcome carries the
        // registry, the persisted config, and the canonical payload, so the
        // listing rows are built locally without a second commit or a
        // second harness_config read.
        let idempotency_key = format!("harness-probe-{}", Uuid::new_v4());
        let outcome =
            writer.commit_scoped_harness_snapshot(detections, iso_now(), idempotency_key, scope)?;
        Ok(vibemux_harness::build_rows_from_registry(
            &outcome.registry,
            &outcome.config,
        ))
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

async fn harness_snapshot(state: Arc<ServerState>) -> Result<Vec<HarnessRow>, ControlError> {
    tokio::task::spawn_blocking(move || -> Result<Vec<HarnessRow>, ControlError> {
        let writer = {
            let guard = state
                .writer
                .lock()
                .map_err(|_| ControlError::ServerTerminated)?;
            guard
                .as_ref()
                .ok_or(ControlError::ServerTerminated)?
                .handle()?
        };
        // Cached reads: derive rows from the persisted registry/config via
        // build_rows_from_registry (no synthetic detections payload).
        Ok(writer.harness_rows()?)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

async fn frontend_tasks(
    state: Arc<ServerState>,
    query: FrontendTasksQuery,
) -> Result<FrontendTasksPage, ControlError> {
    tokio::task::spawn_blocking(move || {
        let writer = state
            .writer
            .lock()
            .map_err(|_| ControlError::ServerTerminated)?
            .as_ref()
            .ok_or(ControlError::ServerTerminated)?
            .handle()?;
        writer.frontend_tasks(query).map_err(ControlError::from)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

async fn frontend_task(
    state: Arc<ServerState>,
    task_id: TaskId,
) -> Result<Option<FrontendTaskDetail>, ControlError> {
    tokio::task::spawn_blocking(move || {
        let writer = state
            .writer
            .lock()
            .map_err(|_| ControlError::ServerTerminated)?
            .as_ref()
            .ok_or(ControlError::ServerTerminated)?
            .handle()?;
        writer.frontend_task(task_id).map_err(ControlError::from)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

async fn frontend_events(
    state: Arc<ServerState>,
    query: FrontendEventsQuery,
) -> Result<FrontendEventsPage, ControlError> {
    tokio::task::spawn_blocking(move || {
        let writer = state
            .writer
            .lock()
            .map_err(|_| ControlError::ServerTerminated)?
            .as_ref()
            .ok_or(ControlError::ServerTerminated)?
            .handle()?;
        writer.frontend_events(query).map_err(ControlError::from)
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

async fn harness_switch(
    state: Arc<ServerState>,
    name: &str,
) -> Result<(String, String), ControlError> {
    let name = name.to_string();
    tokio::task::spawn_blocking(move || -> Result<(String, String), ControlError> {
        let writer = {
            let guard = state
                .writer
                .lock()
                .map_err(|_| ControlError::ServerTerminated)?;
            guard
                .as_ref()
                .ok_or(ControlError::ServerTerminated)?
                .handle()?
        };
        // ONE writer round-trip: the outcome carries the canonical
        // `(from, to)` pair read inside the same transaction as the
        // switch insert, so concurrent switches cannot both report
        // `from = none`.
        let idempotency_key = format!("harness-switch-{}", Uuid::new_v4());
        let outcome = writer.commit_harness_switch(name.clone(), idempotency_key)?;
        Ok((outcome.from, outcome.to))
    })
    .await
    .map_err(|_| ControlError::ServerTerminated)?
}

fn iso_now() -> String {
    let now = time::OffsetDateTime::now_utc();
    now.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

#[cfg(windows)]
async fn run_server(
    mut listener: tokio::net::windows::named_pipe::NamedPipeServer,
    endpoint: String,
    state: Arc<ServerState>,
) -> Result<(), ControlError> {
    let mut connections = tokio::task::JoinSet::new();
    let (shutdown_request, mut shutdown_requested) = tokio::sync::watch::channel(false);
    let result = loop {
        tokio::select! {
            biased;
            _ = shutdown_requested.changed() => break Ok(()),
            connected = listener.connect() => {
                connected.map_err(|_| ControlError::EndpointUnavailable)?;
                // Hand the connected instance to its own task and create the
                // next pipe instance immediately: a slow or idle client must
                // not stall health checks and other control traffic.
                let mut connection = listener;
                listener = windows_server_options(false)
                    .create(&endpoint)
                    .map_err(|_| ControlError::EndpointUnavailable)?;
                let connection_state = Arc::clone(&state);
                let shutdown_request = shutdown_request.clone();
                connections.spawn(async move {
                    if handle_connection(&mut connection, connection_state).await {
                        shutdown_request.send_replace(true);
                    }
                });
            }
        }
    };
    // Graceful shutdown: drain in-flight requests before the writer closes.
    // An external stop cancels this future and aborts the tasks instead.
    while connections.join_next().await.is_some() {}
    result
}

#[cfg(windows)]
fn windows_server_options(first_instance: bool) -> tokio::net::windows::named_pipe::ServerOptions {
    use tokio::net::windows::named_pipe::ServerOptions;

    let mut options = ServerOptions::new();
    // The server always holds one listening instance and each in-flight
    // connection holds another; 16 bounds concurrent control clients while
    // leaving headroom above the JoinSet drain window.
    options
        .first_pipe_instance(first_instance)
        .reject_remote_clients(true)
        .max_instances(16);
    options
}

#[cfg(unix)]
async fn run_server(
    listener: tokio::net::UnixListener,
    state: Arc<ServerState>,
) -> Result<(), ControlError> {
    let mut connections = tokio::task::JoinSet::new();
    let (shutdown_request, mut shutdown_requested) = tokio::sync::watch::channel(false);
    let result = loop {
        tokio::select! {
            biased;
            _ = shutdown_requested.changed() => break Ok(()),
            accepted = listener.accept() => {
                let (mut stream, _) =
                    accepted.map_err(|_| ControlError::EndpointUnavailable)?;
                // Each connection is handled in its own task so one slow or
                // idle client cannot stall health checks and other traffic.
                let connection_state = Arc::clone(&state);
                let shutdown_request = shutdown_request.clone();
                connections.spawn(async move {
                    if handle_connection(&mut stream, connection_state).await {
                        shutdown_request.send_replace(true);
                    }
                });
            }
        }
    };
    // Graceful shutdown: drain in-flight requests before the writer closes.
    // An external stop cancels this future and aborts the tasks instead.
    while connections.join_next().await.is_some() {}
    result
}

#[cfg(windows)]
async fn request_over_local_transport(
    endpoint: &str,
    request: &ControlRequest,
    deadline: Duration,
) -> Result<ControlResponse, ControlError> {
    use tokio::net::windows::named_pipe::ClientOptions;

    let deadline = Instant::now() + deadline;
    let mut client = loop {
        match ClientOptions::new().open(endpoint) {
            Ok(client) => break client,
            Err(error)
                if matches!(error.raw_os_error(), Some(2 | 231)) && Instant::now() < deadline =>
            {
                sleep(Duration::from_millis(10)).await;
            }
            Err(_) => return Err(ControlError::EndpointUnavailable),
        }
    };
    write_frame(&mut client, request).await?;
    read_frame(&mut client).await
}

#[cfg(unix)]
async fn request_over_local_transport(
    endpoint: &str,
    request: &ControlRequest,
    _deadline: Duration,
) -> Result<ControlResponse, ControlError> {
    let mut stream = tokio::net::UnixStream::connect(endpoint)
        .await
        .map_err(|_| ControlError::EndpointUnavailable)?;
    write_frame(&mut stream, request).await?;
    read_frame(&mut stream).await
}

async fn read_frame<T, S>(stream: &mut S) -> Result<T, ControlError>
where
    T: DeserializeOwned,
    S: AsyncRead + Unpin,
{
    let mut prefix = [0_u8; 4];
    stream
        .read_exact(&mut prefix)
        .await
        .map_err(|_| ControlError::InvalidFrame)?;
    let length = u32::from_be_bytes(prefix) as usize;
    if length == 0 {
        return Err(ControlError::InvalidFrame);
    }
    if length > MAX_CONTROL_FRAME_BYTES {
        return Err(ControlError::FrameTooLarge);
    }
    let mut encoded = vec![0_u8; length];
    stream
        .read_exact(&mut encoded)
        .await
        .map_err(|_| ControlError::InvalidFrame)?;
    serde_json::from_slice(&encoded).map_err(|_| ControlError::InvalidFrame)
}

async fn write_frame<T, S>(stream: &mut S, value: &T) -> Result<(), ControlError>
where
    T: Serialize,
    S: AsyncWrite + Unpin,
{
    let encoded = serde_json::to_vec(value).map_err(|_| ControlError::InvalidFrame)?;
    if encoded.is_empty() || encoded.len() > MAX_CONTROL_FRAME_BYTES {
        return Err(ControlError::FrameTooLarge);
    }
    let length = u32::try_from(encoded.len()).map_err(|_| ControlError::FrameTooLarge)?;
    stream
        .write_all(&length.to_be_bytes())
        .await
        .map_err(|_| ControlError::EndpointUnavailable)?;
    stream
        .write_all(&encoded)
        .await
        .map_err(|_| ControlError::EndpointUnavailable)?;
    stream
        .flush()
        .await
        .map_err(|_| ControlError::EndpointUnavailable)
}

fn read_descriptor(path: &Path) -> Result<ControlDescriptor, ControlError> {
    read_descriptor_with_bytes(path).map(|(_, descriptor)| descriptor)
}

fn read_descriptor_with_bytes(path: &Path) -> Result<(Vec<u8>, ControlDescriptor), ControlError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| ControlError::DescriptorInvalid)?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(ControlError::UnsafeArtifact);
    }
    if metadata.len() == 0 || metadata.len() > MAX_DESCRIPTOR_BYTES as u64 {
        return Err(ControlError::DescriptorInvalid);
    }
    let file = File::open(path).map_err(|_| ControlError::DescriptorInvalid)?;
    let mut encoded = Vec::new();
    file.take((MAX_DESCRIPTOR_BYTES + 1) as u64)
        .read_to_end(&mut encoded)
        .map_err(|_| ControlError::DescriptorInvalid)?;
    if encoded.is_empty() || encoded.len() > MAX_DESCRIPTOR_BYTES {
        return Err(ControlError::DescriptorInvalid);
    }
    let descriptor: ControlDescriptor =
        serde_json::from_slice(&encoded).map_err(|_| ControlError::DescriptorInvalid)?;
    validate_descriptor(&descriptor)?;
    Ok((encoded, descriptor))
}

fn validate_descriptor(descriptor: &ControlDescriptor) -> Result<(), ControlError> {
    if descriptor.version == 0
        || descriptor.process_id == 0
        || descriptor.token.len() != 64
        || !descriptor
            .token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || !valid_endpoint(&descriptor.endpoint)
    {
        return Err(ControlError::DescriptorInvalid);
    }
    Ok(())
}

#[cfg(windows)]
fn valid_endpoint(endpoint: &str) -> bool {
    endpoint.starts_with(r"\\.\pipe\vibemux_") && endpoint.len() <= 256
}

#[cfg(windows)]
fn endpoint_kind(_endpoint: &str) -> ControlEndpointKind {
    ControlEndpointKind::WindowsNamedPipe
}

#[cfg(unix)]
fn valid_endpoint(endpoint: &str) -> bool {
    Path::new(endpoint).is_absolute() && endpoint.ends_with(".sock")
}

#[cfg(unix)]
fn endpoint_kind(_endpoint: &str) -> ControlEndpointKind {
    ControlEndpointKind::UnixSocket
}

fn supported_control_version(version: u32) -> bool {
    matches!(
        version,
        LEGACY_CONTROL_PROTOCOL_VERSION
            | CONTROL_PROTOCOL_V2
            | CONTROL_PROTOCOL_V3
            | CONTROL_PROTOCOL_V4
            | CONTROL_PROTOCOL_V5
            | CONTROL_PROTOCOL_V6
            | CONTROL_PROTOCOL_V7
            | CONTROL_PROTOCOL_V8
            | CONTROL_PROTOCOL_V9
            | CONTROL_PROTOCOL_V10
            | CONTROL_PROTOCOL_V11
            | CONTROL_PROTOCOL_V18
    )
}

fn valid_request_id(request_id: &str) -> bool {
    !request_id.is_empty()
        && request_id.len() <= 128
        && request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn constant_time_token_eq(expected: &str, supplied: &str) -> bool {
    bool::from(expected.as_bytes().ct_eq(supplied.as_bytes()))
}

fn control_token() -> Result<String, ControlError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random).map_err(|_| ControlError::TokenUnavailable)?;
    let mut token = String::with_capacity(64);
    for byte in random {
        token.push(char::from(HEX[usize::from(byte >> 4)]));
        token.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(token)
}

#[cfg(windows)]
fn endpoint_name(_runtime_dir: &Path) -> String {
    format!(r"\\.\pipe\vibemux_{}", Uuid::new_v4().simple())
}

#[cfg(unix)]
fn endpoint_name(runtime_dir: &Path) -> String {
    unix_endpoint_name(runtime_dir, &std::env::temp_dir())
}

#[cfg(unix)]
fn unix_endpoint_name(runtime_dir: &Path, temporary_dir: &Path) -> String {
    // Darwin has 103 usable sun_path bytes, Linux 107. The user's temporary
    // directory can itself be long (the normal macOS /var/folders path is),
    // so use it only when the complete UTF-8 endpoint fits a 100-byte budget.
    // Otherwise /tmp keeps the existing project key and full random UUID.
    // No existing socket is removed before bind. The 0600 runtime descriptor
    // remains authoritative for the endpoint and its independent bearer token.
    let key = crate::process::project_runtime_key(runtime_dir);
    let name = format!(
        "vibemux_ctl_{}_{}.sock",
        &key[..16],
        Uuid::new_v4().simple()
    );
    let endpoint = temporary_dir.join(&name);
    if endpoint.is_absolute()
        && let Some(endpoint) = endpoint.to_str().filter(|path| path.len() <= 100)
    {
        return endpoint.to_owned();
    }
    format!("/tmp/{name}")
}

/// Prefix-based pass-through: codes beginning with known namespaces
/// (`writer_`, `workflow_`, `optimizer_`, `store_`, `harness_`, `control_`,
/// `a2a_`, `plugin_`) round-trip as `Remote { code }` so the CLI can
/// distinguish actionable failure modes.
/// The five canonical frame errors (`control_frame_too_large`,
/// `control_invalid_frame`, `control_invalid_request`, `control_unauthorized`,
/// `control_unsupported_version`) still map to their typed variants first, so
/// clients that match on the typed variant are unaffected; other `control_*`
/// codes (e.g. `control_artifact_unsafe_path` from the hardened probe-cache
/// reader) pass through so their dedicated diagnostic reaches the operator
/// instead of collapsing to the generic remote error. Anything outside the
/// known namespaces collapses to `control_remote_error` to avoid leaking
/// arbitrary server text back to the caller.
fn remote_error(code: String) -> ControlError {
    match code.as_str() {
        "control_frame_too_large" => ControlError::FrameTooLarge,
        "control_invalid_frame" => ControlError::InvalidFrame,
        "control_invalid_request" => ControlError::InvalidRequest,
        "control_unauthorized" => ControlError::Unauthorized,
        "control_unsupported_version" => ControlError::UnsupportedVersion,
        _ if (code.starts_with("terminal_") || code.starts_with("gateway_"))
            && code.len() <= 80
            && code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_') =>
        {
            ControlError::Remote { code }
        }
        _ if code.starts_with("writer_")
            || code.starts_with("workflow_")
            || code.starts_with("optimizer_")
            || code.starts_with("store_")
            || code.starts_with("harness_")
            || code.starts_with("control_")
            || code.starts_with("a2a_")
            || code.starts_with("dsh_")
            || code.starts_with("decision_")
            || code.starts_with("plugin_") =>
        {
            ControlError::Remote { code }
        }
        _ => ControlError::Remote {
            code: "control_remote_error".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_debug_redacts_token() {
        let descriptor = ControlDescriptor {
            version: CONTROL_PROTOCOL_VERSION,
            process_id: 1,
            endpoint: "local_endpoint".to_string(),
            token: "a".repeat(64),
        };
        let rendered = format!("{descriptor:?}");
        assert!(rendered.contains("[redacted]"));
        assert!(!rendered.contains(&descriptor.token));

        let request = ControlRequest {
            version: CONTROL_PROTOCOL_VERSION,
            request_id: "request_1".to_string(),
            token: descriptor.token,
            operation: ControlOperation::Health,
            argument: None,
        };
        let rendered = format!("{request:?}");
        assert!(rendered.contains("[redacted]"));
        assert!(!rendered.contains(&request.token));
    }

    #[test]
    fn token_comparison_checks_content_and_length() {
        assert!(constant_time_token_eq("abcd", "abcd"));
        assert!(!constant_time_token_eq("abcd", "abce"));
        assert!(!constant_time_token_eq("abcd", "abc"));
        assert!(!constant_time_token_eq("abcd", "abcde"));
    }

    #[test]
    fn generated_token_is_256_bit_hex() {
        let token = control_token().expect("OS random token");
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    /// Project roots and the default macOS temporary directory can both make
    /// a socket exceed sun_path. Keep the complete endpoint within the common
    /// Darwin/Linux budget, independent of the project runtime's depth.
    #[cfg(unix)]
    #[test]
    fn unix_endpoint_fits_sun_path_for_any_runtime_dir_depth() {
        let deep = Path::new("/")
            .join("vibemux_depth_probe_")
            .join("a".repeat(200));
        let endpoint = endpoint_name(&deep);
        assert!(
            endpoint.len() <= 100,
            "endpoint must fit the 100-byte socket path budget: {endpoint}"
        );
        assert!(Path::new(&endpoint).is_absolute());
        assert!(endpoint.ends_with(".sock"));
        let temp = std::env::temp_dir();
        assert!(
            Path::new(&endpoint).parent() == Some(temp.as_path())
                || Path::new(&endpoint).parent() == Some(Path::new("/tmp"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_endpoint_uses_short_temp_paths_and_falls_back_by_byte_length() {
        use std::os::unix::ffi::OsStringExt;
        let runtime = Path::new("/project/runtime");
        let short = Path::new("/tmp/short");
        let endpoint = unix_endpoint_name(runtime, short);
        assert_eq!(Path::new(&endpoint).parent(), Some(short));
        for temporary in [
            PathBuf::from("/var/folders/wr/012345678901234567890123456789/T/"),
            PathBuf::from(format!("/{}", "界".repeat(20))),
            PathBuf::from("relative-temp"),
            PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/invalid-\xff".to_vec())),
        ] {
            let endpoint = unix_endpoint_name(runtime, &temporary);
            assert!(endpoint.len() <= 100);
            assert_eq!(Path::new(&endpoint).parent(), Some(Path::new("/tmp")));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_endpoint_with_long_temporary_path_can_bind_and_connect() {
        let endpoint = unix_endpoint_name(
            Path::new("/project/runtime"),
            &Path::new("/tmp").join("long".repeat(80)),
        );
        let listener = std::os::unix::net::UnixListener::bind(&endpoint).expect("bind endpoint");
        let client = std::os::unix::net::UnixStream::connect(&endpoint).expect("connect endpoint");
        drop(client);
        drop(listener);
        std::fs::remove_file(endpoint).expect("remove this test's socket");
    }

    #[cfg(unix)]
    #[test]
    fn unix_endpoint_names_are_unique_per_instance_and_project() {
        let deep = Path::new("/").join("vibemux_depth_probe_").join("project");
        let first = endpoint_name(&deep);
        let second = endpoint_name(&deep);
        assert_ne!(first, second, "each daemon start gets a fresh socket name");
        let other = endpoint_name(&deep.with_file_name("other_project"));
        assert_ne!(first, other, "different runtime dirs get different keys");
    }

    #[test]
    fn unknown_remote_error_text_is_not_reflected() {
        let secret_like_code = "a".repeat(64);
        let error = remote_error(secret_like_code.clone());
        assert_eq!(error.code(), "control_remote_error");
        assert!(!format!("{error:?}").contains(&secret_like_code));
    }

    #[test]
    fn descriptor_guard_does_not_remove_replacement() {
        let temp = tempfile::tempdir().expect("temp directory");
        let descriptor_path = temp.path().join(DESCRIPTOR_FILE_NAME);
        let owner = ControlDescriptor {
            version: CONTROL_PROTOCOL_VERSION,
            process_id: 1,
            endpoint: endpoint_name(temp.path()),
            token: "a".repeat(64),
        };
        let guard =
            DescriptorGuard::publish(&descriptor_path, owner.clone()).expect("publish descriptor");
        let replacement = ControlDescriptor {
            token: "b".repeat(64),
            ..owner
        };
        std::fs::write(
            &descriptor_path,
            serde_json::to_vec(&replacement).expect("encode replacement"),
        )
        .expect("replace descriptor contents");

        drop(guard);
        assert!(descriptor_path.exists());
    }

    #[test]
    fn recovery_snapshot_is_redacted_and_removes_only_unchanged_descriptor() {
        let temp = tempfile::tempdir().expect("temp directory");
        let descriptor_path = temp.path().join(DESCRIPTOR_FILE_NAME);
        let owner = ControlDescriptor {
            version: CONTROL_PROTOCOL_VERSION,
            process_id: 42,
            endpoint: endpoint_name(temp.path()),
            token: "a".repeat(64),
        };
        let guard =
            DescriptorGuard::publish(&descriptor_path, owner.clone()).expect("publish descriptor");
        let snapshot = inspect_control_artifact(&descriptor_path)
            .expect("inspect descriptor")
            .expect("descriptor snapshot");
        assert_eq!(snapshot.info().process_id, 42);
        let rendered = format!("{snapshot:?}");
        assert!(!rendered.contains(&owner.token));
        assert!(!rendered.contains(&owner.endpoint));
        snapshot
            .remove_if_unchanged()
            .expect("remove unchanged descriptor");
        assert!(!descriptor_path.exists());
        drop(guard);

        let replacement_guard = DescriptorGuard::publish(&descriptor_path, owner.clone())
            .expect("republish descriptor");
        let snapshot = inspect_control_artifact(&descriptor_path)
            .expect("inspect replacement descriptor")
            .expect("replacement snapshot");
        let replacement = ControlDescriptor {
            token: "b".repeat(64),
            ..owner
        };
        std::fs::write(
            &descriptor_path,
            serde_json::to_vec(&replacement).expect("encode replacement"),
        )
        .expect("replace descriptor contents");
        assert_eq!(
            snapshot
                .remove_if_unchanged()
                .expect_err("changed descriptor must fail"),
            ControlError::ArtifactChanged
        );
        assert!(descriptor_path.exists());
        drop(replacement_guard);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn socket_guard_does_not_remove_replacement() {
        let temp = tempfile::tempdir().expect("temp directory");
        let socket_path = temp.path().join("replacement.sock");
        let descriptor_path = temp.path().join(DESCRIPTOR_FILE_NAME);
        let owner = ControlDescriptor {
            version: CONTROL_PROTOCOL_VERSION,
            process_id: 1,
            endpoint: socket_path.to_string_lossy().into_owned(),
            token: "a".repeat(64),
        };
        let listener = tokio::net::UnixListener::bind(&socket_path).expect("bind socket");
        let descriptor_guard =
            DescriptorGuard::publish(&descriptor_path, owner.clone()).expect("publish descriptor");
        let mut guard = SocketPathGuard::unpublished(socket_path.clone());
        guard.bind_owner(descriptor_path.clone(), owner.clone());
        drop(listener);
        std::fs::remove_file(&socket_path).expect("remove original socket");
        let replacement_listener =
            tokio::net::UnixListener::bind(&socket_path).expect("bind replacement socket");
        let replacement = ControlDescriptor {
            token: "b".repeat(64),
            ..owner
        };
        std::fs::write(
            &descriptor_path,
            serde_json::to_vec(&replacement).expect("encode replacement"),
        )
        .expect("replace descriptor contents");

        drop(guard);
        assert!(socket_path.exists());
        drop(descriptor_guard);
        assert!(descriptor_path.exists());
        drop(replacement_listener);
        std::fs::remove_file(&socket_path).expect("remove replacement socket");
        std::fs::remove_file(&descriptor_path).expect("remove replacement descriptor");
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected_before_payload_read() {
        let (mut client, mut server) = tokio::io::duplex(8);
        client
            .write_all(&((MAX_CONTROL_FRAME_BYTES + 1) as u32).to_be_bytes())
            .await
            .expect("write frame prefix");
        let error = read_frame::<ControlRequest, _>(&mut server)
            .await
            .expect_err("oversized frame must fail");
        assert_eq!(error, ControlError::FrameTooLarge);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_control_health_auth_version_and_shutdown_round_trip() {
        let temp = tempfile::tempdir().expect("temp directory");
        let database_path = temp.path().join("vibemux.sqlite3");
        let runtime_dir = temp.path().join(".vibemux");
        let server = DaemonControlServer::start(&database_path, &runtime_dir)
            .await
            .expect("start control server");
        let descriptor_path = server.descriptor_path().to_path_buf();
        let writer_lock_path = server.writer_lock_path().to_path_buf();
        assert!(descriptor_path.is_file());
        assert!(writer_lock_path.is_file());

        let client = ControlClient::from_descriptor(&descriptor_path).expect("control client");
        #[cfg(windows)]
        assert!(client.descriptor.endpoint.starts_with(r"\\.\pipe\vibemux_"));
        #[cfg(unix)]
        let socket_path = {
            use std::os::unix::fs::PermissionsExt;

            assert!(client.descriptor.endpoint.ends_with(".sock"));
            let mode = std::fs::metadata(&descriptor_path)
                .expect("descriptor metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            let endpoint_path = PathBuf::from(&client.descriptor.endpoint);
            // The socket lives in the system temp dir and is owner-only,
            // mirroring the descriptor's 0600 hygiene.
            let socket_mode = std::fs::metadata(&endpoint_path)
                .expect("socket metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(socket_mode, 0o600);
            endpoint_path
        };
        let health = client.health().await.expect("health response");
        assert!(health.healthy);
        assert_eq!(health.process_id, std::process::id());

        let mut wrong_token = client.clone();
        wrong_token.descriptor.token = "f".repeat(64);
        assert_eq!(
            wrong_token
                .health()
                .await
                .expect_err("wrong token must fail"),
            ControlError::Unauthorized
        );

        let wrong_version = ControlRequest {
            version: CONTROL_PROTOCOL_VERSION + 1,
            request_id: Uuid::new_v4().to_string(),
            token: client.descriptor.token.clone(),
            argument: None,
            operation: ControlOperation::Health,
        };
        assert_eq!(
            client
                .request_raw(wrong_version)
                .await
                .expect_err("wrong version must fail"),
            ControlError::UnsupportedVersion
        );

        server.shutdown().await.expect("clean shutdown");
        assert!(!descriptor_path.exists());
        assert!(!writer_lock_path.exists());
        #[cfg(windows)]
        assert!(
            tokio::net::windows::named_pipe::ClientOptions::new()
                .open(&client.descriptor.endpoint)
                .is_err()
        );
        #[cfg(unix)]
        {
            assert!(!socket_path.exists());
            assert!(tokio::net::UnixStream::connect(&socket_path).await.is_err());
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn capabilities_are_a_read_only_v10_addition() {
        let temp = tempfile::tempdir().expect("temp directory");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("start control server");
        let client =
            ControlClient::from_descriptor(server.descriptor_path()).expect("control client");

        let catalog = client.capabilities().await.expect("capability catalog");
        assert_eq!(catalog.schema_version, 1);
        assert_eq!(catalog.protocol_version, CONTROL_PROTOCOL_VERSION);
        let capabilities = catalog
            .operations
            .iter()
            .find(|operation| operation.name == "capabilities")
            .expect("capabilities is registered");
        assert_eq!(capabilities.access, CapabilityAccess::Read);
        assert_eq!(capabilities.minimum_version, CONTROL_PROTOCOL_V10);
        assert!(
            catalog
                .runtimes
                .iter()
                .any(|runtime| runtime.harness == "claude")
        );

        // A v9 client is refused locally before any socket is opened.
        let mut older = client.clone();
        older.descriptor.version = CONTROL_PROTOCOL_V9;
        assert_eq!(
            older.capabilities().await.expect_err("v9 is refused"),
            ControlError::UnsupportedVersion
        );

        server.shutdown().await.expect("clean shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn frontend_events_are_a_paged_v10_read() {
        let temp = tempfile::tempdir().expect("temp directory");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("start control server");
        let client =
            ControlClient::from_descriptor(server.descriptor_path()).expect("control client");
        let task_id = TaskId::new();
        let page = client
            .frontend_events(FrontendEventsQuery {
                task_id,
                after_sequence: None,
                limit: 5,
            })
            .await
            .expect("empty page");
        assert_eq!(page.task_id, task_id);
        assert!(page.events.is_empty());
        assert!(!page.has_more);
        assert_eq!(page.earliest_sequence, 0);
        assert_eq!(page.latest_sequence, 0);
        assert_eq!(
            client
                .frontend_events(FrontendEventsQuery {
                    task_id,
                    after_sequence: None,
                    limit: 0,
                })
                .await
                .expect_err("zero limit is refused"),
            ControlError::InvalidRequest
        );
        let mut older = client.clone();
        older.descriptor.version = CONTROL_PROTOCOL_V9;
        assert_eq!(
            older
                .frontend_events(FrontendEventsQuery {
                    task_id,
                    after_sequence: None,
                    limit: 5,
                })
                .await
                .expect_err("v9 is refused"),
            ControlError::UnsupportedVersion
        );
        server.shutdown().await.expect("clean shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_client_does_not_block_other_control_traffic() {
        // Regression for serial accept: a client that connects and goes quiet
        // must not stop the server from answering health on another
        // connection.
        let temp = tempfile::tempdir().expect("temp directory");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("start control server");
        let descriptor_path = server.descriptor_path().to_path_buf();
        let client = ControlClient::from_descriptor(&descriptor_path).expect("control client");
        let endpoint = client.descriptor.endpoint.clone();

        #[cfg(windows)]
        let idle = tokio::spawn(async move {
            let stream = tokio::net::windows::named_pipe::ClientOptions::new()
                .open(&endpoint)
                .expect("idle client connects");
            // Hold the connection without ever sending a request.
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(stream);
        });

        #[cfg(unix)]
        let idle = tokio::spawn(async move {
            let stream = tokio::net::UnixStream::connect(&endpoint)
                .await
                .expect("idle client connects");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(stream);
        });

        // Give the idle client time to occupy a connection first.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let started = std::time::Instant::now();
        let health = tokio::time::timeout(std::time::Duration::from_secs(2), client.health())
            .await
            .expect("health must not time out behind an idle client")
            .expect("health response");
        assert!(health.healthy);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));

        idle.abort();
        server.shutdown().await.expect("clean shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plugin_status_requires_auth_and_legacy_health_remains_compatible() {
        let temp = tempfile::tempdir().expect("temp");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        assert!(
            client
                .plugin_status()
                .await
                .expect("empty status")
                .is_empty()
        );
        let error = client
            .request_raw(ControlRequest {
                version: CONTROL_PROTOCOL_VERSION,
                request_id: "status_denied".to_string(),
                token: "wrong".to_string(),
                argument: None,
                operation: ControlOperation::PluginStatus,
            })
            .await
            .expect_err("unauthenticated status");
        assert_eq!(error, ControlError::Unauthorized);
        let mut legacy = client.clone();
        legacy.descriptor.version = LEGACY_CONTROL_PROTOCOL_VERSION;
        assert!(
            legacy
                .health()
                .await
                .expect("v1 health request and response")
                .healthy
        );
        assert_eq!(
            legacy
                .plugin_status()
                .await
                .expect_err("status requires v2"),
            ControlError::UnsupportedVersion
        );
        let error = legacy
            .request_raw(ControlRequest {
                version: LEGACY_CONTROL_PROTOCOL_VERSION,
                request_id: "legacy_auth".to_string(),
                token: "wrong".to_string(),
                argument: None,
                operation: ControlOperation::Health,
            })
            .await
            .expect_err("v1 auth failure");
        assert_eq!(error, ControlError::Unauthorized);
        legacy.shutdown().await.expect("v1 shutdown");
        server.wait().await.expect("joined shutdown");
    }

    #[test]
    fn control_contract_accepts_compatible_versions_and_refuses_foreign_lineage() {
        // The accepted protocol version set is the ground truth for both
        // server dispatch and client gating; pin it here so an accidental
        // change is caught at test time.
        assert!(supported_control_version(LEGACY_CONTROL_PROTOCOL_VERSION));
        assert!(supported_control_version(CONTROL_PROTOCOL_V2));
        assert!(supported_control_version(CONTROL_PROTOCOL_V3));
        assert!(supported_control_version(CONTROL_PROTOCOL_V4));
        assert!(supported_control_version(CONTROL_PROTOCOL_V5));
        assert!(supported_control_version(CONTROL_PROTOCOL_V6));
        assert!(supported_control_version(CONTROL_PROTOCOL_V7));
        assert!(supported_control_version(CONTROL_PROTOCOL_V8));
        assert_eq!(CONTROL_PROTOCOL_VERSION, CONTROL_PROTOCOL_V18);
        assert!(supported_control_version(CONTROL_PROTOCOL_V18));
        for foreign_version in 12..18 {
            assert!(!supported_control_version(foreign_version));
        }
        for operation in [
            ControlOperation::WorkflowSubmit,
            ControlOperation::WorkflowOperation,
            ControlOperation::WorkflowList,
            ControlOperation::WorkflowReadiness,
            ControlOperation::WorkflowQualify,
        ] {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V18);
        }
        assert!(supported_control_version(CONTROL_PROTOCOL_V9));
        assert!(supported_control_version(CONTROL_PROTOCOL_V10));
        assert!(supported_control_version(CONTROL_PROTOCOL_V11));
        for operation in [
            ControlOperation::WorkflowIntake,
            ControlOperation::WorkflowFollowup,
            ControlOperation::WorkflowReports,
        ] {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V11);
        }
        assert_eq!(
            ControlOperation::WorkflowContractEdit.minimum_protocol_version(),
            CONTROL_PROTOCOL_V10
        );
        assert_eq!(
            ControlOperation::Capabilities.minimum_protocol_version(),
            CONTROL_PROTOCOL_V10
        );
        assert_eq!(ControlOperation::Capabilities.wire_name(), "capabilities");
        assert!(!ControlOperation::Capabilities.is_mutating());
        assert_eq!(
            ControlOperation::WorkflowSupervisorStart.minimum_protocol_version(),
            CONTROL_PROTOCOL_V9
        );
        assert_eq!(
            ControlOperation::WorkflowSupervisorStatus.minimum_protocol_version(),
            CONTROL_PROTOCOL_V9
        );
        assert_eq!(
            ControlOperation::DecisionAdvise.minimum_protocol_version(),
            CONTROL_PROTOCOL_V8
        );
        assert!(!supported_control_version(CONTROL_PROTOCOL_VERSION + 1));
        assert!(!supported_control_version(0));
        // The minimum-version table is the single source of truth that
        // both the server dispatch and the client require_operation helper
        // consult.
        assert_eq!(
            ControlOperation::Health.minimum_protocol_version(),
            LEGACY_CONTROL_PROTOCOL_VERSION
        );
        assert_eq!(
            ControlOperation::Shutdown.minimum_protocol_version(),
            LEGACY_CONTROL_PROTOCOL_VERSION
        );
        assert_eq!(
            ControlOperation::PluginStatus.minimum_protocol_version(),
            CONTROL_PROTOCOL_V2
        );
        assert_eq!(
            ControlOperation::HarnessRefresh.minimum_protocol_version(),
            CONTROL_PROTOCOL_V3
        );
        assert_eq!(
            ControlOperation::HarnessSnapshot.minimum_protocol_version(),
            CONTROL_PROTOCOL_V3
        );
        assert_eq!(
            ControlOperation::HarnessSwitch.minimum_protocol_version(),
            CONTROL_PROTOCOL_V3
        );
        for operation in [
            ControlOperation::FrontendTasks,
            ControlOperation::FrontendTask,
            ControlOperation::TerminalInspect,
            ControlOperation::TerminalLink,
            ControlOperation::TerminalFocus,
            ControlOperation::TerminalUnlink,
        ] {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V4);
        }
        for operation in HARNESS_DISPATCH_OPERATIONS {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V5);
        }
        for operation in DSH_SESSION_OPERATIONS {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V7);
        }
        for operation in WORKFLOW_OPERATIONS {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V6);
        }
    }

    /// The protocol-boundaries IPC bullet names the current version, the
    /// accepted versions, and what each accepted version added, so a version
    /// bump fails here until the documentation follows.
    #[test]
    fn protocol_boundaries_ipc_bullet_states_every_accepted_version() {
        let documentation = include_str!("../../../docs/protocol_boundaries.md");
        let bullet = documentation
            .lines()
            .find(|line| line.starts_with("- **Local control IPC**"))
            .expect("local control IPC bullet");
        assert!(
            bullet.contains(&format!("pre-alpha v{CONTROL_PROTOCOL_VERSION} ")),
            "stale current version"
        );
        assert!(
            bullet.contains("accepts v1–v11 and v18 requests"),
            "stale accepted version set"
        );
        for version in LEGACY_CONTROL_PROTOCOL_VERSION..=CONTROL_PROTOCOL_VERSION {
            if supported_control_version(version) {
                assert!(
                    bullet.contains(&format!(" v{version} ")),
                    "v{version} additions are not documented"
                );
            } else {
                assert!((12..18).contains(&version));
                assert!(bullet.contains("v12–v17 remain reserved"));
            }
        }
    }

    /// The protocol-boundaries dual-track bullet states the v6 workflow
    /// operation count, names each later workflow operation, and names the
    /// AAG transport's live refusal code, so an added operation or a renamed
    /// refusal fails here until the documentation follows.
    #[test]
    fn protocol_boundaries_dual_track_bullet_matches_the_daemon() {
        let documentation = include_str!("../../../docs/protocol_boundaries.md");
        let bullet = documentation
            .lines()
            .find(|line| line.starts_with("- **Dual-track workflow**"))
            .expect("dual-track bullet");
        assert!(
            bullet.contains(&format!(
                "Control v6 adds {} `workflow_*` operations",
                WORKFLOW_OPERATIONS.len()
            )),
            "stale v6 workflow operation count"
        );
        for operation in [
            ControlOperation::WorkflowSupervisorStart,
            ControlOperation::WorkflowSupervisorStatus,
            ControlOperation::WorkflowContractEdit,
            ControlOperation::WorkflowIntake,
            ControlOperation::WorkflowFollowup,
            ControlOperation::WorkflowReports,
            ControlOperation::WorkflowSubmit,
            ControlOperation::WorkflowOperation,
            ControlOperation::WorkflowList,
            ControlOperation::WorkflowReadiness,
            ControlOperation::WorkflowQualify,
        ] {
            assert!(operation.minimum_protocol_version() > CONTROL_PROTOCOL_V6);
            let name = serde_json::to_value(&operation).expect("encode operation");
            let name = name.as_str().expect("operation name");
            assert!(
                bullet.contains(&format!("`{name}`")),
                "{name} is not documented"
            );
        }
        let refusal =
            crate::workflow::aag_gateway::Aag_Gateway_Error::LiveAttestationUnavailable.code();
        assert!(
            bullet.contains(&format!("`{refusal}`")),
            "live refusal code is not documented"
        );
    }

    const WORKFLOW_OPERATIONS: [ControlOperation; 15] = [
        ControlOperation::WorkflowPrepare,
        ControlOperation::WorkflowStart,
        ControlOperation::WorkflowStatus,
        ControlOperation::WorkflowPause,
        ControlOperation::WorkflowCancel,
        ControlOperation::WorkflowExport,
        ControlOperation::WorkflowSlots,
        ControlOperation::WorkflowShare,
        ControlOperation::WorkflowSessionInspect,
        ControlOperation::WorkflowSessionPrompt,
        ControlOperation::WorkflowSessionAttach,
        ControlOperation::WorkflowPolicyVersions,
        ControlOperation::WorkflowPolicyRollback,
        ControlOperation::WorkflowPolicyEvaluate,
        ControlOperation::WorkflowPurgeContent,
    ];

    const HARNESS_DISPATCH_OPERATIONS: [ControlOperation; 6] = [
        ControlOperation::HarnessDispatchCatalog,
        ControlOperation::HarnessDispatchProbe,
        ControlOperation::HarnessDispatchSubmit,
        ControlOperation::HarnessDispatchStatus,
        ControlOperation::HarnessDispatchOutput,
        ControlOperation::HarnessDispatchCancel,
    ];

    const DSH_SESSION_OPERATIONS: [ControlOperation; 6] = [
        ControlOperation::DshSessionOpen,
        ControlOperation::DshSessionPrompt,
        ControlOperation::DshSessionPoll,
        ControlOperation::DshSessionStatus,
        ControlOperation::DshSessionCancel,
        ControlOperation::DshSessionClose,
    ];

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dsh_operations_require_v7_and_fail_closed_without_a_configuration() {
        let temp = tempfile::tempdir().expect("tempdir");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        // A raw start has no `.vibemux/dsh_session.json`, so DSH is off. Every
        // DSH operation must fail closed with the same fixed code and must not
        // start a process.
        assert_eq!(
            client.dsh_session_status().await,
            Err(ControlError::Remote {
                code: "dsh_session_unconfigured".to_string()
            })
        );
        assert_eq!(
            client
                .dsh_session_open(&DshSessionOpenRequest::default())
                .await,
            Err(ControlError::Remote {
                code: "dsh_session_unconfigured".to_string()
            })
        );
        assert_eq!(
            client
                .dsh_session_prompt(&DshSessionPromptRequest {
                    prompt: "must not run".to_string()
                })
                .await,
            Err(ControlError::Remote {
                code: "dsh_session_unconfigured".to_string()
            })
        );
        assert_eq!(
            client.dsh_session_cancel().await,
            Err(ControlError::Remote {
                code: "dsh_session_unconfigured".to_string()
            })
        );
        // A v6 client refuses the v7 operations before they reach the server.
        for operation in DSH_SESSION_OPERATIONS {
            assert_eq!(operation.minimum_protocol_version(), CONTROL_PROTOCOL_V7);
        }
        let mut v6 = client.clone();
        v6.descriptor.version = CONTROL_PROTOCOL_V6;
        assert_eq!(
            v6.dsh_session_status().await,
            Err(ControlError::UnsupportedVersion)
        );
        assert!(v6.health().await.expect("v6 health").healthy);
        assert_eq!(
            v6.workflow_slots().await,
            Err(ControlError::Remote {
                code: "workflow_unconfigured".to_string()
            })
        );
        server.shutdown().await.expect("shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_dispatch_requires_v5_and_validates_arguments() {
        let temp = tempfile::tempdir().expect("tempdir");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        let remote = |code: &str| ControlError::Remote {
            code: code.to_string(),
        };
        // A raw start has no route config, but status still reaches the store.
        assert_eq!(
            client.harness_dispatch_catalog().await,
            Err(remote("harness_dispatch_unconfigured"))
        );
        assert_eq!(
            client
                .harness_dispatch_probe(vibemux_harness::AgentKind::Codex)
                .await,
            Err(remote("harness_dispatch_unconfigured"))
        );
        assert_eq!(
            client.harness_dispatch_status(Uuid::new_v4()).await,
            Err(remote("harness_dispatch_not_found"))
        );
        assert_eq!(
            client
                .harness_dispatch_output(HarnessDispatchOutputQuery {
                    request_id: Uuid::new_v4(),
                    cursor: crate::harness_dispatch::OutputCursor::default(),
                })
                .await,
            Err(remote("harness_dispatch_not_found"))
        );

        let mut v4 = client.clone();
        v4.descriptor.version = CONTROL_PROTOCOL_V4;
        assert_eq!(
            v4.harness_dispatch_catalog().await,
            Err(ControlError::UnsupportedVersion)
        );
        assert!(v4.health().await.expect("v4 health").healthy);
        for operation in HARNESS_DISPATCH_OPERATIONS {
            assert_eq!(
                v4.request_raw(ControlRequest {
                    version: CONTROL_PROTOCOL_V4,
                    request_id: "v4_dispatch".to_string(),
                    token: v4.descriptor.token.clone(),
                    operation,
                    argument: None,
                })
                .await,
                Err(ControlError::UnsupportedVersion)
            );
        }

        let lookup = serde_json::to_string(&HarnessDispatchLookup {
            request_id: Uuid::new_v4(),
        })
        .expect("lookup");
        let cases = [
            (
                ControlOperation::HarnessDispatchCatalog,
                Some(lookup.clone()),
            ),
            (ControlOperation::HarnessDispatchProbe, None),
            (
                ControlOperation::HarnessDispatchProbe,
                Some(r#"{"harness":"vim"}"#.to_string()),
            ),
            (ControlOperation::HarnessDispatchSubmit, None),
            (
                ControlOperation::HarnessDispatchSubmit,
                Some(lookup.clone()),
            ),
            (
                ControlOperation::HarnessDispatchStatus,
                Some("{}".to_string()),
            ),
            (
                ControlOperation::HarnessDispatchOutput,
                Some(lookup.clone()),
            ),
            (
                ControlOperation::HarnessDispatchCancel,
                Some(format!("{}{}", lookup, " ".repeat(2048))),
            ),
        ];
        for (operation, argument) in cases {
            assert_eq!(
                client
                    .request_raw(ControlRequest {
                        version: CONTROL_PROTOCOL_VERSION,
                        request_id: Uuid::new_v4().to_string(),
                        token: client.descriptor.token.clone(),
                        operation: operation.clone(),
                        argument,
                    })
                    .await,
                Err(ControlError::InvalidRequest),
                "{operation:?}"
            );
        }
        server.shutdown().await.expect("shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn frontend_queries_require_v4_and_validate_arguments() {
        let temp = tempfile::tempdir().expect("tempdir");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        let page = client
            .frontend_tasks(FrontendTasksQuery::default())
            .await
            .expect("empty page");
        assert!(page.tasks.is_empty());
        assert!(page.next_cursor.is_none());
        assert!(
            client
                .frontend_task(TaskId::new())
                .await
                .expect("missing detail")
                .is_none()
        );

        let mut v3 = client.clone();
        v3.descriptor.version = CONTROL_PROTOCOL_V3;
        assert_eq!(
            v3.frontend_tasks(FrontendTasksQuery::default())
                .await
                .expect_err("v3 rejected"),
            ControlError::UnsupportedVersion
        );
        assert!(v3.health().await.expect("v3 health").healthy);
        assert_eq!(
            v3.request_raw(ControlRequest {
                version: CONTROL_PROTOCOL_V3,
                request_id: "v3_query".to_string(),
                token: v3.descriptor.token.clone(),
                operation: ControlOperation::FrontendTasks,
                argument: Some(
                    serde_json::to_string(&FrontendTasksQuery::default()).expect("query")
                ),
            })
            .await
            .expect_err("server rejects v3 query"),
            ControlError::UnsupportedVersion
        );

        for argument in [
            None,
            Some("{}".to_string()),
            Some("{\"after\":null,\"limit\":0}".to_string()),
            Some("{\"after\":null,\"limit\":33}".to_string()),
        ] {
            assert_eq!(
                client
                    .request_raw(ControlRequest {
                        version: CONTROL_PROTOCOL_VERSION,
                        request_id: Uuid::new_v4().to_string(),
                        token: client.descriptor.token.clone(),
                        operation: ControlOperation::FrontendTasks,
                        argument,
                    })
                    .await
                    .expect_err("invalid query"),
                ControlError::InvalidRequest
            );
        }
        assert_eq!(
            client
                .frontend_tasks(FrontendTasksQuery {
                    after: None,
                    limit: 33
                })
                .await
                .expect_err("client limit"),
            ControlError::InvalidRequest
        );
        server.shutdown().await.expect("shutdown");
    }

    #[test]
    fn control_contract_has_no_plugin_or_task_mutation_operations() {
        for operation in [
            "plugin_start",
            "plugin_stop",
            "plugin_cancel",
            "task_create",
            "run_update",
        ] {
            let request = serde_json::json!({"version":CONTROL_PROTOCOL_VERSION,"request_id":"denied","token":"redacted","operation":operation});
            assert!(serde_json::from_value::<ControlRequest>(request).is_err());
        }
        let status = PluginStatus {
            plugin_id: "p".repeat(128),
            state: crate::plugin_registry::PluginState::Quarantined,
            restarts: 16,
            max_restarts: 16,
            session_id: Some("s".repeat(128)),
            process_id: Some(u32::MAX),
            last_error_code: Some("plugin_registry_unsupported_message".to_string()),
            graceful_shutdown: Some(false),
        };
        let payload = ControlResponse::success(
            "r".repeat(128),
            ControlPayload::PluginStatus(vec![status; crate::plugin_registry::HARD_MAX_PLUGINS]),
        );
        assert!(serde_json::to_vec(&payload).expect("status JSON").len() < MAX_CONTROL_FRAME_BYTES);
    }

    /// Write a trusted probe cache into the project state dir (the database's
    /// parent), marking `detected` harnesses verified. Uses
    /// `vibemux_probe::cache::write_cache` so the test cache is byte-shape
    /// identical to what `vibemux_probe --write-cache` produces.
    fn write_probe_cache(state_dir: &Path, detected: &[&str]) {
        use vibemux_probe::{
            A2aSelfTestProbe, AgentKind, GatewayProbe, LauncherKind, ProbeReport, ProbeState,
            RouteKind, SafeEndpoint, cache,
        };
        let agents = AgentKind::all()
            .into_iter()
            .map(|agent| {
                let is_detected = detected.contains(&agent.command_name());
                vibemux_probe::AgentProbe {
                    agent,
                    launcher_state: if is_detected {
                        ProbeState::Verified
                    } else {
                        ProbeState::Unavailable
                    },
                    authentication_state: ProbeState::NotRun,
                    inference_state: ProbeState::NotRun,
                    launcher: if is_detected {
                        LauncherKind::DirectExecutable
                    } else {
                        LauncherKind::Unavailable
                    },
                    path: is_detected
                        .then(|| format!("C:\\\\tools\\\\{}.exe", agent.command_name())),
                    version: is_detected.then(|| "1.0.0".to_string()),
                    route: RouteKind::Unknown,
                    endpoints: Vec::<SafeEndpoint>::new(),
                    code: if is_detected {
                        "version_verified".to_string()
                    } else {
                        "launcher_unavailable".to_string()
                    },
                }
            })
            .collect::<Vec<_>>();
        let report = ProbeReport {
            schema_version: vibemux_probe::PROBE_SCHEMA_VERSION,
            observed_at_epoch_seconds: 0,
            platform: "test".to_string(),
            agents,
            gateway: GatewayProbe {
                state: ProbeState::NotRun,
                host: "localhost".to_string(),
                port: vibemux_probe::DEFAULT_CC_SWITCH_PORT,
                tcp_reachable: false,
                health_status: None,
                telemetry_state: ProbeState::NotRun,
                telemetry: Vec::new(),
                code: "not_run".to_string(),
            },
            a2a: A2aSelfTestProbe {
                state: ProbeState::NotRun,
                correlation_preserved: false,
                listener_closed: false,
                code: "a2a_not_run".to_string(),
            },
        };
        let path = state_dir.join(cache::PROBE_CACHE_FILE_NAME);
        cache::write_cache(&report, &path).expect("write probe cache");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_refresh_snapshot_switch_round_trip() {
        let temp = tempfile::tempdir().expect("temp");
        let database_path = temp.path().join("state.sqlite3");
        let runtime_dir = temp.path().join(".vibemux");
        let server = DaemonControlServer::start(&database_path, &runtime_dir)
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");

        // Seed the probe cache: claude and codex verified, rest unavailable.
        // The cache lives in the project state dir (the database parent).
        write_probe_cache(temp.path(), &["claude", "codex"]);

        let rows = client.harness_refresh().await.expect("refresh");
        assert_eq!(rows.len(), 11);
        let claude = rows
            .iter()
            .find(|row| row.name == "claude")
            .expect("claude");
        assert!(claude.available);
        assert!(!claude.default);
        let qwen = rows.iter().find(|row| row.name == "qwen").expect("qwen");
        assert!(!qwen.available);

        // Switch to a detected harness; the default persists.
        let (from, to) = client.harness_switch("claude").await.expect("switch");
        assert_eq!(from, vibemux_harness::NO_DEFAULT_HARNESS);
        assert_eq!(to, "claude");

        // Cached snapshot reflects the persisted default and detection.
        let cached = client.harness_snapshot().await.expect("snapshot");
        let claude_cached = cached
            .iter()
            .find(|row| row.name == "claude")
            .expect("claude cached");
        assert!(claude_cached.default);
        assert!(claude_cached.available);

        // Events were appended.
        server.shutdown().await.expect("shutdown");
    }

    #[tokio::test]
    async fn selected_refresh_clears_only_the_observed_launcher() {
        use vibemux_probe::{AgentKind, ProbeConfig, cache, version_only::run_version_probe};

        let temp = tempfile::tempdir().expect("temp");
        let database_path = temp.path().join("state.sqlite3");
        let runtime_dir = temp.path().join(".vibemux");
        let server = DaemonControlServer::start(&database_path, &runtime_dir)
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        write_probe_cache(temp.path(), &["claude", "codex"]);
        client.harness_refresh().await.expect("full refresh");
        client.harness_switch("codex").await.expect("switch");

        let mut config = ProbeConfig::from_environment();
        config.path_entries.clear();
        let report = run_version_probe(&config, AgentKind::Claude).await;
        let path = temp.path().join(cache::PROBE_CACHE_FILE_NAME);
        cache::write_version_cache(&report, &path).expect("selected cache");
        let rows = client.harness_refresh().await.expect("selected refresh");
        let codex = rows.iter().find(|row| row.name == "codex").expect("codex");
        assert!(codex.available && codex.default);
        let claude = rows
            .iter()
            .find(|row| row.name == "claude")
            .expect("claude");
        assert!(!claude.available);
        assert!(claude.version.is_none());
        server.shutdown().await.expect("shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_switch_rejects_undetected_and_unknown() {
        let temp = tempfile::tempdir().expect("temp");
        let database_path = temp.path().join("state.sqlite3");
        let runtime_dir = temp.path().join(".vibemux");
        let server = DaemonControlServer::start(&database_path, &runtime_dir)
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        write_probe_cache(temp.path(), &["claude"]);
        client.harness_refresh().await.expect("refresh");

        // Undetected harness is gated.
        let error = client
            .harness_switch("qwen")
            .await
            .expect_err("undetected switch");
        assert_eq!(error.code(), "harness_not_detected");
        // Unknown harness is rejected.
        let error = client
            .harness_switch("unknown-harness")
            .await
            .expect_err("unknown switch");
        assert_eq!(error.code(), "store_unknown_harness");
        server.shutdown().await.expect("shutdown");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_operations_require_v3() {
        let temp = tempfile::tempdir().expect("temp");
        let server = DaemonControlServer::start(&temp.path().join("state.sqlite3"), temp.path())
            .await
            .expect("server");
        let client = ControlClient::from_descriptor(server.descriptor_path()).expect("client");
        // v1 clients can still call Health and Shutdown.
        let mut v1 = client.clone();
        v1.descriptor.version = LEGACY_CONTROL_PROTOCOL_VERSION;
        assert!(v1.health().await.expect("v1 health").healthy);
        assert_eq!(
            v1.harness_snapshot()
                .await
                .expect_err("v1 snapshot is rejected"),
            ControlError::UnsupportedVersion
        );
        // v2 clients can still call Health and PluginStatus, but harness
        // operations remain v3-only.
        let mut v2 = client.clone();
        v2.descriptor.version = CONTROL_PROTOCOL_V2;
        assert!(v2.health().await.expect("v2 health").healthy);
        assert!(v2.plugin_status().await.is_ok());
        assert_eq!(
            v2.harness_snapshot()
                .await
                .expect_err("v2 snapshot is rejected"),
            ControlError::UnsupportedVersion
        );
        // v3 clients see the full surface (cached snapshot reads from the
        // persisted registry seeded by the v3 migration, no probe cache
        // involvement).
        let rows = client
            .harness_snapshot()
            .await
            .expect("v3 snapshot succeeds");
        assert_eq!(rows.len(), 11);
        server.shutdown().await.expect("shutdown");
    }

    #[test]
    fn probe_cache_rejects_symlink_and_oversized() {
        let temp = tempfile::tempdir().expect("temp");
        let path = temp.path().join("cache.json");
        // Missing file is reported as the missing-cache code so the CLI
        // can hint the operator to run the probe.
        assert_eq!(
            load_probe_detections(&path),
            Err(ControlError::Remote {
                code: "harness_probe_cache_missing".to_string()
            })
        );
        // Oversized file is rejected before parsing.
        std::fs::write(
            &path,
            vec![b' '; vibemux_probe::cache::MAX_CACHE_BYTES as usize + 1],
        )
        .expect("oversized");
        assert_eq!(
            load_probe_detections(&path),
            Err(ControlError::InvalidRequest)
        );
    }

    /// Regression: a store-side error code (e.g. a database failure that
    /// surfaces as `store_database_error`) must round-trip to the client
    /// instead of collapsing to the generic `control_remote_error`. The
    /// prefix pass-through is the contract the CLI relies on for
    /// actionable messages. Non-canonical `control_*` codes (e.g.
    /// `control_artifact_unsafe_path`, which the hardened probe-cache reader
    /// maps from `CacheError::UnsafeArtifact`) round-trip too, while the five
    /// canonical frame errors still surface as their typed variants.
    #[test]
    fn store_side_error_code_round_trips_to_client() {
        let gateway = crate::workflow::aag_gateway::Aag_Gateway_Error::LiveAttestationUnavailable;
        assert_eq!(remote_error(gateway.code().into()).code(), gateway.code());
        assert_eq!(
            remote_error("gateway_credential_invalid: untrusted text".into()).code(),
            "control_remote_error"
        );
        let passthrough = remote_error("store_database_error".to_string());
        assert_eq!(
            passthrough,
            ControlError::Remote {
                code: "store_database_error".to_string()
            }
        );
        let harness = remote_error("harness_not_detected".to_string());
        assert_eq!(
            harness,
            ControlError::Remote {
                code: "harness_not_detected".to_string()
            }
        );
        let a2a = remote_error("a2a_invalid_transition".to_string());
        assert_eq!(
            a2a,
            ControlError::Remote {
                code: "a2a_invalid_transition".to_string()
            }
        );
        // An optimizer refusal (budget, holdout, history) is actionable.
        let optimizer = remote_error("optimizer_budget_exhausted".to_string());
        assert_eq!(
            optimizer,
            ControlError::Remote {
                code: "optimizer_budget_exhausted".to_string()
            }
        );
        // The control_ namespace is prefix-passed too, so a non-canonical
        // control code (UnsafeArtifact's code) reaches the operator rather
        // than collapsing to the generic remote error.
        let unsafe_artifact = remote_error("control_artifact_unsafe_path".to_string());
        assert_eq!(
            unsafe_artifact,
            ControlError::Remote {
                code: "control_artifact_unsafe_path".to_string()
            }
        );
        // The five canonical frame errors still map to their typed variants
        // so clients matching on the typed variant are unaffected.
        assert!(matches!(
            remote_error("control_unauthorized".to_string()),
            ControlError::Unauthorized
        ));
        assert!(matches!(
            remote_error("control_invalid_frame".to_string()),
            ControlError::InvalidFrame
        ));
        let unknown = remote_error("definitely_not_a_namespace".to_string());
        assert_eq!(
            unknown,
            ControlError::Remote {
                code: "control_remote_error".to_string()
            }
        );
    }
}
