# mcp-openalex

## Overview
CLI + MCP server (stdio + streamable HTTP) exposing the full OpenAlex API through one shared core. Rust workspace: `crates/core` (lib `openalex-core`, all logic) + `crates/mcp-openalex` (thin bin). clap + axum (health only) + rmcp + tokio + reqwest + tracing/OTel. Generic operations (`list`, `get`, `autocomplete`, `classify_text`, `rate_limit`, `download_pdf`) are shared verbatim by the CLI and the MCP tools (zero drift, FR-028).

## Key Commands
```
make sync          # Fetch deps + build workspace
make run ARGS='list works --search ai --pretty'
make check         # Full quality gate (format, clippy -D warnings, typecheck, security, tests+coverage, doc)
make test          # Test suite (unit + CLI e2e + MCP e2e + snapshot)
make bench         # Criterion benchmarks
make install       # Install `mcp-openalex` to ~/.local/bin
make docker-build  # Build Docker image (cargo-chef)
```

## Project Structure
```
crates/core/  : library (openalex-core)
  config.rs    : Config (figment + etcetera XDG), env prefix OPENALEX_, APP_NAME mcp-openalex
  error.rs     : CoreError (thiserror); exact spec messages; boxed large variants
  entity.rs    : static registry of the OpenAlex entity types (single source of truth)
  cache.rs     : disk TTL cache (JSON + PDF), sha256 key, non-blocking faults
  client.rs    : OpenAlexClient (URL normalization, cache-aware GET, 429 backoff, timeout/network mapping)
  ops.rs       : generic operations shared by CLI + MCP (validation, pagination, atomic download)
  skill.rs     : self-describing usage doc (single source for CLI + MCP)
  mcp.rs       : rmcp OpenAlexServer, 7 tools, two-channel errors, stdio + streamable HTTP
  api.rs       : axum health endpoints only (no project REST surface)
  telemetry.rs : tracing + OpenTelemetry + rolling file logs (~/.cache/mcp-openalex/logs)
crates/mcp-openalex/ : binary (clap CLI, sync main -> ExitCode, async run; AppError splits exit 2 vs 1)
  tests/       : cli_e2e.rs (assert_cmd + wiremock), mcp_e2e.rs (rmcp child-process client + HTTP DNS-rebind)
```

## Conventions
This project follows the `rust` skill. Reload it for the full standards reference.
- Logic in `crates/core`; binary is a thin entry point (sync `main -> ExitCode`, async `run`).
- thiserror in core (boxed large variants), anyhow at the binary boundary via `AppError`.
- Validation errors exit `2`; runtime failures exit `1` (spec E2E-004).
- tracing + OpenTelemetry + rolling file logs for all observability. `api_key`/`mailto` NEVER logged/traced.
- Config via figment + etcetera (XDG dirs); env prefix `OPENALEX_`; defaults < TOML < env < CLI.
- MCP via rmcp (stdio + streamable HTTP, loopback + DNS-rebinding); two-channel error model.
- Cache key = normalized URL (params sorted). 404/400 never cached. `--no-cache` bypasses read+write.
- Classify calls `GET /text/topics?title=..&abstract=..` (confirmed live; combined title+abstract >= 20 chars). See `.agent_docs/openalex.md`.

## Quality Gate
Run `make check` before every commit: format-check, clippy (-D warnings), typecheck, security (audit + deny), test-cov (>= 80%), doc (broken intra-doc links). Functional e2e tests (CLI + MCP) run against a wiremock mock OpenAlex and count toward coverage.

Note: `cargo-llvm-cov` needs `llvm-tools-preview` on the ACTIVE toolchain. If a Homebrew rustc shadows rustup in PATH and lacks the component, run the gate with the rustup toolchain on PATH (or install llvm-tools for the active toolchain). CI uses rustup and is unaffected.

## Auto-Evaluation Checklist
Before considering any task complete:
- [ ] `make check` passes
- [ ] No unwrap/expect/panic on fallible paths
- [ ] No blocking I/O / std Mutex across .await
- [ ] Boundary functions traced; no secrets (api_key/mailto) in spans
- [ ] Config via Config struct (XDG dirs); client injected (Arc)
- [ ] Graceful shutdown; loopback + DNS-rebinding on HTTP MCP; two-channel MCP errors
- [ ] Functional e2e tests present (CLI + MCP); coverage >= 80%

## Documentation Index
- `.agent_docs/rust.md`     : Rust coding standards (from the skill template)
- `.agent_docs/makefile.md` : Makefile documentation
- `.agent_docs/openalex.md` : entity registry, param semantics, cache/backoff/timeout, classify contract
- `docs/self-host.md`       : running `serve --http` in Docker behind a reverse proxy
