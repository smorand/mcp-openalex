# Rust coding standards (project summary)

Full standards live in the `rust` skill. This file is the compact project index.

## Non-negotiables
- Edition 2024, MSRV 1.87 (etcetera 0.11 XDG-on-macOS), pinned toolchain in `rust-toolchain.toml`.
- `unsafe_code = "forbid"` via `[workspace.lints.rust]` (override per-crate only with a documented `// SAFETY:`).
- No `unwrap()`/`expect()`/`panic!` on fallible paths (tests and provably-infallible values excepted).
- Errors: `thiserror` enum in `core`; large variants boxed with `#[source] Box<E>` + a hand-written `impl From<E>` (NOT `#[from] Box<E>` — thiserror does not auto-box). `anyhow` in the binary. Never `Box<dyn Error>` in a public API.
- Binary: sync `fn main() -> ExitCode` renders `eprintln!("error: {err:#}")`; async `#[tokio::main] run() -> anyhow::Result`.
- Async on tokio. Never block the executor; never hold `std::sync::Mutex` across `.await`.
- Observability: `tracing` + OpenTelemetry + rolling file logs under `~/.cache/hello/logs/` (one stack). `#[tracing::instrument]` on boundaries. No secrets in spans/logs.
- Config via the `Config` struct (figment + etcetera XDG): defaults < `~/.config/hello/config.toml` < `HELLO_` env < CLI. `~/.cache/hello/` is the artifact root.
- State injected (`Arc<Config>` + `reqwest::Client`), no global mutable state.
- HTTP: API under `/api/v1`; `/health/live` + `/health/ready`; sanitized 5xx; graceful shutdown (Ctrl-C/SIGTERM) with `CancellationToken`.
- MCP: stateful rmcp server; typed `Parameters<T>`; two-channel errors (`invalid_params` vs `CallToolResult::error` vs `internal_error`).

## Layout
- Logic in `crates/core`. Binary (`crates/hello`) is a thin entry point.
- `[workspace.dependencies]` is the single source of dependency versions (allocator opt-in deps are the bin-only exception).
- `[workspace.lints]` (clippy all=deny + pedantic=warn + perf lints) enforced; members opt in with `[lints] workspace = true`.

## Tests & bench
- Unit tests in `#[cfg(test)] mod tests`; integration in `crates/*/tests/`; CLI e2e in `crates/hello/tests/cli.rs` (assert_cmd).
- Snapshots with `insta`; property tests with `proptest`; benches with `criterion` (`make bench`).
- `make test-cov` must reach >= 80% line coverage.

## Profiles / perf
- `release` = `lto="fat"`, `codegen-units=1`, `strip`. `release-dist` inherits release + `panic="abort"` (shipped binary only, `make install`). `dev` optimizes deps (`[profile.dev.package."*"] opt-level=3`).
- Global allocator OFF by default; opt-in `--features mimalloc|jemalloc` (bin only), measure p99 first.
- Runtime split (current-thread CLI / multi-thread servers) is available but NOT the default; adopt only on validated perf need (it complicates `main`).
