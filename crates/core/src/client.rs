//! OpenAlex HTTP client: URL normalization, cache-aware GET, retry/backoff,
//! timeout and network-error mapping.
//!
//! The client owns a single `reqwest::Client` (built once, reused pool), an
//! `Arc<Config>`, and a [`DiskCache`]. Every request URL is normalized (query
//! params sorted) so it is a stable cache key (FR-019). Credentials
//! (`api_key`, `mailto`) are attached from config and never traced (FR-023).

use std::{sync::Arc, time::Duration};

use reqwest::StatusCode;
use serde_json::Value;
use tokio::time::sleep;

use crate::{cache::DiskCache, config::Config, error::CoreError};

/// Maximum total attempts on a 429 response (1 initial + 2 retries).
const MAX_ATTEMPTS: u32 = 3;

/// Minimum backoff between 429 retries, so a `Retry-After: 1` still sleeps
/// enough to be observably throttled (spec E2E-058).
const BACKOFF_FLOOR: Duration = Duration::from_millis(600);

/// A fetched HTTP payload: raw bytes plus the content type.
#[derive(Debug, Clone)]
pub struct FetchedBody {
    /// The response body bytes.
    pub bytes: Vec<u8>,
    /// The `Content-Type` header value, if present.
    pub content_type: Option<String>,
}

/// The rate-limit status reported by `rate_limit` (FR-007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimitStatus {
    /// `x-ratelimit-limit`, or `unknown`.
    pub limit: String,
    /// `x-ratelimit-remaining`, or `unknown`.
    pub remaining: String,
}

/// Shared OpenAlex HTTP client.
#[derive(Clone)]
pub struct OpenAlexClient {
    http: reqwest::Client,
    config: Arc<Config>,
    cache: DiskCache,
}

impl OpenAlexClient {
    /// Build a client from shared configuration.
    ///
    /// # Errors
    /// Returns an error if the HTTP client or the cache directory cannot be
    /// initialized.
    pub fn new(config: Arc<Config>) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.timeout_secs))
            .user_agent(format!("mcp-openalex/{}", crate::VERSION))
            .build()?;
        let cache_dir = config.resolve_cache_dir()?;
        let cache = DiskCache::new(cache_dir, Duration::from_secs(config.cache_ttl_secs));
        Ok(Self {
            http,
            config,
            cache,
        })
    }

    /// The shared configuration.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Build a normalized URL: `base_url` + `path` + sorted query params, with
    /// `api_key` / `mailto` appended from config (also sorted in).
    #[must_use]
    pub fn build_url(&self, path: &str, params: &[(String, String)]) -> String {
        let mut all: Vec<(String, String)> = params.to_vec();
        if let Some(key) = &self.config.api_key {
            all.push(("api_key".to_string(), key.clone()));
        }
        if let Some(mailto) = &self.config.mailto {
            all.push(("mailto".to_string(), mailto.clone()));
        }
        all.sort();
        let base = self.config.base_url.trim_end_matches('/');
        let path = path.trim_start_matches('/');
        if all.is_empty() {
            format!("{base}/{path}")
        } else {
            let query = all
                .iter()
                .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
                .collect::<Vec<_>>()
                .join("&");
            format!("{base}/{path}?{query}")
        }
    }

    /// Perform a cache-aware GET returning parsed JSON.
    ///
    /// Applies the retry/backoff policy and maps errors per the spec. 404 and
    /// 400 responses are never cached (FR-016).
    #[tracing::instrument(skip(self, url), fields(http.method = "GET", op = %op))]
    pub async fn get_json(&self, url: &str, op: &str) -> Result<Value, CoreError> {
        if !self.config.no_cache
            && let Some(entry) = self.cache.get(url)
        {
            let value: Value = serde_json::from_slice(&entry.body)?;
            return Ok(value);
        }
        let body = self.fetch(url).await?;
        let value: Value = serde_json::from_slice(&body.bytes)?;
        if !self.config.no_cache {
            self.cache.put(url, body.content_type, &body.bytes);
        }
        Ok(value)
    }

    /// Perform a cache-aware GET returning the raw bytes and content type
    /// (used for PDF downloads).
    #[tracing::instrument(skip(self, url), fields(http.method = "GET", op = %op))]
    pub async fn get_bytes(&self, url: &str, op: &str) -> Result<FetchedBody, CoreError> {
        if !self.config.no_cache
            && let Some(entry) = self.cache.get(url)
        {
            return Ok(FetchedBody {
                bytes: entry.body,
                content_type: entry.content_type,
            });
        }
        let body = self.fetch(url).await?;
        if !self.config.no_cache {
            self.cache.put(url, body.content_type.clone(), &body.bytes);
        }
        Ok(body)
    }

    /// Probe the rate-limit headers via a lightweight request (FR-007).
    #[tracing::instrument(skip(self), fields(op = "rate_limit"))]
    pub async fn rate_limit(&self) -> Result<RateLimitStatus, CoreError> {
        // A minimal works query is the lightest reliable probe.
        let url = self.build_url("works", &[("per-page".to_string(), "1".to_string())]);
        let resp = self.send_with_retry(&url).await?;
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map_or_else(|| "unknown".to_string(), str::to_string)
        };
        let status = RateLimitStatus {
            limit: header("x-ratelimit-limit"),
            remaining: header("x-ratelimit-remaining"),
        };
        // Drain the body so the connection can be reused.
        let _ = resp.bytes().await;
        Ok(status)
    }

    /// Fetch a URL fully into memory, applying retry/backoff and error mapping.
    async fn fetch(&self, url: &str) -> Result<FetchedBody, CoreError> {
        let resp = self.send_with_retry(url).await?;
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = resp.bytes().await.map_err(map_reqwest_error)?;
        Ok(FetchedBody {
            bytes: bytes.to_vec(),
            content_type,
        })
    }

    /// Send a GET, retrying on 429 with exponential backoff (FR-017).
    ///
    /// Returns the successful response, or maps 404/400/429/timeout/network
    /// failures to typed errors. The response body is not yet consumed.
    async fn send_with_retry(&self, url: &str) -> Result<reqwest::Response, CoreError> {
        let mut attempt: u32 = 0;
        loop {
            attempt += 1;
            let result = self.http.get(url).send().await;
            let resp = match result {
                Ok(resp) => resp,
                Err(e) => return Err(map_reqwest_error(e)),
            };
            let status = resp.status();
            tracing::info!(status = status.as_u16(), attempt, "openalex response");

            if status == StatusCode::TOO_MANY_REQUESTS {
                let retry_after = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                if attempt >= MAX_ATTEMPTS {
                    return Err(CoreError::RateLimited { retry_after });
                }
                let backoff = backoff_delay(attempt, retry_after.as_deref());
                tracing::info!(
                    attempt,
                    backoff_ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX),
                    "429 backoff"
                );
                sleep(backoff).await;
                continue;
            }
            if status == StatusCode::NOT_FOUND {
                return Err(CoreError::NotFound);
            }
            if status == StatusCode::BAD_REQUEST {
                let text = resp.text().await.unwrap_or_default();
                let msg = extract_upstream_message(&text);
                return Err(CoreError::Upstream(msg));
            }
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                let msg = extract_upstream_message(&text);
                return Err(CoreError::Upstream(format!(
                    "openalex error {}: {msg}",
                    status.as_u16()
                )));
            }
            return Ok(resp);
        }
    }
}

/// Percent-encode a query component (space and reserved chars).
fn encode(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// Compute the backoff delay for a given attempt, honoring `Retry-After` and a
/// minimum floor.
fn backoff_delay(attempt: u32, retry_after: Option<&str>) -> Duration {
    let header_secs = retry_after.and_then(|r| r.trim().parse::<u64>().ok());
    let exp = Duration::from_millis(300 * u64::from(1u32 << (attempt - 1)));
    let base = match header_secs {
        Some(secs) => Duration::from_secs(secs),
        None => exp,
    };
    base.max(BACKOFF_FLOOR)
}

/// Map a `reqwest::Error` to the precise typed error (timeout vs unreachable).
fn map_reqwest_error(e: reqwest::Error) -> CoreError {
    if e.is_timeout() {
        CoreError::Timeout
    } else if e.is_connect() {
        CoreError::Unreachable
    } else if e.is_request() {
        // A request-build/send failure with no response is treated as
        // unreachable rather than a generic HTTP error.
        CoreError::Unreachable
    } else {
        CoreError::Http(Box::new(e))
    }
}

/// Extract the human-readable message from an OpenAlex error body, falling back
/// to the raw text.
fn extract_upstream_message(text: &str) -> String {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            v.get("message")
                .or_else(|| v.get("error"))
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            if text.trim().is_empty() {
                "bad request".to_string()
            } else {
                text.trim().to_string()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn client() -> OpenAlexClient {
        let cfg = Config {
            base_url: "https://api.openalex.org".to_string(),
            ..Config::default()
        };
        OpenAlexClient::new(Arc::new(cfg)).expect("client")
    }

    #[test]
    fn build_url_sorts_params() {
        let c = client();
        let url = c.build_url(
            "works",
            &[
                ("search".to_string(), "ai".to_string()),
                ("per-page".to_string(), "5".to_string()),
            ],
        );
        assert_eq!(url, "https://api.openalex.org/works?per-page=5&search=ai");
    }

    #[test]
    fn build_url_no_params() {
        let c = client();
        assert_eq!(c.build_url("works", &[]), "https://api.openalex.org/works");
    }

    #[test]
    fn build_url_appends_credentials() {
        let cfg = Config {
            mailto: Some("a@b.com".to_string()),
            ..Config::default()
        };
        let c = OpenAlexClient::new(Arc::new(cfg)).expect("client");
        let url = c.build_url("works", &[("search".to_string(), "x".to_string())]);
        assert!(url.contains("mailto=a%40b.com"));
        assert!(url.contains("search=x"));
    }

    #[test]
    fn build_url_encodes_values() {
        let c = client();
        let url = c.build_url("works", &[("filter".to_string(), "a:b,c:d".to_string())]);
        assert!(url.contains("filter=a%3Ab%2Cc%3Ad"));
    }

    #[test]
    fn backoff_respects_floor() {
        let d = backoff_delay(1, Some("1"));
        assert!(d >= Duration::from_secs(1));
        let d0 = backoff_delay(1, None);
        assert!(d0 >= BACKOFF_FLOOR);
    }

    #[test]
    fn upstream_message_extracted_from_json() {
        let msg = extract_upstream_message(r#"{"message":"bad filter"}"#);
        assert_eq!(msg, "bad filter");
    }

    #[test]
    fn upstream_message_falls_back_to_text() {
        assert_eq!(extract_upstream_message("plain error"), "plain error");
    }
}
