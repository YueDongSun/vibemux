//! Process ownership for explicitly configured out-of-process A2A model peers.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::json;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;
use vibemux_a2a::{
    task_client::{TaskClient, TaskClientConfig},
    task_contract::{PeerCredential, TaskBinding, TaskGatewayError},
};
use vibemux_model_peer::{bound_role::BoundRole, provider::ProviderSelection};
use vibemux_workflow::gateway::{GatewayConfig, ModelCallReceipt, RouteRole};

const PEER_START_DEADLINE: Duration = Duration::from_secs(10);
const PEER_STOP_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(untagged)]
pub enum ModelPeerConfig {
    Legacy {
        selection: ProviderSelection,
        binding: TaskBinding,
    },
    Aag {
        supplier_ref: String,
        binding: TaskBinding,
    },
}
impl ModelPeerConfig {
    pub fn binding(&self) -> TaskBinding {
        match self {
            Self::Legacy { binding, .. } | Self::Aag { binding, .. } => *binding,
        }
    }
    fn identity(&self) -> &str {
        match self {
            Self::Legacy { selection, .. } => &selection.provider_id,
            Self::Aag { supplier_ref, .. } => supplier_ref,
        }
    }
}
#[derive(Deserialize)]
struct Ready {
    ready: bool,
    peer_id: String,
    base_url: String,
    process_id: u32,
}
pub struct ModelPeerProcess {
    pub peer_id: String,
    pub client: TaskClient,
    pub process_id: u32,
    bound_role: Option<BoundRole>,
    child: Child,
    input: ChildStdin,
    diagnostics: Option<JoinHandle<()>>,
}

impl ModelPeerProcess {
    pub async fn start(
        service: &SupervisorConfig,
        role: &str,
        config: &ModelPeerConfig,
    ) -> Result<Self, TaskGatewayError> {
        let executable = &service.model_peer_executable;
        if !executable.is_absolute() {
            return Err(TaskGatewayError::InvalidRequest);
        }
        let bound_role = service.bound_role(role, config)?;
        let peer_id = format!("{}_{}", role, uuid::Uuid::new_v4().simple());
        let token =
            uuid::Uuid::new_v4().simple().to_string() + &uuid::Uuid::new_v4().simple().to_string();
        let mut command = Command::new(executable);
        command
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let request = if let Some(bound) = &bound_role {
            // The configured name is resolved only in the trusted daemon. Never
            // install an operator-selected environment variable name in a child.
            let value = std::env::var(&bound.config.credential_env)
                .map_err(|_| TaskGatewayError::Unauthorized)?;
            const CHILD_CREDENTIAL: &str = "AAG_SUPERVISOR_CREDENTIAL";
            command.env(CHILD_CREDENTIAL, value);
            let mut child = bound.clone();
            child.config.credential_env = CHILD_CREDENTIAL.into();
            json!({"mode":"serve","bound_role":child,"peer_id":peer_id,"bearer_token":token})
        } else {
            let ModelPeerConfig::Legacy { selection, .. } = config else {
                return Err(TaskGatewayError::InvalidRequest);
            };
            json!({"mode":"serve","cc_switch_database":service.cc_switch_database,"selection":selection,"peer_id":peer_id,"bearer_token":token})
        };
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        let mut child = command.spawn().map_err(|_| TaskGatewayError::Server)?;
        let mut input = child.stdin.take().ok_or(TaskGatewayError::Server)?;
        let stdout = child.stdout.take().ok_or(TaskGatewayError::Server)?;
        let mut stderr = child.stderr.take().ok_or(TaskGatewayError::Server)?;
        let diagnostics = tokio::spawn(async move {
            let mut buffer = [0; 4096];
            loop {
                match stderr.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });
        let bootstrap = async {
            let mut bytes =
                serde_json::to_vec(&request).map_err(|_| TaskGatewayError::InvalidRequest)?;
            bytes.push(b'\n');
            input
                .write_all(&bytes)
                .await
                .map_err(|_| TaskGatewayError::Server)?;
            input.flush().await.map_err(|_| TaskGatewayError::Server)?;
            let mut line = String::new();
            BufReader::new(stdout.take(4097))
                .read_line(&mut line)
                .await
                .map_err(|_| TaskGatewayError::Server)?;
            if line.len() > 4096 {
                return Err(TaskGatewayError::Protocol);
            }
            let ready: Ready =
                serde_json::from_str(&line).map_err(|_| TaskGatewayError::Protocol)?;
            if !ready.ready || ready.peer_id != peer_id || Some(ready.process_id) != child.id() {
                return Err(TaskGatewayError::Protocol);
            }
            let client = TaskClient::connect(
                &ready.base_url,
                TaskClientConfig {
                    allowed_origins: vec![ready.base_url.clone()],
                    credential: PeerCredential {
                        subject: "supervisor".into(),
                        bearer_token: token,
                    },
                    preferred_bindings: vec![config.binding()],
                },
            )
            .await?;
            Ok((client, ready.process_id))
        };
        match timeout(PEER_START_DEADLINE, bootstrap).await {
            Ok(Ok((client, process_id))) => Ok(Self {
                peer_id,
                client,
                process_id,
                bound_role,
                child,
                input,
                diagnostics: Some(diagnostics),
            }),
            result => {
                let _ = child.start_kill();
                let _ = timeout(PEER_STOP_DEADLINE, child.wait()).await;
                diagnostics.abort();
                let _ = diagnostics.await;
                Err(match result {
                    Ok(Err(e)) => e,
                    _ => TaskGatewayError::Deadline,
                })
            }
        }
    }
    pub fn check_artifact(
        &self,
        artifact: &mut Value,
        request_id: &str,
    ) -> Result<(), TaskGatewayError> {
        if let Some(route) = &self.bound_role {
            let raw = artifact
                .get("gateway_receipt_json")
                .and_then(Value::as_str)
                .ok_or(TaskGatewayError::Protocol)?;
            let receipt: ModelCallReceipt =
                serde_json::from_str(raw).map_err(|_| TaskGatewayError::Protocol)?;
            let call_id = Uuid::parse_str(request_id).map_err(|_| TaskGatewayError::Protocol)?;
            let identity = route.validate_receipt(&receipt, call_id)?;
            artifact["gateway_observed"] = json!({
                "call_id":call_id,"requested_selector":receipt.requested_alias,
                "supplier_ref":identity.supplier_ref,"provider_ref":identity.provider_ref,"endpoint_ref":identity.endpoint_ref,
                "upstream_model_attestation":"unavailable"
            });
        }
        Ok(())
    }

    pub async fn shutdown(mut self) -> Result<(), TaskGatewayError> {
        let _ = self.input.write_all(b"shutdown\n").await;
        let _ = self.input.flush().await;
        let result = match timeout(PEER_STOP_DEADLINE, self.child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            _ => {
                let _ = self.child.start_kill();
                match timeout(PEER_STOP_DEADLINE, self.child.wait()).await {
                    Ok(Ok(_)) => Err(TaskGatewayError::Deadline),
                    _ => Err(TaskGatewayError::Server),
                }
            }
        };
        if let Some(diagnostics) = self.diagnostics.take() {
            diagnostics.abort();
            let _ = diagnostics.await;
        }
        result
    }
}
impl Drop for ModelPeerProcess {
    fn drop(&mut self) {
        if let Some(task) = self.diagnostics.take() {
            task.abort();
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupervisorConfig {
    pub project_id: vibemux_types::ProjectId,
    pub project_root: PathBuf,
    pub git_executable: PathBuf,
    pub base_commit: String,
    pub model_peer_executable: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cc_switch_database: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aag_gateway: Option<GatewayConfig>,
    pub planner: ModelPeerConfig,
    pub worker: ModelPeerConfig,
    pub reviewer: ModelPeerConfig,
}

impl SupervisorConfig {
    pub fn validate_roles(&self) -> Result<(), TaskGatewayError> {
        if self.worker.identity() == self.reviewer.identity() {
            return Err(TaskGatewayError::InvalidRequest);
        }
        for (role, peer) in [
            ("planner", &self.planner),
            ("worker", &self.worker),
            ("reviewer", &self.reviewer),
        ] {
            self.bound_role(role, peer)?;
        }
        Ok(())
    }

    fn bound_role(
        &self,
        role: &str,
        peer: &ModelPeerConfig,
    ) -> Result<Option<BoundRole>, TaskGatewayError> {
        match (&self.aag_gateway, &self.cc_switch_database, peer) {
            (None, Some(database), ModelPeerConfig::Legacy { .. }) if database.is_absolute() => {
                Ok(None)
            }
            (Some(config), None, ModelPeerConfig::Aag { supplier_ref, .. }) => {
                let role = match role {
                    "planner" => RouteRole::Supervisor,
                    "worker" => RouteRole::WorkerA,
                    "reviewer" => RouteRole::Reviewer,
                    _ => return Err(TaskGatewayError::InvalidRequest),
                };
                let route = BoundRole {
                    config: config.clone(),
                    role,
                    supplier_ref: supplier_ref.clone(),
                };
                route.binding()?;
                Ok(Some(route))
            }
            _ => Err(TaskGatewayError::InvalidRequest),
        }
    }
}

#[cfg(test)]
mod aag_config_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn aag_roles_require_one_source_and_distinct_supplier_identities() {
        let mut cfg: Value = serde_json::from_str(include_str!(
            "../../../docs/examples/aag_supervisor_config.json"
        ))
        .unwrap();
        let c = &mut cfg["supervisor"];
        c["project_id"] = json!(uuid::Uuid::new_v4());
        let parse = |v: &Value| serde_json::from_value::<SupervisorConfig>(v.clone()).unwrap();
        parse(c).validate_roles().expect("three bound roles");
        for (key, value) in [
            ("aag_gateway", Value::Null),
            ("cc_switch_database", json!("/tmp/legacy.sqlite")),
            (
                "reviewer",
                json!({"supplier_ref":"worker_supplier","binding":"http_json"}),
            ),
            (
                "reviewer",
                json!({"selection":{"app_type":"claude","provider_id":"reviewer"},"binding":"http_json"}),
            ),
        ] {
            let mut bad = c.clone();
            bad[key] = value;
            assert!(parse(&bad).validate_roles().is_err());
        }
        let mut disabled = c.clone();
        disabled["aag_gateway"]["live_admission"] = json!("disabled");
        assert!(parse(&disabled).validate_roles().is_err());
    }
}
