//! Self-describing usage documentation for LLM onboarding (FR-026).
//!
//! [`skill_doc`] returns a deterministic UTF-8 string covering every command,
//! the 24 entity types, the 8 autocomplete types, the environment variables,
//! and concrete examples. It is the single source consumed by both the CLI
//! `skill` command and the MCP `openalex_skill` tool (byte-identical output).

use crate::entity::{autocomplete_types_list, entity_types_list};

/// Return the complete, deterministic skill document.
#[must_use]
pub fn skill_doc() -> String {
    format!(
        r#"# mcp-openalex — usage

mcp-openalex is a CLI and MCP server exposing the full OpenAlex API (a public,
CC0 catalog of scholarly works, authors, sources, institutions, topics, and
more). It is read-only. The CLI and the MCP tools share one core, so results
and errors are identical across both surfaces.

## Commands

- list <entity> [--filter F] [--search Q] [--sort S] [--group-by G]
    [--per-page N] [--page N] [--cursor C] [--sample N] [--select FIELDS]
    [--all] [--max-pages N] [--pretty] [--no-cache]
    List or search an entity. `--all` follows the cursor and aggregates.
- get <entity> <id> [--select FIELDS] [--pretty] [--no-cache]
    Get one entity by OpenAlex ID, DOI, ORCID, or PMID.
- autocomplete <type> <query> [--pretty] [--no-cache]
    Autocomplete suggestions (one of the 8 autocomplete types).
- classify --title T [--abstract A] [--pretty] [--no-cache]
    Classify free text into OpenAlex topics (GET /text/topics). `--title` is
    required; combined title+abstract must be at least 20 characters.
- rate-limit [--no-cache]
    Report the current OpenAlex rate-limit status.
- download <work_id> [--dir D] [--force] [--no-cache]
    Download the open-access PDF of a work to `<short_id>.pdf` in `--dir`.
- serve --stdio | --http [--port N]
    Serve the MCP server over stdio or streamable HTTP (loopback only).
- skill
    Print this document.

Global flags: --config PATH, --no-cache, --cache-dir DIR, --timeout SECS,
-v/-q (verbosity). CLI output is compact JSON by default; --pretty indents it.

## MCP tools

openalex_list, openalex_get, openalex_autocomplete, openalex_classify_text,
openalex_rate_limit, openalex_download, openalex_skill. Each takes the same
arguments as the matching command and returns pretty JSON by default.

## Entity types (24)

{entities}

## Autocomplete types (8)

{autocomplete}

## Environment variables

- OPENALEX_API_KEY   OpenAlex API key (sent as the api_key query param).
- OPENALEX_MAILTO    Contact email; opts into the OpenAlex polite pool.
- OPENALEX_BASE_URL  API base URL (default https://api.openalex.org).
- OPENALEX_TIMEOUT   Per-request timeout in seconds (default 30).
- OPENALEX_CACHE_TTL Disk cache TTL in seconds (default 86400).
- OPENALEX_CACHE_DIR Cache directory override.
- OPENALEX_OTEL_DESTINATION  OTLP endpoint for OpenTelemetry export.
- OPENALEX_OTEL_API_KEY      Bearer key for OTLP export.
- RUST_LOG           Tracing filter (e.g. info, debug).

## Examples

- mcp-openalex list works --search climate --per-page 5 --pretty
- mcp-openalex list works --filter publication_year:2023 --all --max-pages 3
- mcp-openalex get works W2741809807 --select id,display_name
- mcp-openalex get works 10.7717/peerj.4375
- mcp-openalex autocomplete authors "einstein"
- mcp-openalex classify --title "Deep learning for climate" --pretty
- mcp-openalex rate-limit
- mcp-openalex download W2741809807 --dir ./pdfs
- mcp-openalex serve --stdio
"#,
        entities = entity_types_list(),
        autocomplete = autocomplete_types_list(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_is_non_empty_utf8() {
        let doc = skill_doc();
        assert!(!doc.is_empty());
        assert!(doc.is_char_boundary(doc.len()));
    }

    #[test]
    fn doc_is_deterministic() {
        assert_eq!(skill_doc(), skill_doc());
    }

    #[test]
    fn doc_covers_required_content() {
        let doc = skill_doc();
        // Commands
        for cmd in [
            "list",
            "get",
            "autocomplete",
            "classify",
            "rate-limit",
            "download",
            "serve",
            "skill",
        ] {
            assert!(doc.contains(cmd), "missing command {cmd}");
        }
        // Entity types (spot-check first, middle, last)
        for e in ["works", "authors", "indexes"] {
            assert!(doc.contains(e), "missing entity {e}");
        }
        // Autocomplete types
        assert!(doc.contains("funders"));
        // Env vars
        for v in ["OPENALEX_API_KEY", "OPENALEX_MAILTO", "OPENALEX_BASE_URL"] {
            assert!(doc.contains(v), "missing env var {v}");
        }
    }
}
