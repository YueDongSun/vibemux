//! Additive stdin bootstrap. Legacy CC Switch selection remains unchanged;
//! explicit gateway profiles are a mutually exclusive, secret-free source.

use std::{fmt, path::PathBuf};

use serde::Deserialize;

use crate::{
    gateway_profile::{GatewayProfile, load_gateway_profile},
    provider::{MAX_OUTPUT_TOKENS, ModelProvider, ProviderError, ProviderSelection, load_provider},
};

pub const MAX_BOOTSTRAP_BYTES: usize = 16 * 1024;
pub const DEFAULT_PROBE_OUTPUT_TOKENS: u32 = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bootstrap {
    #[serde(default)]
    pub bound_role: Option<crate::bound_role::BoundRole>,
    pub mode: String,
    #[serde(default)]
    pub cc_switch_database: Option<PathBuf>,
    #[serde(default)]
    pub selection: Option<ProviderSelection>,
    #[serde(default)]
    pub gateway_profile: Option<GatewayProfile>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub peer_id: Option<String>,
    #[serde(default)]
    pub bearer_token: Option<String>,
}

impl fmt::Debug for Bootstrap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Bootstrap")
            .field("gateway_profile", &self.gateway_profile.is_some())
            .field("legacy_selection", &self.selection.is_some())
            .finish_non_exhaustive()
    }
}

impl Bootstrap {
    pub fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BOOTSTRAP_BYTES {
            return Err("peer_input_too_large");
        }
        let bootstrap: Self =
            serde_json::from_slice(bytes).map_err(|_| "peer_invalid_bootstrap")?;
        bootstrap.validate()?;
        Ok(bootstrap)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if let Some(route) = &self.bound_role {
            if self.mode != "serve"
                || self.gateway_profile.is_some()
                || self.selection.is_some()
                || self.cc_switch_database.is_some()
                || self.max_output_tokens.is_some()
            {
                return Err("peer_conflicting_provider_source");
            }
            route.binding().map_err(|_| "peer_gateway_route_invalid")?;
            return Ok(());
        }
        if self.gateway_profile.is_some()
            && (self.cc_switch_database.is_some() || self.selection.is_some())
        {
            return Err("peer_conflicting_provider_sources");
        }
        if self
            .max_output_tokens
            .is_some_and(|bound| bound == 0 || bound > MAX_OUTPUT_TOKENS)
            || (self.max_output_tokens.is_some() && self.mode != "probe")
        {
            return Err("peer_probe_bounds_invalid");
        }
        match self.mode.as_str() {
            "inventory" => {
                if self.gateway_profile.is_some() {
                    return Err("peer_gateway_inventory_unsupported");
                }
                if self.cc_switch_database.is_none() {
                    return Err("peer_provider_required");
                }
            }
            "probe" | "serve" => {
                if let Some(profile) = &self.gateway_profile {
                    profile
                        .validate()
                        .map_err(|_| "provider_configuration_unavailable")?;
                } else if self.cc_switch_database.is_none() || self.selection.is_none() {
                    return Err("peer_provider_required");
                }
            }
            _ => return Err("peer_unknown_mode"),
        }
        Ok(())
    }

    pub fn probe_output_tokens(&self) -> u32 {
        self.max_output_tokens
            .unwrap_or(DEFAULT_PROBE_OUTPUT_TOKENS)
    }

    pub fn load_provider(&self) -> Result<ModelProvider, ProviderError> {
        self.validate().map_err(|_| ProviderError::Configuration)?;
        if let Some(profile) = &self.gateway_profile {
            return load_gateway_profile(profile);
        }
        load_provider(
            self.cc_switch_database
                .as_deref()
                .ok_or(ProviderError::Configuration)?,
            self.selection
                .as_ref()
                .ok_or(ProviderError::Configuration)?,
        )
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
