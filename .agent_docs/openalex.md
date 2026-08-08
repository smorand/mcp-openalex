# OpenAlex integration notes

Detailed reference for the OpenAlex client layer. Load on demand.

## Entity registry (single source of truth)

`crates/core/src/entity.rs` holds the static list of valid entity types in
`ENTITY_TYPES` and the autocomplete-supported subset in `AUTOCOMPLETE_TYPES`.
All validation, URL path building, and autocomplete gating key off this list,
so adding or removing a type is a one-line change there.

Valid entity types (spec Section 6, FR-015):

```
works, authors, sources, institutions, topics, keywords, publishers, funders,
concepts, domains, fields, subfields, sdgs, countries, continents, languages,
awards, work-types, source-types, institution-types, licenses, indexes
```

Autocomplete-supported (8): `works, authors, sources, institutions, topics,
keywords, publishers, funders`.

Note: the specification prose says "24" entity types but the authoritative
enumerated list in Section 6 contains 22 entries. The code uses the enumerated
list (the source of truth); error messages list the actual set rather than
hardcoding a count, and the E2E assertions only check for representative names
(`works`, `authors`, `indexes`). If OpenAlex adds entity kinds, extend
`ENTITY_TYPES`.

## Parameters (list / search)

`list` accepts: `filter`, `search`, `sort`, `group_by`, `select` (string
pass-through), plus `per_page` (mapped to the `per-page` query param), `page`,
`sample`, and `cursor`. Boundaries are validated locally BEFORE any network
call (FR-027):

- `per_page` in `1..=100`
- `sample` `<= 10000`
- `page` `>= 1`

Out-of-range values produce a `CoreError::ParamOutOfRange` (CLI exit 2, MCP
`invalid_params`).

## URL normalization and cache key

`OpenAlexClient::build_url` sorts all query params (including `api_key` /
`mailto` when configured) and percent-encodes values, producing a stable
normalized URL. That URL is the cache key (sha256 hashed to a filename). Two
identical logical requests always hit the same cache entry.

## Cache behavior

`crates/core/src/cache.rs`: disk TTL cache under `~/.cache/mcp-openalex/http`
(override with `OPENALEX_CACHE_DIR`). Entries store `stored_at`, `content_type`,
and the body (base64 in JSON, so binary PDFs round-trip). Rules:

- TTL default 24h (`OPENALEX_CACHE_TTL_SECS`).
- Corrupt or expired entries are ignored and refreshed (FR-022).
- Read/write faults are non-blocking warnings; the operation still succeeds (FR-021).
- `--no-cache` bypasses both read and write (FR-020).
- 404 and 400 responses are never cached (FR-016): the error short-circuits
  before the cache write.
- PDFs are cached like JSON (keyed by their resolved `pdf_url`).

## Retry / backoff / timeout / network mapping

`OpenAlexClient::send_with_retry`:

- 429 -> exponential backoff, up to 3 total attempts, honoring `Retry-After`
  with a floor (`BACKOFF_FLOOR`, ~600ms) so a `Retry-After: 1` is observably
  throttled. After 3 attempts -> `CoreError::RateLimited { retry_after }`.
- 404 -> `CoreError::NotFound` ("entity not found").
- 400 -> `CoreError::Upstream(msg)` surfacing the OpenAlex error message.
- Other non-2xx -> `CoreError::Upstream("openalex error <code>: <msg>")`.
- Timeout (per-request, `OPENALEX_TIMEOUT_SECS` or `--timeout`) ->
  `CoreError::Timeout` ("request timed out").
- Connection refused / DNS failure -> `CoreError::Unreachable`
  ("openalex unreachable").

## Auto-pagination

`ops::paginate` follows the cursor: starts at `cursor=*`, reads
`meta.next_cursor`, aggregates `results`, and stops when `next_cursor` is null
or `--max-pages` is reached. Hitting the cap returns the partial aggregate plus
a `reached max-pages cap (N)` warning (exit 0). `page` and `cursor` are mutually
exclusive; pagination drops `page`.

## PDF download (atomic)

`ops::download_pdf`:

1. `get(works, id)`, read `best_oa_location.pdf_url` (null -> `NoOaPdf`).
2. Filename `<openalex_short_id>.pdf` in `--dir` (default cwd). Skip if it
   exists unless `--force`.
3. Verify the directory is writable up front (no artifacts on failure).
4. Fetch (cache-aware). Verify content-type media type is `application/pdf`
   (parameters like `; charset=binary` are ignored). Wrong type -> `BadContentType`.
5. Write via temp-then-rename (`write_atomic`): an interrupted download leaves
   no final `.pdf` and no `.tmp` residue (FR-030).

Accepted risk (DEC-022): no SSRF validation on the resolved `pdf_url`. OpenAlex
is a trusted source; a malicious/private-network URL fails via the existing
unreachable / content-type guards. Revisit if the input source becomes
untrusted.

## Text classification (confirmed live)

`ops::classify_text` calls `GET /text/topics?title=..&abstract=..`, confirmed
against the live OpenAlex endpoint. Details:

- The endpoint is `/text/topics` (NOT the bare `/text`, which 500s).
- OpenAlex requires the combined title+abstract length to be at least 20
  characters; shorter input returns a 400 with
  `{"error":"The combined length of title and abstract must be at least 20 characters"}`,
  surfaced as `CoreError::Upstream`.
- The response has `meta`, `primary_topic`, and `topics`.
- The endpoint is rate/credit sensitive on the anonymous/polite pool; set
  `OPENALEX_MAILTO` (and `OPENALEX_API_KEY` if you have one) for reliable use.
- `title` is required locally (`--title`); missing it is a clap usage error.

The CLI (`classify --title`) and MCP (`openalex_classify_text`) interfaces are
stable; only `ops::classify_text` knows the endpoint path.

## Credentials and the polite pool

`OPENALEX_API_KEY` -> `api_key` query param. `OPENALEX_MAILTO` -> `mailto`
query param (opts into the faster polite pool). Both are attached in
`build_url` and are NEVER logged, traced, or echoed.
