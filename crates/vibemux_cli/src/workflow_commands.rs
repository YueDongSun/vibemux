//! `vibemuxctl workflow|slots|context|session|prompt` (ADR 031 §8): a thin
//! Control v6 client for the daemon's dual-track workflow service.
//!
//! Request and policy documents are read from files, bounded before any
//! byte reaches the daemon. Every answer is printed as the daemon's JSON;
//! only `session inspect --prompts` prints prompt text, and only the
//! export writes files, into a directory it creates and owns.

use std::{
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use uuid::Uuid;
use vibemuxd::{
    control::{ControlClient, ControlError},
    process::DaemonPaths,
    workflow::request::{MAX_POLICY_BYTES, MAX_WORKFLOW_REQUEST_BYTES},
};

use crate::{
    CliCommand, DaemonCliError, harness_client, map_control_error,
    prompt_input::{PromptReadError, PromptSource, read_prompt},
};

/// Pages one export reads at most.
const MAX_EXPORT_PAGES: usize = 4096;
/// Prompts one `session inspect --prompts` reads at most.
const MAX_SESSION_PROMPTS: usize = 1024;
/// File the export writes inside its output directory.
pub const EXPORT_FILE_NAME: &str = "workflow_export.json";
/// A planning request document: the contract's 48 KiB request bound plus
/// its JSON envelope. The daemon re-bounds the rendered request; this only
/// keeps the CLI read small.
const MAX_PLANNING_DOCUMENT_BYTES: usize =
    vibemuxd::workflow::planning_contract::MAX_PLANNING_REQUEST_BYTES + 4 * 1024;
/// A planning query document: identity fields only, never the goal text.
const MAX_PLANNING_QUERY_BYTES: usize = 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkflowCommand {
    Submit {
        request_file: PathBuf,
    },
    Operation {
        event_id: Uuid,
    },
    List {
        after: Option<Uuid>,
        limit: usize,
    },
    Readiness,
    Qualify {
        slot_id: String,
        event_id: Uuid,
    },
    Intake {
        request_file: PathBuf,
    },
    Followup {
        request_file: PathBuf,
    },
    Reports {
        workflow_id: Uuid,
        after_sequence: u64,
        include_content: bool,
    },
    Prepare {
        request_file: PathBuf,
        policy_file: PathBuf,
    },
    Start {
        contract: String,
        request_id: Uuid,
    },
    SupervisorStart {
        contract: String,
        request_id: Uuid,
    },
    SupervisorStatus {
        workflow_id: Uuid,
    },
    Status {
        workflow_id: Uuid,
    },
    Pause {
        workflow_id: Uuid,
    },
    Cancel {
        workflow_id: Uuid,
    },
    Export {
        workflow_id: Uuid,
        out: PathBuf,
    },
    Purge {
        workflow_id: Uuid,
    },
    SlotsList,
    ContextShare {
        bundle_id: Uuid,
        to_session: Uuid,
    },
    SessionInspect {
        session_id: Uuid,
        prompts: bool,
    },
    SessionAttach {
        session_id: Uuid,
    },
    PromptEvaluate {
        candidate: String,
        suite: String,
    },
    PromptEdit {
        request_file: PathBuf,
    },
    PromptVersions,
    PromptRollback,
    PlanningProfiles,
    PlanRequest {
        request_file: PathBuf,
    },
    PlanningObservation {
        query_file: PathBuf,
    },
}

/// Flags one invocation may carry.
#[derive(Default)]
struct Flags {
    slot_id: Option<String>,
    event_id: Option<Uuid>,
    after: Option<Uuid>,
    limit: Option<usize>,
    after_sequence: Option<u64>,
    include_content: bool,
    project_root: Option<PathBuf>,
    request_file: Option<PathBuf>,
    policy_file: Option<PathBuf>,
    contract: Option<String>,
    request_id: Option<Uuid>,
    out: Option<PathBuf>,
    bundle: Option<Uuid>,
    to: Option<Uuid>,
    candidate: Option<String>,
    suite: Option<String>,
    query_file: Option<PathBuf>,
    prompts: bool,
}

/// Parses the arguments after one of the workflow verbs.
pub(crate) fn parse_workflow_arguments(
    verb: &str,
    arguments: &[OsString],
) -> Result<CliCommand, DaemonCliError> {
    let (action, rest) = arguments
        .split_first()
        .ok_or(DaemonCliError::InvalidArguments)?;
    let action = action.to_str().ok_or(DaemonCliError::InvalidArguments)?;
    let mut flags = Flags::default();
    let mut positional: Option<&str> = None;
    let mut index = 0;
    while index < rest.len() {
        let token = rest[index]
            .to_str()
            .ok_or(DaemonCliError::InvalidArguments)?;
        let value = rest.get(index + 1);
        let path = || {
            value
                .map(PathBuf::from)
                .ok_or(DaemonCliError::InvalidArguments)
        };
        let step = match (verb, action, token) {
            ("workflow", "qualify", "--slot") if flags.slot_id.is_none() => {
                flags.slot_id = Some(text_value(value)?.to_string());
                2
            }
            ("workflow", "qualify", "--event-id") if flags.event_id.is_none() => {
                flags.event_id = Some(parse_id(text_value(value)?)?);
                2
            }
            (_, _, "--project-root") if flags.project_root.is_none() => {
                flags.project_root = Some(path()?);
                2
            }
            ("workflow", "prepare" | "intake" | "followup" | "submit", "--request-file")
                if flags.request_file.is_none() =>
            {
                flags.request_file = Some(path()?);
                2
            }
            ("prompt", "edit", "--request-file") if flags.request_file.is_none() => {
                flags.request_file = Some(path()?);
                2
            }
            ("workflow", "prepare", "--policy-file") if flags.policy_file.is_none() => {
                flags.policy_file = Some(path()?);
                2
            }
            ("workflow", "start" | "supervisor_start", "--contract")
                if flags.contract.is_none() =>
            {
                flags.contract = Some(text_value(value)?.to_string());
                2
            }
            ("workflow", "start" | "supervisor_start", "--request-id")
                if flags.request_id.is_none() =>
            {
                flags.request_id = Some(parse_id(text_value(value)?)?);
                2
            }
            ("workflow", "export", "--out") if flags.out.is_none() => {
                flags.out = Some(path()?);
                2
            }
            ("workflow", "reports", "--after-sequence") if flags.after_sequence.is_none() => {
                flags.after_sequence = Some(
                    text_value(value)?
                        .parse()
                        .map_err(|_| DaemonCliError::InvalidArguments)?,
                );
                2
            }
            ("workflow", "list", "--after") if flags.after.is_none() => {
                flags.after = Some(parse_id(text_value(value)?)?);
                2
            }
            ("workflow", "list", "--limit") if flags.limit.is_none() => {
                let limit = text_value(value)?
                    .parse()
                    .map_err(|_| DaemonCliError::InvalidArguments)?;
                if !(1..=32).contains(&limit) {
                    return Err(DaemonCliError::InvalidArguments);
                }
                flags.limit = Some(limit);
                2
            }
            ("workflow", "reports", "--include-content") if !flags.include_content => {
                flags.include_content = true;
                1
            }
            ("context", "share", "--bundle") if flags.bundle.is_none() => {
                flags.bundle = Some(parse_id(text_value(value)?)?);
                2
            }
            ("context", "share", "--to") if flags.to.is_none() => {
                flags.to = Some(parse_id(text_value(value)?)?);
                2
            }
            ("session", "inspect", "--prompts") if !flags.prompts => {
                flags.prompts = true;
                1
            }
            ("prompt", "evaluate", "--candidate") if flags.candidate.is_none() => {
                flags.candidate = Some(text_value(value)?.to_string());
                2
            }
            ("prompt", "evaluate", "--suite") if flags.suite.is_none() => {
                flags.suite = Some(text_value(value)?.to_string());
                2
            }
            ("workflow", "plan_request", "--request-file") if flags.request_file.is_none() => {
                flags.request_file = Some(path()?);
                2
            }
            ("workflow", "planning_observation", "--query-file") if flags.query_file.is_none() => {
                flags.query_file = Some(path()?);
                2
            }
            _ if !token.starts_with("--") && positional.is_none() => {
                positional = Some(token);
                1
            }
            _ => return Err(DaemonCliError::InvalidArguments),
        };
        index += step;
    }
    let id = || {
        positional
            .ok_or(DaemonCliError::InvalidArguments)
            .and_then(parse_id)
    };
    let none = |present: bool| {
        if present {
            Err(DaemonCliError::InvalidArguments)
        } else {
            Ok(())
        }
    };
    let command = match (verb, action) {
        ("workflow", "submit") => {
            none(positional.is_some())?;
            WorkflowCommand::Submit {
                request_file: flags.request_file.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "operation") => WorkflowCommand::Operation { event_id: id()? },
        ("workflow", "list") => {
            none(positional.is_some())?;
            WorkflowCommand::List {
                after: flags.after,
                limit: flags.limit.unwrap_or(32),
            }
        }
        ("workflow", "readiness") => {
            none(positional.is_some())?;
            WorkflowCommand::Readiness
        }
        ("workflow", "qualify") => {
            none(positional.is_some())?;
            let slot_id = flags.slot_id.ok_or(DaemonCliError::InvalidArguments)?;
            let event_id = flags.event_id.ok_or(DaemonCliError::InvalidArguments)?;
            serde_json::from_value::<vibemuxd::workflow::service::QualificationRequest>(json!({
                "slot_id":slot_id,"event_id":event_id,
            }))
            .map_err(|_| DaemonCliError::InvalidArguments)?;
            WorkflowCommand::Qualify { slot_id, event_id }
        }
        ("workflow", "intake" | "followup") => {
            none(positional.is_some())?;
            let request_file = flags.request_file.ok_or(DaemonCliError::InvalidArguments)?;
            if action == "intake" {
                WorkflowCommand::Intake { request_file }
            } else {
                WorkflowCommand::Followup { request_file }
            }
        }
        ("workflow", "reports") => WorkflowCommand::Reports {
            workflow_id: id()?,
            after_sequence: flags.after_sequence.unwrap_or(0),
            include_content: flags.include_content,
        },
        ("workflow", "prepare") => {
            none(positional.is_some())?;
            WorkflowCommand::Prepare {
                request_file: flags.request_file.ok_or(DaemonCliError::InvalidArguments)?,
                policy_file: flags.policy_file.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "start") => {
            none(positional.is_some())?;
            WorkflowCommand::Start {
                contract: flags.contract.ok_or(DaemonCliError::InvalidArguments)?,
                request_id: flags.request_id.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "status") => WorkflowCommand::Status { workflow_id: id()? },
        ("workflow", "planning_profiles") => {
            none(positional.is_some())?;
            WorkflowCommand::PlanningProfiles
        }
        ("workflow", "plan_request") => {
            none(positional.is_some())?;
            WorkflowCommand::PlanRequest {
                request_file: flags.request_file.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "planning_observation") => {
            none(positional.is_some())?;
            WorkflowCommand::PlanningObservation {
                query_file: flags.query_file.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "supervisor_start") => {
            none(positional.is_some())?;
            WorkflowCommand::SupervisorStart {
                contract: flags.contract.ok_or(DaemonCliError::InvalidArguments)?,
                request_id: flags.request_id.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("workflow", "supervisor_status") => {
            WorkflowCommand::SupervisorStatus { workflow_id: id()? }
        }
        ("workflow", "pause") => WorkflowCommand::Pause { workflow_id: id()? },
        ("workflow", "cancel") => WorkflowCommand::Cancel { workflow_id: id()? },
        ("workflow", "purge") => WorkflowCommand::Purge { workflow_id: id()? },
        ("workflow", "export") => WorkflowCommand::Export {
            workflow_id: id()?,
            out: flags.out.ok_or(DaemonCliError::InvalidArguments)?,
        },
        ("slots", "list") => {
            none(positional.is_some())?;
            WorkflowCommand::SlotsList
        }
        ("context", "share") => {
            none(positional.is_some())?;
            WorkflowCommand::ContextShare {
                bundle_id: flags.bundle.ok_or(DaemonCliError::InvalidArguments)?,
                to_session: flags.to.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("session", "inspect") => WorkflowCommand::SessionInspect {
            session_id: id()?,
            prompts: flags.prompts,
        },
        ("session", "attach") => WorkflowCommand::SessionAttach { session_id: id()? },
        ("prompt", "evaluate") => {
            none(positional.is_some())?;
            WorkflowCommand::PromptEvaluate {
                candidate: flags.candidate.ok_or(DaemonCliError::InvalidArguments)?,
                suite: flags.suite.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("prompt", "edit") => {
            none(positional.is_some())?;
            WorkflowCommand::PromptEdit {
                request_file: flags.request_file.ok_or(DaemonCliError::InvalidArguments)?,
            }
        }
        ("prompt", "versions") => {
            none(positional.is_some())?;
            WorkflowCommand::PromptVersions
        }
        ("prompt", "rollback") => {
            none(positional.is_some())?;
            WorkflowCommand::PromptRollback
        }
        _ => return Err(DaemonCliError::InvalidArguments),
    };
    Ok(CliCommand::Workflow {
        project_root: flags.project_root,
        command,
    })
}

/// Runs one workflow command against the running daemon and returns its
/// JSON output. Input files are read and bounded first; an export
/// destination is checked before any page is requested.
pub async fn run_workflow(
    paths: &DaemonPaths,
    command: WorkflowCommand,
) -> Result<Value, DaemonCliError> {
    let documents = match &command {
        WorkflowCommand::Intake { request_file }
        | WorkflowCommand::Followup { request_file }
        | WorkflowCommand::Submit { request_file } => Some((
            read_document(
                request_file.clone(),
                MAX_WORKFLOW_REQUEST_BYTES + MAX_POLICY_BYTES,
            )
            .await?,
            Value::Null,
        )),
        WorkflowCommand::Prepare {
            request_file,
            policy_file,
        } => Some((
            read_document(request_file.clone(), MAX_WORKFLOW_REQUEST_BYTES).await?,
            read_document(policy_file.clone(), MAX_POLICY_BYTES).await?,
        )),
        WorkflowCommand::Export { out, .. } => {
            check_export_destination(out)?;
            None
        }
        _ => None,
    };
    let client = harness_client(paths).await?;
    let answer = match command {
        WorkflowCommand::Submit { .. } => {
            let (request, _) = documents.ok_or(DaemonCliError::InvalidArguments)?;
            json!({"ok":true,"operation":client.workflow_submit(request).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Operation { event_id } => {
            json!({"ok":true,"operation":client.workflow_operation(event_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::List { after, limit } => {
            json!({"ok":true,"workflow_index":client.workflow_list(after, limit).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Readiness => {
            json!({"ok":true,"readiness":client.workflow_readiness().await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Qualify { slot_id, event_id } => {
            json!({"ok":true,"qualification":client.workflow_qualify(json!({"slot_id":slot_id,"event_id":event_id})).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Intake { .. } => {
            let (request, _) = documents.ok_or(DaemonCliError::InvalidArguments)?;
            json!({"ok":true,"intake":client.workflow_intake(request).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Followup { .. } => {
            let (request, _) = documents.ok_or(DaemonCliError::InvalidArguments)?;
            json!({"ok":true,"followup":client.workflow_followup(request).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Reports {
            workflow_id,
            after_sequence,
            include_content,
        } => {
            json!({"ok":true,"worker_reports":client.workflow_reports(workflow_id, after_sequence, include_content).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Prepare { .. } => {
            let (request, policy) = documents.ok_or(DaemonCliError::InvalidArguments)?;
            let prepared = client
                .workflow_prepare(request, policy)
                .await
                .map_err(map_workflow_error)?;
            if prepared["outcome"] == "rejected" {
                let codes = prepared["violation_codes"]
                    .as_array()
                    .map(|codes| {
                        codes
                            .iter()
                            .filter_map(|code| code.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                return Err(DaemonCliError::ContractRejected(codes));
            }
            json!({"ok": true, "workflow": prepared})
        }
        WorkflowCommand::Start {
            contract,
            request_id,
        } => {
            json!({"ok": true, "workflow": client.workflow_start(&contract, request_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Status { workflow_id } => {
            json!({"ok": true, "workflow": client.workflow_status(workflow_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::SupervisorStart {
            contract,
            request_id,
        } => {
            json!({"ok": true, "workflow": client.workflow_supervisor_start(&contract, request_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::SupervisorStatus { workflow_id } => {
            json!({"ok": true, "supervisor": client.workflow_supervisor_status(workflow_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Pause { workflow_id } => {
            json!({"ok": true, "workflow": client.workflow_pause(workflow_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Cancel { workflow_id } => {
            json!({"ok": true, "workflow": client.workflow_cancel(workflow_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Purge { workflow_id } => {
            json!({"ok": true, "purge": client.workflow_purge_content(workflow_id).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::Export { workflow_id, out } => export(&client, workflow_id, &out).await?,
        WorkflowCommand::PlanningProfiles => {
            json!({"ok": true, "planning": client.workflow_planning_profiles().await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::PlanRequest { request_file } => {
            // The request document carries the pinned profile digest; the
            // daemon refuses a stale one before any prepare.
            let request =
                read_planning_document(&request_file, MAX_PLANNING_DOCUMENT_BYTES).await?;
            json!({"ok": true, "planning": client.workflow_plan_request(request).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::PlanningObservation { query_file } => {
            let query = read_planning_document(&query_file, MAX_PLANNING_QUERY_BYTES).await?;
            json!({"ok": true, "planning": client.workflow_planning_observation(query).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::SlotsList => {
            json!({"ok": true, "slots": client.workflow_slots().await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::ContextShare {
            bundle_id,
            to_session,
        } => {
            json!({"ok": true, "share": client.workflow_share(bundle_id, to_session).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::SessionInspect {
            session_id,
            prompts,
        } => {
            let inspection = client
                .workflow_session_inspect(session_id)
                .await
                .map_err(map_workflow_error)?;
            if prompts {
                let prompts = read_prompts(&client, session_id).await?;
                json!({"ok": true, "session": inspection, "prompts": prompts})
            } else {
                json!({"ok": true, "session": inspection})
            }
        }
        WorkflowCommand::SessionAttach { session_id } => {
            client
                .workflow_session_attach(session_id)
                .await
                .map_err(map_workflow_error)?;
            json!({"ok": true})
        }
        WorkflowCommand::PromptEvaluate { candidate, suite } => {
            json!({"ok": true, "evaluation": client.workflow_policy_evaluate(&candidate, &suite).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::PromptVersions => {
            json!({"ok": true, "versions": client.workflow_policy_versions().await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::PromptEdit { request_file } => {
            let edit = read_document(request_file, MAX_WORKFLOW_REQUEST_BYTES).await?;
            json!({"ok": true, "edit": client.workflow_contract_edit(edit).await.map_err(map_workflow_error)?})
        }
        WorkflowCommand::PromptRollback => {
            json!({"ok": true, "active": client.workflow_policy_rollback().await.map_err(map_workflow_error)?})
        }
    };
    Ok(answer)
}

/// Reads one planning document (request or query) from a file or `-`
/// (stdin), bounded before any byte reaches the daemon.
async fn read_planning_document(path: &Path, max_bytes: usize) -> Result<Value, DaemonCliError> {
    let source = if path.as_os_str() == "-" {
        PromptSource::Stdin
    } else {
        PromptSource::File(path.to_path_buf())
    };
    let text = read_prompt(source, max_bytes)
        .await
        .map_err(|error| match error {
            PromptReadError::Unavailable => DaemonCliError::PlanningDocumentUnavailable,
            PromptReadError::Invalid => DaemonCliError::PlanningDocumentInvalid,
        })?;
    serde_json::from_str(&text).map_err(|_| DaemonCliError::PlanningDocumentInvalid)
}

/// Reads every prompt of a session; the last one is the next prompt.
async fn read_prompts(
    client: &ControlClient,
    session_id: Uuid,
) -> Result<Vec<Value>, DaemonCliError> {
    let mut prompts = Vec::new();
    let mut index = 0;
    while index < MAX_SESSION_PROMPTS {
        let prompt = client
            .workflow_session_prompt(session_id, index)
            .await
            .map_err(map_workflow_error)?;
        let total = prompt["total"].as_u64().unwrap_or(0);
        prompts.push(prompt);
        index += 1;
        if u64::try_from(index).unwrap_or(u64::MAX) >= total {
            break;
        }
    }
    Ok(prompts)
}

/// Reads every export page and writes one document into `out`, which it
/// creates.
async fn export(
    client: &ControlClient,
    workflow_id: Uuid,
    out: &Path,
) -> Result<Value, DaemonCliError> {
    let mut items = Vec::new();
    let mut cursor = 0usize;
    let mut first: Option<Value> = None;
    let mut complete = false;
    for _ in 0..MAX_EXPORT_PAGES {
        let page = client
            .workflow_export(workflow_id, cursor)
            .await
            .map_err(map_workflow_error)?;
        if let Some(page_items) = page["items"].as_array() {
            items.extend(page_items.iter().cloned());
        }
        let next = page["next"].as_u64();
        if first.is_none() {
            first = Some(page);
        }
        match next {
            Some(next) => {
                cursor = usize::try_from(next).map_err(|_| DaemonCliError::InvalidArguments)?
            }
            None => {
                complete = true;
                break;
            }
        }
    }
    if !complete {
        return Err(DaemonCliError::Control {
            code: "cli_export_incomplete".to_string(),
        });
    }
    let first = first.unwrap_or(Value::Null);
    let document = json!({
        "schema_version": first["schema_version"],
        "workflow_id": workflow_id,
        "total_items": first["total_items"],
        "items": items,
    });
    let out = out.to_path_buf();
    let written = tokio::task::spawn_blocking(move || write_export(&out, &document))
        .await
        .map_err(|_| export_error())??;
    Ok(json!({
        "ok": true,
        "workflow_id": workflow_id,
        "items": written,
        "file": EXPORT_FILE_NAME,
    }))
}

/// The destination must not exist, or be an empty directory, so the
/// export never mixes with or overwrites existing files.
fn check_export_destination(out: &Path) -> Result<(), DaemonCliError> {
    match std::fs::symlink_metadata(out) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(export_error()),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            let mut entries = std::fs::read_dir(out).map_err(|_| export_error())?;
            if entries.next().is_some() {
                Err(DaemonCliError::Control {
                    code: "cli_export_destination_not_empty".to_string(),
                })
            } else {
                Ok(())
            }
        }
        Ok(_) => Err(DaemonCliError::Control {
            code: "cli_export_destination_not_empty".to_string(),
        }),
    }
}

fn write_export(out: &Path, document: &Value) -> Result<usize, DaemonCliError> {
    check_export_destination(out)?;
    std::fs::create_dir_all(out).map_err(|_| export_error())?;
    let encoded = serde_json::to_vec_pretty(document).map_err(|_| export_error())?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out.join(EXPORT_FILE_NAME))
        .map_err(|_| export_error())?;
    file.write_all(&encoded).map_err(|_| export_error())?;
    file.sync_all().map_err(|_| export_error())?;
    Ok(document["items"].as_array().map_or(0, Vec::len))
}

fn export_error() -> DaemonCliError {
    DaemonCliError::Control {
        code: "cli_export_write_failed".to_string(),
    }
}

/// Reads at most one byte beyond `limit` and parses one JSON document.
async fn read_document(path: PathBuf, limit: usize) -> Result<Value, DaemonCliError> {
    let bytes = tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
            .map(|_| bytes)
    })
    .await
    .map_err(|_| input_error("cli_input_unavailable"))?
    .map_err(|_| input_error("cli_input_unavailable"))?;
    if bytes.len() > limit {
        return Err(input_error("cli_input_too_large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| input_error("cli_input_invalid_json"))
}

fn input_error(code: &str) -> DaemonCliError {
    DaemonCliError::Control {
        code: code.to_string(),
    }
}

/// A daemon older than Control v6 lacks the operations; say so instead of
/// reporting stale runtime state.
fn map_workflow_error(error: ControlError) -> DaemonCliError {
    match error {
        ControlError::UnsupportedVersion => DaemonCliError::Control {
            code: error.code().to_string(),
        },
        other => map_control_error(other),
    }
}

fn parse_id(text: &str) -> Result<Uuid, DaemonCliError> {
    Uuid::parse_str(text)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(DaemonCliError::InvalidArguments)
}

fn text_value(value: Option<&OsString>) -> Result<&str, DaemonCliError> {
    value
        .and_then(|value| value.to_str())
        .ok_or(DaemonCliError::InvalidArguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(verb: &str, arguments: &[&str]) -> Result<WorkflowCommand, DaemonCliError> {
        let arguments: Vec<OsString> = arguments.iter().map(OsString::from).collect();
        match parse_workflow_arguments(verb, &arguments)? {
            CliCommand::Workflow { command, .. } => Ok(command),
            _ => Err(DaemonCliError::InvalidArguments),
        }
    }

    #[test]
    fn goal_queries_and_submission_have_bounded_unambiguous_arguments() {
        let event = Uuid::new_v4();
        let text = event.to_string();
        assert_eq!(
            parse("workflow", &["operation", &text]).unwrap(),
            WorkflowCommand::Operation { event_id: event }
        );
        assert_eq!(
            parse("workflow", &["list"]).unwrap(),
            WorkflowCommand::List {
                after: None,
                limit: 32
            }
        );
        assert_eq!(
            parse("workflow", &["list", "--after", &text, "--limit", "2"]).unwrap(),
            WorkflowCommand::List {
                after: Some(event),
                limit: 2
            }
        );
        assert_eq!(
            parse("workflow", &["readiness"]).unwrap(),
            WorkflowCommand::Readiness
        );
        assert_eq!(
            parse(
                "workflow",
                &["qualify", "--slot", "claude_worker", "--event-id", &text]
            )
            .unwrap(),
            WorkflowCommand::Qualify {
                slot_id: "claude_worker".into(),
                event_id: event,
            }
        );
        assert_eq!(
            parse("workflow", &["submit", "--request-file", "goal.json"]).unwrap(),
            WorkflowCommand::Submit {
                request_file: PathBuf::from("goal.json")
            }
        );
        for invalid in [
            vec!["list", "--limit", "0"],
            vec!["list", "--limit", "33"],
            vec!["list", "--limit", "2", "--limit", "3"],
            vec!["readiness", "--after", &text],
            vec!["qualify", "--slot", "claude_worker"],
            vec!["qualify", "--event-id", &text],
            vec!["qualify", "--slot", "../escape", "--event-id", &text],
            vec![
                "qualify",
                "--slot",
                "claude_worker",
                "--event-id",
                &text,
                "unexpected",
            ],
            vec![
                "qualify",
                "--slot",
                "claude_worker",
                "--event-id",
                "00000000-0000-0000-0000-000000000000",
            ],
            vec!["submit", "goal.json"],
            vec!["operation", "00000000-0000-0000-0000-000000000000"],
            vec![
                "submit",
                "--request-file",
                "goal.json",
                "--contract",
                "extra",
            ],
        ] {
            assert!(parse("workflow", &invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn intake_followups_and_report_reads_use_strict_document_arguments() {
        assert_eq!(
            parse("workflow", &["intake", "--request-file", "intake.json"]).expect("intake"),
            WorkflowCommand::Intake {
                request_file: PathBuf::from("intake.json")
            }
        );
        assert_eq!(
            parse("workflow", &["followup", "--request-file", "followup.json"]).expect("followup"),
            WorkflowCommand::Followup {
                request_file: PathBuf::from("followup.json")
            }
        );
        let id = Uuid::new_v4();
        let id_text = id.to_string();
        assert_eq!(
            parse(
                "workflow",
                &[
                    "reports",
                    &id.to_string(),
                    "--after-sequence",
                    "42",
                    "--include-content"
                ]
            )
            .expect("reports"),
            WorkflowCommand::Reports {
                workflow_id: id,
                after_sequence: 42,
                include_content: true
            }
        );
        for args in [
            vec!["intake"],
            vec!["followup", "--prompt", "untrusted"],
            vec!["reports", &id_text, "--after-sequence", "-1"],
            vec![
                "reports",
                &id_text,
                "--include-content",
                "--include-content",
            ],
        ] {
            assert!(parse("workflow", &args).is_err());
        }
    }

    #[test]
    fn every_command_parses_its_documented_form() {
        let id = Uuid::new_v4();
        let text = id.to_string();
        assert_eq!(
            parse("prompt", &["edit", "--request-file", "edit.json"]),
            Ok(WorkflowCommand::PromptEdit {
                request_file: PathBuf::from("edit.json")
            })
        );
        assert!(parse("prompt", &["edit", "--request-file", "edit.json", "extra"]).is_err());
        assert!(parse("prompt", &["edit", "--policy-file", "policy.json"]).is_err());
        assert_eq!(
            parse(
                "workflow",
                &[
                    "prepare",
                    "--request-file",
                    "r.json",
                    "--policy-file",
                    "p.json"
                ]
            ),
            Ok(WorkflowCommand::Prepare {
                request_file: PathBuf::from("r.json"),
                policy_file: PathBuf::from("p.json"),
            })
        );
        assert_eq!(
            parse(
                "workflow",
                &["start", "--contract", "ab", "--request-id", &text]
            ),
            Ok(WorkflowCommand::Start {
                contract: "ab".to_string(),
                request_id: id,
            })
        );
        assert_eq!(
            parse("workflow", &["status", &text]),
            Ok(WorkflowCommand::Status { workflow_id: id })
        );
        assert_eq!(
            parse("workflow", &["planning_profiles"]),
            Ok(WorkflowCommand::PlanningProfiles)
        );
        assert!(parse("workflow", &["planning_profiles", "extra"]).is_err());
        assert_eq!(
            parse("workflow", &["plan_request", "--request-file", "-"]),
            Ok(WorkflowCommand::PlanRequest {
                request_file: PathBuf::from("-")
            })
        );
        assert!(parse("workflow", &["plan_request"]).is_err());
        assert!(
            parse(
                "workflow",
                &["plan_request", "--request-file", "-", "extra"]
            )
            .is_err()
        );
        assert_eq!(
            parse(
                "workflow",
                &["planning_observation", "--query-file", "query.json"]
            ),
            Ok(WorkflowCommand::PlanningObservation {
                query_file: PathBuf::from("query.json")
            })
        );
        assert!(parse("workflow", &["planning_observation", "extra"]).is_err());
        assert_eq!(
            parse("workflow", &["export", &text, "--out", "dir"]),
            Ok(WorkflowCommand::Export {
                workflow_id: id,
                out: PathBuf::from("dir"),
            })
        );
        assert_eq!(parse("slots", &["list"]), Ok(WorkflowCommand::SlotsList));
        assert_eq!(
            parse("context", &["share", "--bundle", &text, "--to", &text]),
            Ok(WorkflowCommand::ContextShare {
                bundle_id: id,
                to_session: id,
            })
        );
        assert_eq!(
            parse("session", &["inspect", &text, "--prompts"]),
            Ok(WorkflowCommand::SessionInspect {
                session_id: id,
                prompts: true,
            })
        );
        assert_eq!(
            parse("session", &["attach", &text]),
            Ok(WorkflowCommand::SessionAttach { session_id: id })
        );
        assert_eq!(
            parse(
                "prompt",
                &["evaluate", "--candidate", "c1", "--suite", "s1"]
            ),
            Ok(WorkflowCommand::PromptEvaluate {
                candidate: "c1".to_string(),
                suite: "s1".to_string(),
            })
        );
        assert_eq!(
            parse("prompt", &["rollback"]),
            Ok(WorkflowCommand::PromptRollback)
        );
    }

    #[test]
    fn misplaced_or_missing_arguments_are_refused() {
        let text = Uuid::new_v4().to_string();
        for (verb, arguments) in [
            ("workflow", vec!["prepare", "--request-file", "r.json"]),
            ("workflow", vec!["start", "--contract", "ab"]),
            ("workflow", vec!["status"]),
            ("workflow", vec!["status", "not-a-uuid"]),
            ("workflow", vec!["status", &Uuid::nil().to_string()]),
            ("workflow", vec!["export", &text]),
            ("workflow", vec!["status", &text, "--prompts"]),
            ("slots", vec!["list", &text]),
            ("session", vec!["attach", &text, "--prompts"]),
            ("prompt", vec!["evaluate", "--suite", "s1"]),
            ("workflow", vec!["merge", &text]),
        ] {
            assert_eq!(
                parse(verb, &arguments),
                Err(DaemonCliError::InvalidArguments),
                "{verb} {arguments:?}"
            );
        }
    }

    #[test]
    fn the_export_destination_must_be_absent_or_empty() {
        let temp = tempfile::tempdir().expect("tempdir");
        let absent = temp.path().join("absent");
        assert_eq!(check_export_destination(&absent), Ok(()));
        let empty = temp.path().join("empty");
        std::fs::create_dir(&empty).expect("dir");
        assert_eq!(check_export_destination(&empty), Ok(()));
        std::fs::write(empty.join("keep.txt"), "user file").expect("file");
        assert_eq!(
            check_export_destination(&empty).map_err(|error| error.code().to_string()),
            Err("cli_export_destination_not_empty".to_string())
        );
        let file = temp.path().join("file.txt");
        std::fs::write(&file, "x").expect("file");
        assert!(check_export_destination(&file).is_err());
        let document = json!({"schema_version": 1, "items": [1, 2]});
        assert_eq!(write_export(&absent, &document), Ok(2));
        assert!(absent.join(EXPORT_FILE_NAME).is_file());
        // A second export into the now non-empty directory is refused.
        assert!(write_export(&absent, &document).is_err());
    }
}
