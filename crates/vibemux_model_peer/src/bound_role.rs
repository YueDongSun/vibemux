//! Request-scoped AAG evidence for one canonical A2A supervisor role.
use serde::{Deserialize, Serialize};

use tokio::sync::watch;
use uuid::Uuid;
use vibemux_a2a::TaskGatewayError;
use vibemux_workflow::{
    Sha256Digest,
    gateway::{
        CallCorrelation, CallOutcome, GatewayConfig, LiveAdmission, ModelCallReceipt,
        ProviderAttribution, RouteBinding, RouteRole,
    },
    gateway_receipt::{AssociationKind, CredentialMode, RoutingIdentity, safe_reference},
};

use crate::{
    aag_gateway::{
        Aag_Call_Class, Aag_Call_Request, Aag_Credential, Aag_Gateway_Error, Aag_Model_Gateway,
    },
    provider::{ModelCompletion, parse_model_json},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundRole {
    pub config: GatewayConfig,
    pub role: RouteRole,
    pub supplier_ref: String,
}

impl BoundRole {
    pub fn binding(&self) -> Result<&RouteBinding, TaskGatewayError> {
        self.config
            .validate()
            .map_err(|_| TaskGatewayError::InvalidRequest)?;
        let binding = self
            .config
            .binding(self.role)
            .ok_or(TaskGatewayError::InvalidRequest)?;
        if self.config.live_admission != LiveAdmission::BoundReceiptV2
            || !self.config.strict_routing
            || !binding.protocol.adapter_supported()
            || binding
                .model_alias
                .strip_prefix("precise:")
                .is_none_or(|model| model.is_empty())
            || safe_reference(&self.supplier_ref).as_deref() != Some(self.supplier_ref.as_str())
        {
            return Err(TaskGatewayError::InvalidRequest);
        }
        Ok(binding)
    }

    pub fn validate_receipt<'a>(
        &self,
        receipt: &'a ModelCallReceipt,
        call_id: Uuid,
    ) -> Result<&'a RoutingIdentity, TaskGatewayError> {
        let binding = self.binding()?;
        let ProviderAttribution::GatewayObserved(observed) = &receipt.effective_provider else {
            return Err(TaskGatewayError::Protocol);
        };
        let identity = observed.selected_identity();
        if receipt.call_id != call_id
            || receipt.role != self.role
            || receipt.requested_alias != binding.model_alias
            || receipt.protocol != binding.protocol
            || receipt.outcome != CallOutcome::Completed
            || receipt.response_sha256.is_none()
            || observed
                .receipt()
                .routing_receipt
                .requested_selector
                .as_deref()
                != Some(binding.model_alias.as_str())
            || identity.association != AssociationKind::SupplierEndpoint
            || identity.supplier_ref.as_deref() != Some(self.supplier_ref.as_str())
            || identity.endpoint_ref.is_none()
            || identity.provider_ref.is_none()
            || observed.selected_attempt().credential_mode != CredentialMode::StoredKey
            || Some(observed.wire_model()) != binding.model_alias.strip_prefix("precise:")
        {
            return Err(TaskGatewayError::Protocol);
        }
        Ok(identity)
    }
}

pub struct BoundModel {
    pub route: BoundRole,
    gateway: Aag_Model_Gateway,
    digest: Sha256Digest,
}

impl BoundModel {
    pub fn new(route: BoundRole) -> Result<Self, TaskGatewayError> {
        route.binding()?;
        let credential =
            Aag_Credential::named(&route.config).map_err(|_| TaskGatewayError::Unauthorized)?;
        let bytes =
            serde_json::to_vec(&route.config).map_err(|_| TaskGatewayError::InvalidRequest)?;
        let digest = Sha256Digest::of(&bytes);
        let gateway = Aag_Model_Gateway::new(route.config.clone(), digest, credential)
            .map_err(|_| TaskGatewayError::InvalidRequest)?;
        Ok(Self {
            route,
            gateway,
            digest,
        })
    }

    pub async fn complete(
        &self,
        role: &str,
        request_id: &str,
        context_id: &str,
        system: &str,
        user: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<(ModelCompletion, String), TaskGatewayError> {
        let role_matches = matches!(
            (role, self.route.role),
            ("planner", RouteRole::Supervisor)
                | ("worker", RouteRole::WorkerA)
                | ("reviewer", RouteRole::Reviewer)
        );
        if !role_matches {
            return Err(TaskGatewayError::InvalidRequest);
        }
        let call_id = Uuid::parse_str(request_id).map_err(|_| TaskGatewayError::InvalidRequest)?;
        let workflow_id =
            Uuid::parse_str(context_id).map_err(|_| TaskGatewayError::InvalidRequest)?;
        let result = self
            .gateway
            .call(
                Aag_Call_Request {
                    class: Aag_Call_Class::Live,
                    role: self.route.role,
                    correlation: CallCorrelation {
                        workflow_id,
                        call_id,
                        attempt: 1,
                    },
                    expected_config_digest: self.digest,
                    expected_route_generation: None,
                    system: system.into(),
                    user: user.into(),
                    stream: false,
                },
                cancel,
            )
            .await;
        if let Some(error) = result.error {
            use Aag_Gateway_Error::*;
            return Err(match error {
                CredentialInvalid | CredentialUnavailable => TaskGatewayError::Unauthorized,
                Deadline => TaskGatewayError::Deadline,
                HttpStatus
                | ConnectFailed
                | TransportAmbiguous
                | ObservationUnavailable
                | ReceiptUnavailable => TaskGatewayError::Transport,
                ReceiptEntropyUnavailable | ReceiptClockUnavailable => TaskGatewayError::Internal,
                UnsupportedProtocol | LiveAttestationUnavailable => TaskGatewayError::Unsupported,
                _ => TaskGatewayError::Protocol,
            });
        }
        let (Some(receipt), Some(output)) = (result.receipt, result.completion) else {
            return Err(TaskGatewayError::Protocol);
        };
        self.route.validate_receipt(&receipt, call_id)?;
        if output.tool_call_requested
            || !matches!(
                output.finish_reason.as_deref(),
                Some("stop" | "end_turn" | "stop_sequence")
            )
        {
            return Err(TaskGatewayError::Protocol);
        }
        let value = parse_model_json(&output.text).map_err(|_| TaskGatewayError::Protocol)?;
        // A2A Data uses protobuf Struct numbers. Preserve the exact receipt
        // bytes, including integer counters, while it crosses that boundary.
        let evidence = serde_json::to_string(&receipt).map_err(|_| TaskGatewayError::Protocol)?;
        let response_sha256 = receipt
            .response_sha256
            .ok_or(TaskGatewayError::Protocol)?
            .to_hex();
        Ok((
            ModelCompletion {
                value,
                model: receipt.requested_alias,
                elapsed_ms: receipt.elapsed_ms,
                input_tokens: output.usage.input_tokens,
                output_tokens: output.usage.output_tokens,
                response_sha256,
            },
            evidence,
        ))
    }
}
