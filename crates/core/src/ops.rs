//! Generic OpenAlex operations shared by the CLI and MCP surfaces.
//!
//! Every operation validates its inputs locally (entity type, parameter
//! bounds, autocomplete type, required title) before any network call, then
//! delegates to [`OpenAlexClient`]. This is the single implementation both
//! surfaces call, so their results and error behavior are identical (FR-028).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    client::{OpenAlexClient, RateLimitStatus},
    entity::EntityType,
    error::CoreError,
};

/// The result of an auto-paginated list: the aggregate plus a cap warning.
#[derive(Debug, Clone)]
pub struct ListResult {
    /// The response JSON. For `--all`, an aggregate `{"meta","results"}`.
    pub value: Value,
    /// A warning to surface (e.g. reached the page cap), if any.
    pub warning: Option<String>,
}

/// Query parameters for `list` / search (FR-001).
#[derive(Debug, Clone, Default)]
pub struct ListParams {
    /// OpenAlex `filter` expression.
    pub filter: Option<String>,
    /// Full-text `search` term.
    pub search: Option<String>,
    /// `sort` expression.
    pub sort: Option<String>,
    /// `group_by` field.
    pub group_by: Option<String>,
    /// Results per page (1..=100).
    pub per_page: Option<u32>,
    /// Page number (>= 1).
    pub page: Option<u32>,
    /// Cursor value for deep pagination.
    pub cursor: Option<String>,
    /// Random sample size (<= 10000).
    pub sample: Option<u32>,
    /// Comma-separated field selection.
    pub select: Option<String>,
}

impl ListParams {
    /// Validate parameter boundaries (FR-027) before any network call.
    fn validate(&self) -> Result<(), CoreError> {
        if let Some(pp) = self.per_page
            && !(1..=100).contains(&pp)
        {
            return Err(CoreError::ParamOutOfRange(format!(
                "per_page must be between 1 and 100, got {pp}"
            )));
        }
        if let Some(s) = self.sample
            && s > 10_000
        {
            return Err(CoreError::ParamOutOfRange(format!(
                "sample must be <= 10000, got {s}"
            )));
        }
        if let Some(p) = self.page
            && p < 1
        {
            return Err(CoreError::ParamOutOfRange(format!(
                "page must be >= 1, got {p}"
            )));
        }
        Ok(())
    }

    /// Build the sorted query-param pairs (without cursor override).
    fn to_pairs(&self) -> Vec<(String, String)> {
        let mut pairs = Vec::new();
        let mut push = |k: &str, v: &Option<String>| {
            if let Some(val) = v {
                pairs.push((k.to_string(), val.clone()));
            }
        };
        push("filter", &self.filter);
        push("search", &self.search);
        push("sort", &self.sort);
        push("group_by", &self.group_by);
        push("select", &self.select);
        if let Some(pp) = self.per_page {
            pairs.push(("per-page".to_string(), pp.to_string()));
        }
        if let Some(p) = self.page {
            pairs.push(("page".to_string(), p.to_string()));
        }
        if let Some(s) = self.sample {
            pairs.push(("sample".to_string(), s.to_string()));
        }
        if let Some(c) = &self.cursor {
            pairs.push(("cursor".to_string(), c.clone()));
        }
        pairs
    }
}

/// List / search an entity (FR-001, FR-013, FR-014).
#[tracing::instrument(skip(client, params), fields(op = "list", entity = %entity))]
pub async fn list(
    client: &OpenAlexClient,
    entity: &str,
    params: &ListParams,
    all: bool,
    max_pages: Option<u32>,
) -> Result<ListResult, CoreError> {
    let entity = EntityType::parse(entity)?;
    params.validate()?;

    if !all {
        let url = client.build_url(entity.path(), &params.to_pairs());
        let value = client.get_json(&url, "api.list").await?;
        return Ok(ListResult {
            value,
            warning: None,
        });
    }

    paginate(client, entity, params, max_pages).await
}

/// Follow the OpenAlex cursor, aggregating results (FR-013).
async fn paginate(
    client: &OpenAlexClient,
    entity: EntityType,
    params: &ListParams,
    max_pages: Option<u32>,
) -> Result<ListResult, CoreError> {
    let mut aggregate: Vec<Value> = Vec::new();
    let mut cursor = "*".to_string();
    let mut pages: u32 = 0;
    let mut last_meta = json!({});

    loop {
        let mut page_params = params.clone();
        page_params.cursor = Some(cursor.clone());
        page_params.page = None; // cursor and page are mutually exclusive
        let url = client.build_url(entity.path(), &page_params.to_pairs());
        let value = client.get_json(&url, "api.list").await?;

        if let Some(results) = value.get("results").and_then(Value::as_array) {
            aggregate.extend(results.iter().cloned());
        }
        if let Some(meta) = value.get("meta") {
            last_meta = meta.clone();
        }
        pages += 1;

        let next = value
            .get("meta")
            .and_then(|m| m.get("next_cursor"))
            .and_then(Value::as_str)
            .map(str::to_string);

        match next {
            Some(n) if !n.is_empty() => cursor = n,
            _ => break, // null / empty next_cursor => done
        }

        if let Some(cap) = max_pages
            && pages >= cap
        {
            let value = json!({ "meta": last_meta, "results": aggregate });
            return Ok(ListResult {
                value,
                warning: Some(format!("reached max-pages cap ({cap})")),
            });
        }
    }

    let value = json!({ "meta": last_meta, "results": aggregate });
    Ok(ListResult {
        value,
        warning: None,
    })
}

/// Get a single entity by identifier (FR-003).
#[tracing::instrument(skip(client), fields(op = "get", entity = %entity))]
pub async fn get(
    client: &OpenAlexClient,
    entity: &str,
    id: &str,
    select: Option<&str>,
) -> Result<Value, CoreError> {
    let entity = EntityType::parse(entity)?;
    let path = format!("{}/{}", entity.path(), id);
    let params: Vec<(String, String)> = select
        .map(|s| vec![("select".to_string(), s.to_string())])
        .unwrap_or_default();
    let url = client.build_url(&path, &params);
    client.get_json(&url, "api.get").await
}

/// Autocomplete against one of the 8 supported types (FR-004, FR-005).
#[tracing::instrument(skip(client), fields(op = "autocomplete", entity = %entity))]
pub async fn autocomplete(
    client: &OpenAlexClient,
    entity: &str,
    query: &str,
) -> Result<Value, CoreError> {
    let entity = EntityType::parse_autocompletable(entity)?;
    if query.trim().is_empty() {
        return Err(CoreError::EmptyQuery);
    }
    let path = format!("autocomplete/{}", entity.path());
    let url = client.build_url(&path, &[("q".to_string(), query.to_string())]);
    client.get_json(&url, "api.autocomplete").await
}

/// Classify free text into OpenAlex topics (FR-006).
///
/// Calls `GET /text/topics?title=..&abstract=..`. OpenAlex requires the
/// combined title+abstract length to be at least 20 characters and rejects
/// shorter input with a 400. `title` is required locally.
#[tracing::instrument(skip(client, title, abstract_text), fields(op = "classify_text"))]
pub async fn classify_text(
    client: &OpenAlexClient,
    title: &str,
    abstract_text: Option<&str>,
) -> Result<Value, CoreError> {
    if title.trim().is_empty() {
        return Err(CoreError::MissingTitle);
    }
    let mut params = vec![("title".to_string(), title.to_string())];
    if let Some(a) = abstract_text
        && !a.is_empty()
    {
        params.push(("abstract".to_string(), a.to_string()));
    }
    let url = client.build_url("text/topics", &params);
    client.get_json(&url, "api.classify_text").await
}

/// Report the current OpenAlex rate-limit status (FR-007).
#[tracing::instrument(skip(client), fields(op = "rate_limit"))]
pub async fn rate_limit(client: &OpenAlexClient) -> Result<RateLimitStatus, CoreError> {
    client.rate_limit().await
}

/// Download the open-access PDF of a work atomically (FR-008 to FR-012, FR-030).
///
/// Resolves `best_oa_location.pdf_url` from the work JSON, writes
/// `<short_id>.pdf` into `dir` via temp-then-rename, and verifies the content
/// type is `application/pdf`. Returns the saved path.
#[tracing::instrument(skip(client), fields(op = "download.pdf", work = %work_id))]
pub async fn download_pdf(
    client: &OpenAlexClient,
    work_id: &str,
    dir: &Path,
    force: bool,
) -> Result<PathBuf, CoreError> {
    let work = get(client, "works", work_id, None).await?;

    let pdf_url = work
        .get("best_oa_location")
        .filter(|v| !v.is_null())
        .and_then(|loc| loc.get("pdf_url"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(CoreError::NoOaPdf)?
        .to_string();

    let short_id = work
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| id.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .unwrap_or(work_id)
        .to_string();

    let target = dir.join(format!("{short_id}.pdf"));

    if target.exists() && !force {
        tracing::info!(path = %target.display(), "pdf exists; skipping (use --force)");
        return Ok(target);
    }

    // Fail early if the directory is not writable, leaving no artifacts.
    ensure_writable(dir)?;

    let body = client.get_bytes(&pdf_url, "download.pdf").await?;

    let is_pdf = body
        .content_type
        .as_deref()
        .and_then(|ct| ct.parse::<mime::Mime>().ok())
        .is_some_and(|m| m.essence_str() == "application/pdf");
    if !is_pdf {
        return Err(CoreError::BadContentType(
            body.content_type.unwrap_or_default(),
        ));
    }

    write_atomic(&target, &body.bytes)?;
    tracing::info!(path = %target.display(), bytes = body.bytes.len(), "pdf saved");
    Ok(target)
}

/// Confirm `dir` exists and is writable, or return [`CoreError::NotWritable`].
fn ensure_writable(dir: &Path) -> Result<(), CoreError> {
    if !dir.exists() {
        return Err(CoreError::NotWritable(format!(
            "{} does not exist",
            dir.display()
        )));
    }
    let probe = dir.join(format!(".mcp-openalex-write-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(CoreError::NotWritable(format!("{}: {e}", dir.display()))),
    }
}

/// Write bytes to `target` via a temp file + rename, discarding the temp on
/// failure so no corrupt final file remains (FR-030).
fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download"),
        std::process::id()
    ));
    let write_result = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, target));
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::Io(Box::new(e)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_page_out_of_range_rejected() {
        let p = ListParams {
            per_page: Some(101),
            ..Default::default()
        };
        assert!(matches!(p.validate(), Err(CoreError::ParamOutOfRange(_))));
    }

    #[test]
    fn per_page_zero_rejected() {
        let p = ListParams {
            per_page: Some(0),
            ..Default::default()
        };
        assert!(matches!(p.validate(), Err(CoreError::ParamOutOfRange(_))));
    }

    #[test]
    fn sample_over_cap_rejected() {
        let p = ListParams {
            sample: Some(10_001),
            ..Default::default()
        };
        assert!(matches!(p.validate(), Err(CoreError::ParamOutOfRange(_))));
    }

    #[test]
    fn valid_params_pass() {
        let p = ListParams {
            per_page: Some(25),
            page: Some(1),
            sample: Some(100),
            ..Default::default()
        };
        assert!(p.validate().is_ok());
    }

    #[test]
    fn params_to_pairs_maps_per_page_hyphen() {
        let p = ListParams {
            per_page: Some(25),
            search: Some("ai".to_string()),
            ..Default::default()
        };
        let pairs = p.to_pairs();
        assert!(pairs.contains(&("per-page".to_string(), "25".to_string())));
        assert!(pairs.contains(&("search".to_string(), "ai".to_string())));
    }

    #[test]
    fn write_atomic_leaves_no_tmp_on_success() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("W1.pdf");
        write_atomic(&target, b"%PDF-1.4").expect("write");
        assert!(target.exists());
        let residue: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(residue.is_empty());
    }

    #[test]
    fn ensure_writable_rejects_missing_dir() {
        let missing = Path::new("/nonexistent-mcp-openalex-dir-xyz");
        assert!(matches!(
            ensure_writable(missing),
            Err(CoreError::NotWritable(_))
        ));
    }
}
