//! Explicit, secret-free gateway configuration. Only this load boundary resolves
//! the named credential; profiles never read vendor or CC Switch state.

use std::fmt;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::provider::{ApiKind, ModelProvider, ProviderError};

pub const GATEWAY_PROFILE_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GatewayProtocol {
    AnthropicMessages,
    OpenaiChatCompletions,
    OpenaiResponses,
    GeminiGenerateContent,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnthropicAuth {
    #[default]
    XApiKey,
    Bearer,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayProfile {
    pub schema_version: u32,
    pub label: String,
    pub endpoint: String,
    pub model: String,
    pub protocol: GatewayProtocol,
    pub credential_env: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_auth: Option<AnthropicAuth>,
}

impl fmt::Debug for GatewayProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GatewayProfile")
            .field("schema_version", &self.schema_version)
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl GatewayProfile {
    pub fn validate(&self) -> Result<(), ProviderError> {
        self.validated_endpoint().map(|_| ())
    }

    fn validated_endpoint(&self) -> Result<Url, ProviderError> {
        if self.schema_version != GATEWAY_PROFILE_SCHEMA_VERSION
            || self.label.trim().is_empty()
            || self.label.len() > 128
            || self.label.chars().any(char::is_control)
            || self.model.is_empty()
            || self.model.len() > 256
            || self
                .model
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || matches!(self.model.as_str(), "." | "..")
            || !valid_environment_name(&self.credential_env)
            || (self.protocol != GatewayProtocol::AnthropicMessages
                && self.anthropic_auth.is_some())
            || self.endpoint.len() > 1024
            || self
                .endpoint
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(ProviderError::Configuration);
        }
        let mut endpoint = Url::parse(&self.endpoint).map_err(|_| ProviderError::Configuration)?;
        if endpoint.scheme() != "http"
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || endpoint.path() != "/"
            || endpoint
                .port_or_known_default()
                .is_none_or(|port| port == 0)
        {
            return Err(ProviderError::Configuration);
        }
        match endpoint.host() {
            Some(Host::Ipv4(address)) if address.is_loopback() => {}
            Some(Host::Ipv6(address)) if address.is_loopback() => {}
            Some(Host::Domain("localhost")) => {
                // Do not let an altered hosts/DNS entry turn a loopback grant
                // into permission to send the gateway credential elsewhere.
                endpoint
                    .set_host(Some("127.0.0.1"))
                    .map_err(|_| ProviderError::Configuration)?;
            }
            _ => return Err(ProviderError::Configuration),
        }
        let path = match self.protocol {
            GatewayProtocol::AnthropicMessages => "/v1/messages".to_string(),
            GatewayProtocol::OpenaiChatCompletions => "/v1/chat/completions".to_string(),
            GatewayProtocol::OpenaiResponses => "/v1/responses".to_string(),
            GatewayProtocol::GeminiGenerateContent => format!(
                "/v1beta/models/{}:generateContent",
                encode_model_segment(&self.model)
            ),
        };
        endpoint.set_path(&path);
        Ok(endpoint)
    }
}

fn valid_environment_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn encode_model_segment(model: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(model.len());
    for byte in model.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    encoded
}

pub fn load_gateway_profile(profile: &GatewayProfile) -> Result<ModelProvider, ProviderError> {
    load_with_credential(profile, |name| std::env::var(name).ok())
}

fn load_with_credential(
    profile: &GatewayProfile,
    credential: impl FnOnce(&str) -> Option<String>,
) -> Result<ModelProvider, ProviderError> {
    let endpoint = profile.validated_endpoint()?;
    let key = credential(&profile.credential_env).ok_or(ProviderError::CredentialUnavailable)?;
    if key.is_empty()
        || key.len() > 8192
        || !key.is_ascii()
        || key
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(ProviderError::CredentialInvalid);
    }
    let (kind, header) = match profile.protocol {
        GatewayProtocol::AnthropicMessages => (
            ApiKind::Anthropic,
            match profile.anthropic_auth.unwrap_or_default() {
                AnthropicAuth::XApiKey => "x-api-key",
                AnthropicAuth::Bearer => "authorization",
            },
        ),
        GatewayProtocol::OpenaiChatCompletions => (ApiKind::ChatCompletions, "authorization"),
        GatewayProtocol::OpenaiResponses => (ApiKind::Responses, "authorization"),
        GatewayProtocol::GeminiGenerateContent => (ApiKind::Gemini, "x-goog-api-key"),
    };
    ModelProvider::new(
        &profile.label,
        &profile.model,
        endpoint,
        key,
        header,
        kind,
        true,
    )
}

#[cfg(test)]
#[path = "gateway_profile_tests.rs"]
mod tests;
