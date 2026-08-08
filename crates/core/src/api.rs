//! HTTP health endpoints (axum).
//!
//! The MVP exposes no project REST API (spec: no web UI, no project REST
//! surface). This module provides only health endpoints so the MCP HTTP
//! deployment can be probed by an orchestrator or reverse proxy:
//! `/health/live` + `/health/ready`, with a `/health` alias for liveness.
//! Each returns the crate version.

use std::sync::Arc;

use axum::{Json, Router, extract::State, routing::get};
use serde::Serialize;
use tower_http::trace::TraceLayer;

use crate::{config::Config, error::CoreError};

/// Shared application state for the health router. `Clone` is cheap: `Config`
/// is behind `Arc`.
#[derive(Clone)]
pub struct AppState {
    /// Shared, read-only configuration.
    pub config: Arc<Config>,
}

impl AppState {
    /// Build state from an owned config.
    ///
    /// # Errors
    /// Currently infallible, but returns `Result` for parity with a future
    /// stateful build (e.g. constructing an upstream client).
    pub fn new(config: Config) -> Result<Self, CoreError> {
        Ok(Self {
            config: Arc::new(config),
        })
    }
}

/// Build the health router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/health", get(live)) // liveness alias
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

/// Liveness: the process is up. Never touches dependencies.
async fn live() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: crate::VERSION,
    })
}

/// Readiness: OpenAlex reachability is not probed here to keep readiness cheap
/// and dependency-free (the upstream is checked lazily per request).
async fn ready(State(_state): State<AppState>) -> Json<Health> {
    Json(Health {
        status: "ready",
        version: crate::VERSION,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt; // for `oneshot`

    fn test_state() -> AppState {
        AppState::new(Config::default()).expect("state")
    }

    #[tokio::test]
    async fn health_returns_ok() {
        let app = router(test_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health/live")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn ready_returns_ok() {
        let app = router(test_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
}
