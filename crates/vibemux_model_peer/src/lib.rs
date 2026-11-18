#![forbid(unsafe_code)]
//! Optional out-of-process model peer. It never receives a core writer handle.

pub mod executor;
pub mod provider;

pub mod bootstrap;
pub mod gateway_profile;
mod provider_response;
