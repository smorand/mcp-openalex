//! Typed, layered configuration.
//!
//! Precedence (later overrides earlier):
//! 1. Built-in defaults ([`Config::default`]).
//! 2. TOML file at `~/.config/mcp-openalex/config.toml` (or `--config PATH`, or
//!    `$XDG_CONFIG_HOME/mcp-openalex/config.toml`). A missing file is ignored.
//! 3. Environment variables prefixed `OPENALEX_` (e.g. `OPENALEX_MAILTO=...`).
//! 4. CLI flags — only those actually set on the command line.
//!
//! The env prefix is `OPENALEX_` (not `MCP_OPENALEX_`) so the OpenAlex-facing
//! variables read naturally: `OPENALEX_API_KEY`, `OPENALEX_MAILTO`,
//! `OPENALEX_BASE_URL`, `OPENALEX_OTEL_DESTINATION`, `OPENALEX_OTEL_API_KEY`.
//! XDG directories are still scoped by [`APP_NAME`] (`mcp-openalex`).
//!
//! `api_key` and `mailto` are credentials/PII: never log, trace, or echo them.

use std::path::{Path, PathBuf};

use etcetera::{BaseStrategy, choose_base_strategy};
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Application name used to scope XDG directories.
pub const APP_NAME: &str = "mcp-openalex";

/// Environment variable prefix for configuration overrides.
pub const ENV_PREFIX: &str = "OPENALEX_";

/// Default OpenAlex API base URL.
pub const DEFAULT_BASE_URL: &str = "https://api.openalex.org";

/// Default per-request timeout, in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// Default cache TTL (24 hours), in seconds.
pub const DEFAULT_CACHE_TTL_SECS: u64 = 86_400;

/// Application configuration (fully resolved: every field present).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// OpenAlex API base URL (no trailing slash).
    pub base_url: String,
    /// Per-request timeout, in seconds.
    pub timeout_secs: u64,
    /// Disk cache TTL, in seconds.
    pub cache_ttl_secs: u64,
    /// Cache directory override. `None` => `<xdg cache>/mcp-openalex/http`.
    pub cache_dir: Option<PathBuf>,
    /// When true, bypass both cache read and write.
    pub no_cache: bool,
    /// OpenAlex API key (polite pool / premium). Sent as `api_key` query param.
    pub api_key: Option<String>,
    /// Contact email opting into the OpenAlex polite pool. Sent as `mailto`.
    pub mailto: Option<String>,
    /// Port the MCP HTTP transport listens on.
    pub port: u16,
    /// Bind address for the HTTP server.
    pub host: String,
    /// OTLP endpoint for OpenTelemetry export. `None` => console/file only.
    pub otel_destination: Option<String>,
    /// API key sent as `Authorization: Bearer <key>` on OTLP export.
    pub otel_api_key: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            cache_ttl_secs: DEFAULT_CACHE_TTL_SECS,
            cache_dir: None,
            no_cache: false,
            api_key: None,
            mailto: None,
            port: 8080,
            host: "127.0.0.1".to_string(),
            otel_destination: None,
            otel_api_key: None,
        }
    }
}

/// CLI overrides. Every field is `Option`; unset fields are skipped on
/// serialization so they never overwrite the file/env/default layers.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ConfigOverrides {
    /// Override [`Config::base_url`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Override [`Config::timeout_secs`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Override [`Config::cache_dir`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_dir: Option<PathBuf>,
    /// Override [`Config::no_cache`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_cache: Option<bool>,
    /// Override [`Config::port`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Override [`Config::host`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl Config {
    /// Config directory: `$XDG_CONFIG_HOME/mcp-openalex` or
    /// `~/.config/mcp-openalex` (also on macOS, by the XDG base strategy).
    pub fn config_dir() -> Result<PathBuf, CoreError> {
        let strategy = choose_base_strategy().map_err(|e| CoreError::Dirs(e.to_string()))?;
        Ok(strategy.config_dir().join(APP_NAME))
    }

    /// Cache root for ALL runtime artifacts: `$XDG_CACHE_HOME/mcp-openalex` or
    /// `~/.cache/mcp-openalex`. Logs live in `<cache_dir>/logs`.
    pub fn cache_dir() -> Result<PathBuf, CoreError> {
        let strategy = choose_base_strategy().map_err(|e| CoreError::Dirs(e.to_string()))?;
        Ok(strategy.cache_dir().join(APP_NAME))
    }

    /// Resolve the HTTP-response cache directory.
    ///
    /// Uses [`Config::cache_dir`] override when set, else
    /// `<xdg cache>/mcp-openalex/http`.
    pub fn resolve_cache_dir(&self) -> Result<PathBuf, CoreError> {
        match &self.cache_dir {
            Some(dir) => Ok(dir.clone()),
            None => Ok(Self::cache_dir()?.join("http")),
        }
    }

    /// Default config file path (`<config_dir>/config.toml`).
    pub fn default_config_path() -> Result<PathBuf, CoreError> {
        Ok(Self::config_dir()?.join("config.toml"))
    }

    /// Load defaults < file < env < CLI.
    ///
    /// `config_path`: explicit `--config PATH`, else the XDG default.
    /// `overrides`: values parsed from CLI flags (unset => `None`).
    pub fn load(
        config_path: Option<&Path>,
        overrides: &ConfigOverrides,
    ) -> Result<Self, CoreError> {
        let path = match config_path {
            Some(p) => p.to_path_buf(),
            None => Self::default_config_path()?,
        };

        Figment::from(Serialized::defaults(Config::default()))
            .merge(Toml::file(path)) // missing file is a no-op
            .merge(Env::prefixed(ENV_PREFIX))
            .merge(Serialized::defaults(overrides)) // CLI wins; None fields skipped
            .extract()
            .map_err(CoreError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let cfg = Config::default();
        assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
        assert_eq!(cfg.timeout_secs, 30);
        assert_eq!(cfg.cache_ttl_secs, 86_400);
        assert!(!cfg.no_cache);
        assert!(cfg.api_key.is_none());
        assert!(cfg.mailto.is_none());
    }

    #[test]
    fn precedence_env_then_cli() {
        // figment::Jail's closure returns figment::Error by API contract.
        #[allow(clippy::result_large_err, clippy::unnecessary_wraps)]
        fn body(jail: &mut figment::Jail) -> Result<(), figment::Error> {
            jail.set_env("OPENALEX_BASE_URL", "http://127.0.0.1:9999");
            let cfg = Config::load(None, &ConfigOverrides::default()).expect("load");
            assert_eq!(cfg.base_url, "http://127.0.0.1:9999");
            // CLI beats env
            let overrides = ConfigOverrides {
                base_url: Some("http://127.0.0.1:1234".to_string()),
                ..Default::default()
            };
            let cfg = Config::load(None, &overrides).expect("load");
            assert_eq!(cfg.base_url, "http://127.0.0.1:1234");
            Ok(())
        }
        figment::Jail::expect_with(body);
    }

    #[test]
    fn env_reads_mailto_and_api_key() {
        #[allow(clippy::result_large_err, clippy::unnecessary_wraps)]
        fn body(jail: &mut figment::Jail) -> Result<(), figment::Error> {
            jail.set_env("OPENALEX_MAILTO", "test@example.com");
            jail.set_env("OPENALEX_API_KEY", "secret");
            let cfg = Config::load(None, &ConfigOverrides::default()).expect("load");
            assert_eq!(cfg.mailto.as_deref(), Some("test@example.com"));
            assert_eq!(cfg.api_key.as_deref(), Some("secret"));
            Ok(())
        }
        figment::Jail::expect_with(body);
    }
}
