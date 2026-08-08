# Backlog — mcp-openalex

Deferred ideas, not part of the MVP. Each entry: ID, title, description, rationale, source spec.

- **BL-001 — Batch PDF download.** Accept multiple work IDs (or all results of a search) and download PDFs concurrently with a `Semaphore` limit and partial-failure reporting. **Rationale:** YAGNI for MVP (single-work download covers the core need; batch adds concurrency + partial-failure complexity). **Source:** 2026-08-08_15-53-58-mcp-openalex-mvp.md (DEC-011).

- **BL-002 — Binary release channel.** Publish prebuilt binaries via GitHub Releases and/or a homebrew tap, with shell completions (bash/zsh/fish). **Rationale:** MVP ships via `cargo install`; release automation is a follow-up. **Source:** same spec, Section 7.6 / Section 15.

- **BL-003 — SSRF host validation on PDF download.** Refuse resolved `pdf_url` pointing at private/link-local hosts (`127.x`, `169.254.x`, `10.x`, `.invalid`) with `refused non-public pdf host`. **Rationale:** OpenAlex is trusted at MVP; add if the input source ever becomes untrusted. **Source:** same spec (DEC-022).

- **BL-004 — Download metadata sidecar.** Optionally write the work metadata JSON (`<id>.json`) alongside the downloaded PDF. **Rationale:** not requested for MVP; easy add later. **Source:** same spec (Round 2b clarification).

- **BL-005 — Direct DOI/PMID download shortcut.** Allow `download` to accept a DOI/PMID directly and auto-resolve the work. **Rationale:** MVP takes a work identifier; broadening input handling is a follow-up. **Source:** same spec (Round 2b clarification).
