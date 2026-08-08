//! Core library for `mcp-openalex`.
//!
//! All domain logic lives here so it is testable and reusable across surfaces.
//! The binary crate (`mcp-openalex`) is a thin entry point that wires these
//! modules together; the CLI and the MCP server both call [`ops`] so their
//! behavior is identical (FR-028).
//!
//! Layers:
//! - [`config`]    — typed configuration (figment + etcetera XDG dirs).
//! - [`telemetry`] — tracing + OpenTelemetry setup (one observability stack).
//! - [`error`]     — typed library errors (thiserror).
//! - [`entity`]    — the static registry of the 24 OpenAlex entity types.
//! - [`cache`]     — disk TTL cache for responses and PDFs.
//! - [`client`]    — OpenAlex HTTP client (URL, cache, retry, timeout).
//! - [`ops`]       — generic operations shared by CLI and MCP.
//! - [`skill`]     — self-describing usage document.
//! - [`api`]       — axum health endpoints.
//! - [`mcp`]       — rmcp MCP server (stdio + streamable HTTP).
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod api;
pub mod cache;
pub mod client;
pub mod config;
pub mod entity;
pub mod error;
pub mod mcp;
pub mod ops;
pub mod skill;
pub mod telemetry;

pub use client::{OpenAlexClient, RateLimitStatus};
pub use config::Config;
pub use entity::EntityType;
pub use error::CoreError;
pub use ops::{ListParams, ListResult};
pub use skill::skill_doc;

/// Crate version, injected by Cargo at build time.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Resolve when the process receives SIGINT (Ctrl-C) or, on unix, SIGTERM.
///
/// Use as the future passed to `axum::serve(..).with_graceful_shutdown(..)`.
pub async fn shutdown_signal() {
    use tokio::signal;

    let ctrl_c = async {
        signal::ctrl_c().await.expect("install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
