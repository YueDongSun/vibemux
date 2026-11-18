#![forbid(unsafe_code)]
//! Optional out-of-process model peer. It never receives a core writer handle.

pub mod aag_gateway;
pub mod executor;
pub mod provider;

pub mod bootstrap;
pub mod bound_role;
pub mod gateway_profile;
mod provider_response;
