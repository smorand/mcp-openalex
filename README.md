# mcp-openalex

CLI and MCP server (stdio + streamable HTTP) exposing the full [OpenAlex](https://openalex.org) API: a public, CC0 catalog of 250M+ scholarly works, authors, sources, institutions, topics, and related metadata.

One shared core powers two surfaces:

- an **MCP server** (rmcp) over **stdio** and **streamable HTTP**, for LLM clients (Claude Desktop, Claude Code, custom);
- a **CLI** covering every operation from a terminal.

The tool wraps the OpenAlex GET endpoints through a small set of generic operations (`list`, `get`, `autocomplete`, `classify`, `rate-limit`, `download`), so the CLI and the MCP tools call the exact same code with zero behavior drift. It adds a disk TTL cache (JSON and PDFs), 429 exponential backoff, a configurable per-request timeout, optional `api_key` / `mailto` (OpenAlex polite pool), atomic OA PDF download, cursor auto-pagination, and a self-describing `skill` command.

Audience: researchers, data scientists, and LLM agents that need programmatic access to scholarly metadata without writing a bespoke API client.

## Install

Prerequisites: a Rust toolchain matching `rust-toolchain.toml` (stable, MSRV 1.88).

```bash
# From a clone of this repository:
cargo install --path crates/mcp-openalex
# or build + install via the Makefile (installs to ~/.local/bin):
make install
```

This produces a `mcp-openalex` binary.

## CLI usage

Output is compact JSON by default (pipeable to `jq`); pass `--pretty` for indented JSON.

```bash
# List / search
mcp-openalex list works --search "climate change" --per-page 5 --pretty
mcp-openalex list works --filter publication_year:2023 --sort cited_by_count:desc | jq '.results[].id'

# Auto-paginate (follow the cursor), capped at 3 pages
mcp-openalex list works --filter publication_year:2023 --all --max-pages 3

# Get one entity by OpenAlex ID / DOI / ORCID / PMID
mcp-openalex get works W2741809807 --select id,display_name
mcp-openalex get works 10.7717/peerj.4375
mcp-openalex get authors 0000-0002-1825-0097

# Autocomplete (one of the 8 supported types)
mcp-openalex autocomplete authors "einstein"

# Classify free text into topics
mcp-openalex classify --title "Deep learning for climate" --abstract "..." --pretty

# Rate-limit status
mcp-openalex rate-limit

# Download the open-access PDF of a work (atomic write, skip-if-exists)
mcp-openalex download W2741809807 --dir ./pdfs
mcp-openalex download W2741809807 --dir ./pdfs --force

# Self-describing usage document (for LLM onboarding)
mcp-openalex skill
```

Global flags (valid on every subcommand): `--config PATH`, `--no-cache`, `--cache-dir DIR`, `--timeout SECS`, `--port N`, `-v` / `-q` (verbosity).

Exit codes: `0` success, `2` local validation error (unknown entity/type, out-of-range parameter, empty query, missing title), other non-zero for runtime failures (network, upstream, IO).

## MCP server

```bash
# stdio transport (local MCP clients)
mcp-openalex serve --stdio

# streamable HTTP transport (loopback only, DNS-rebinding protection on)
mcp-openalex serve --http --port 8080
```

The HTTP server binds `127.0.0.1` and rejects non-loopback `Host` / `Origin` (no authentication). For public exposure, put it behind a reverse proxy with auth; see `docs/self-host.md`.

MCP tools: `openalex_list`, `openalex_get`, `openalex_autocomplete`, `openalex_classify_text`, `openalex_rate_limit`, `openalex_download`, `openalex_skill`. Each takes the same arguments as the matching command and returns pretty JSON by default.

### Claude Desktop / Claude Code config snippet

```json
{
  "mcpServers": {
    "openalex": {
      "command": "mcp-openalex",
      "args": ["serve", "--stdio"],
      "env": { "OPENALEX_MAILTO": "you@example.com" }
    }
  }
}
```

## Configuration

Precedence (later overrides earlier): defaults < TOML (`~/.config/mcp-openalex/config.toml` or `--config PATH`) < environment (`OPENALEX_*`) < CLI flags.

| Variable | Meaning | Default |
|----------|---------|---------|
| `OPENALEX_API_KEY` | OpenAlex API key (sent as the `api_key` query param). Never logged. | unset |
| `OPENALEX_MAILTO` | Contact email; opts into the OpenAlex polite pool (faster lane). | unset |
| `OPENALEX_BASE_URL` | API base URL. | `https://api.openalex.org` |
| `OPENALEX_TIMEOUT_SECS` | Per-request timeout in seconds. | `30` |
| `OPENALEX_CACHE_TTL_SECS` | Disk cache TTL in seconds. | `86400` (24h) |
| `OPENALEX_CACHE_DIR` | HTTP-response cache directory. | `~/.cache/mcp-openalex/http` |
| `OPENALEX_OTEL_DESTINATION` | OTLP endpoint for OpenTelemetry export. | unset (stderr + file only) |
| `OPENALEX_OTEL_API_KEY` | Bearer key for OTLP export. | unset |
| `RUST_LOG` | Tracing filter (e.g. `info`, `debug`). | from `-v` / `-q` |

The disk cache stores JSON responses and downloaded PDFs, keyed by the normalized full URL (params sorted). Cache faults are non-blocking warnings. 404 and 400 responses are never cached. Use `--no-cache` to bypass both read and write.

## Development

```bash
make sync    # fetch deps + build the workspace
make check   # full quality gate (format, clippy -D warnings, typecheck, security, tests+coverage, doc)
make test    # run the test suite
make bench   # criterion benchmarks
make run ARGS='list works --search ai --pretty'
```

See `CLAUDE.md` for the AI-facing index and `.agent_docs/openalex.md` for the entity registry, parameter semantics, and cache/backoff behavior.

## License

MIT. Personal, open source. Data is CC0 (OpenAlex).
