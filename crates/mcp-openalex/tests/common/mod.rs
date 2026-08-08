//! Shared helpers for the end-to-end test suite.
//!
//! All tests run against a `wiremock` mock OpenAlex server (never the live
//! API). Each test gets an isolated cache directory. The CLI is driven with
//! `assert_cmd`; the mock base URL is passed via `OPENALEX_BASE_URL`.

#![allow(dead_code)]

use assert_cmd::Command;
use tempfile::TempDir;
use wiremock::MockServer;

/// A test fixture: a running mock server plus an isolated cache dir.
pub struct Harness {
    pub server: MockServer,
    pub cache: TempDir,
    pub home: TempDir,
}

impl Harness {
    /// Start a mock OpenAlex server and allocate isolated cache + home dirs.
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let cache = tempfile::tempdir().expect("cache tempdir");
        let home = tempfile::tempdir().expect("home tempdir");
        Self {
            server,
            cache,
            home,
        }
    }

    /// The mock base URL (no trailing slash).
    pub fn base_url(&self) -> String {
        self.server.uri()
    }

    /// Build a `mcp-openalex` CLI command pointed at the mock, with an isolated
    /// cache dir and no ambient OpenAlex credentials.
    pub fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("mcp-openalex").expect("binary");
        cmd.env("OPENALEX_BASE_URL", self.base_url())
            .env("OPENALEX_CACHE_DIR", self.cache.path())
            .env_remove("OPENALEX_API_KEY")
            .env_remove("OPENALEX_MAILTO")
            .env("RUST_LOG", "off")
            // Keep telemetry file logs (~/.cache/...) out of the HTTP cache dir.
            .env("HOME", self.home.path())
            .env("XDG_CACHE_HOME", self.home.path().join("xdg-cache"));
        cmd
    }

    /// Count of files currently in the cache directory tree.
    pub fn cache_file_count(&self) -> usize {
        fn count(dir: &std::path::Path) -> usize {
            let mut n = 0;
            if let Ok(entries) = std::fs::read_dir(dir) {
                for e in entries.flatten() {
                    let path = e.path();
                    if path.is_dir() {
                        n += count(&path);
                    } else {
                        n += 1;
                    }
                }
            }
            n
        }
        count(self.cache.path())
    }
}
