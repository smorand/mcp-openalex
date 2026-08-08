//! Typed library errors.
//!
//! The library exposes a concrete [`CoreError`] enum (thiserror) so callers can
//! match on failure kinds. The binary converts these into `anyhow::Error` at
//! its boundary. Never expose `Box<dyn Error>` or `anyhow::Error` here.
//!
//! Large underlying errors (`figment::Error`, `reqwest::Error`,
//! `serde_json::Error`, `std::io::Error`) are boxed so the enum stays small and
//! `?` propagation does not `memcpy` a fat value (`clippy::result_large_err`).
//! We use `#[source]` + a hand-written `From` rather than `#[from] Box<..>`:
//! thiserror's `#[from]` does not auto-box, so `#[from] Box<E>` would only
//! implement `From<Box<E>>`, breaking `?` on a bare `E`.
//!
//! Error messages are the exact strings the CLI and MCP surfaces surface to
//! users (spec Section 6); do not reword them without updating the E2E suite.

use crate::entity::{autocomplete_types_list, entity_types_list};

/// Errors returned by the core library.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// Configuration could not be loaded or parsed.
    #[error("config error: {0}")]
    Config(#[source] Box<figment::Error>),

    /// A base/XDG directory could not be resolved.
    #[error("directory resolution failed: {0}")]
    Dirs(String),

    /// The requested entity type is not one of the valid types.
    #[error("invalid entity type '{name}'. valid types: {types}", name = .0, types = entity_types_list())]
    UnknownEntity(String),

    /// The autocomplete type is not one of the supported types.
    #[error("autocomplete type '{name}' is not supported. valid types: {types}", name = .0, types = autocomplete_types_list())]
    InvalidAutocompleteType(String),

    /// An autocomplete query was empty.
    #[error("query must not be empty")]
    EmptyQuery,

    /// A text classification was requested without a title.
    #[error("--title is required")]
    MissingTitle,

    /// A list parameter was outside its allowed range.
    #[error("{0}")]
    ParamOutOfRange(String),

    /// The upstream returned 404.
    #[error("entity not found")]
    NotFound,

    /// The upstream returned 400; the message is the OpenAlex error text.
    #[error("{0}")]
    Upstream(String),

    /// The upstream returned 429 after all retry attempts were exhausted.
    #[error("rate limited{}", .retry_after.as_ref().map(|r| format!(" (retry after {r})")).unwrap_or_default())]
    RateLimited {
        /// The `Retry-After` header value, if the server provided one.
        retry_after: Option<String>,
    },

    /// The request exceeded the configured per-request timeout.
    #[error("request timed out")]
    Timeout,

    /// The connection was refused or DNS resolution failed.
    #[error("openalex unreachable")]
    Unreachable,

    /// The work has no open-access PDF location.
    #[error("no OA PDF available")]
    NoOaPdf,

    /// The downloaded content type is not `application/pdf`.
    #[error("content-type is not application/pdf")]
    BadContentType(String),

    /// The target directory is not writable.
    #[error("target directory is not writable: {0}")]
    NotWritable(String),

    /// The download ended before the full body was received.
    #[error("download incomplete")]
    DownloadIncomplete,

    /// The pagination cursor expired mid-run.
    #[error("cursor expired during pagination")]
    CursorExpired,

    /// An outbound HTTP request failed for an unclassified reason.
    #[error("http request failed: {0}")]
    Http(#[source] Box<reqwest::Error>),

    /// A filesystem operation failed.
    #[error("io error: {0}")]
    Io(#[source] Box<std::io::Error>),

    /// JSON parsing of an upstream response failed.
    #[error("failed to parse response: {0}")]
    Serde(#[source] Box<serde_json::Error>),
}

impl From<figment::Error> for CoreError {
    fn from(e: figment::Error) -> Self {
        Self::Config(Box::new(e))
    }
}

impl From<reqwest::Error> for CoreError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(Box::new(e))
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(Box::new(e))
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Serde(Box::new(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_entity_lists_all_types() {
        let msg = CoreError::UnknownEntity("widgets".to_string()).to_string();
        assert!(msg.contains("invalid entity type 'widgets'"));
        assert!(msg.contains("works"));
        assert!(msg.contains("authors"));
        assert!(msg.contains("indexes"));
    }

    #[test]
    fn invalid_autocomplete_lists_eight() {
        let msg = CoreError::InvalidAutocompleteType("concepts".to_string()).to_string();
        assert!(msg.contains("funders"));
        assert!(!msg.contains("concepts,"));
    }

    #[test]
    fn rate_limited_includes_retry_after() {
        let msg = CoreError::RateLimited {
            retry_after: Some("5".to_string()),
        }
        .to_string();
        assert!(msg.contains("rate limited"));
        assert!(msg.contains('5'));
    }

    #[test]
    fn fixed_messages_match_spec() {
        assert_eq!(CoreError::NotFound.to_string(), "entity not found");
        assert_eq!(CoreError::Timeout.to_string(), "request timed out");
        assert_eq!(CoreError::Unreachable.to_string(), "openalex unreachable");
        assert_eq!(CoreError::NoOaPdf.to_string(), "no OA PDF available");
        assert_eq!(
            CoreError::BadContentType("text/html".to_string()).to_string(),
            "content-type is not application/pdf"
        );
        assert_eq!(CoreError::EmptyQuery.to_string(), "query must not be empty");
        assert_eq!(CoreError::MissingTitle.to_string(), "--title is required");
    }
}
