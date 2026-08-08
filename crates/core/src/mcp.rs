//! MCP server (rmcp) exposing the generic OpenAlex operations.
//!
//! One tool set, two transports:
//! - **stdio** — for local MCP clients (`mcp-openalex serve --stdio`).
//! - **streamable HTTP** — mounted at `/mcp` (`mcp-openalex serve --http`).
//!
//! The server is stateful: it holds an [`OpenAlexClient`] and delegates every
//! tool to [`crate::ops`] — the same logic the CLI uses (FR-028). Output is
//! pretty JSON by default (DEC-008).
//!
//! Error channels (MCP spec, spec Section 6):
//! - caller-fixable bad input (unknown entity, empty query, missing title,
//!   param out of range, bad autocomplete type) -> `Err(invalid_params)`;
//! - the tool ran but the operation failed (not found, no OA PDF, upstream,
//!   rate limited) -> `Ok(CallToolResult::error(..))`;
//! - infrastructure faults -> `Err(internal_error)`.

use std::sync::Arc;

use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock},
    tool, tool_handler, tool_router,
    transport::{
        stdio,
        streamable_http_server::{StreamableHttpService, session::local::LocalSessionManager},
    },
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    client::OpenAlexClient,
    config::Config,
    error::CoreError,
    ops::{self, ListParams},
    skill,
};

/// Arguments for `openalex_list`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListToolArgs {
    /// Entity type (one of the 24 OpenAlex types, e.g. `works`).
    pub entity: String,
    /// OpenAlex `filter` expression.
    #[serde(default)]
    pub filter: Option<String>,
    /// Full-text search term.
    #[serde(default)]
    pub search: Option<String>,
    /// Sort expression (e.g. `cited_by_count:desc`).
    #[serde(default)]
    pub sort: Option<String>,
    /// Group-by field.
    #[serde(default)]
    pub group_by: Option<String>,
    /// Results per page (1..=100).
    #[serde(default)]
    pub per_page: Option<u32>,
    /// Page number (>= 1).
    #[serde(default)]
    pub page: Option<u32>,
    /// Random sample size (<= 10000).
    #[serde(default)]
    pub sample: Option<u32>,
    /// Comma-separated field selection.
    #[serde(default)]
    pub select: Option<String>,
    /// Follow the cursor and aggregate all pages.
    #[serde(default)]
    pub all: bool,
    /// Cap on the number of pages when `all` is set.
    #[serde(default)]
    pub max_pages: Option<u32>,
}

/// Arguments for `openalex_get`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetToolArgs {
    /// Entity type (one of the 24 OpenAlex types).
    pub entity: String,
    /// Identifier: OpenAlex ID, DOI, ORCID, or PMID.
    pub id: String,
    /// Comma-separated field selection.
    #[serde(default)]
    pub select: Option<String>,
}

/// Arguments for `openalex_autocomplete`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AutocompleteToolArgs {
    /// Autocomplete type (one of the 8 supported types).
    pub entity_type: String,
    /// The (non-empty) query string.
    pub q: String,
}

/// Arguments for `openalex_classify_text`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClassifyToolArgs {
    /// The required title text.
    pub title: String,
    /// Optional abstract text.
    #[serde(default, rename = "abstract")]
    pub abstract_text: Option<String>,
}

/// Arguments for `openalex_download`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DownloadToolArgs {
    /// The work identifier.
    pub work_id: String,
    /// Target directory (default: current directory).
    #[serde(default)]
    pub dir: Option<String>,
    /// Overwrite an existing file.
    #[serde(default)]
    pub force: bool,
}

/// MCP server exposing the OpenAlex tools over shared state.
#[derive(Clone)]
pub struct OpenAlexServer {
    client: Arc<OpenAlexClient>,
    tool_router: ToolRouter<Self>,
}

#[tool_router(router = tool_router)]
impl OpenAlexServer {
    /// Construct a server from shared configuration.
    ///
    /// # Errors
    /// Returns an error if the HTTP client cannot be built.
    pub fn new(config: Arc<Config>) -> Result<Self, CoreError> {
        let client = Arc::new(OpenAlexClient::new(config)?);
        Ok(Self {
            client,
            tool_router: Self::tool_router(),
        })
    }

    /// List or search an OpenAlex entity.
    #[tool(description = "List or search an OpenAlex entity (works, authors, ...)")]
    #[tracing::instrument(skip(self, args), fields(mcp.tool = "openalex_list"))]
    async fn openalex_list(
        &self,
        Parameters(args): Parameters<ListToolArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let params = ListParams {
            filter: args.filter,
            search: args.search,
            sort: args.sort,
            group_by: args.group_by,
            per_page: args.per_page,
            page: args.page,
            cursor: None,
            sample: args.sample,
            select: args.select,
        };
        match ops::list(
            &self.client,
            &args.entity,
            &params,
            args.all,
            args.max_pages,
        )
        .await
        {
            Ok(result) => Ok(ok_json(&result.value)),
            Err(e) => classify_result(&e),
        }
    }

    /// Get one OpenAlex entity by identifier.
    #[tool(description = "Get one OpenAlex entity by OpenAlex ID, DOI, ORCID, or PMID")]
    #[tracing::instrument(skip(self, args), fields(mcp.tool = "openalex_get"))]
    async fn openalex_get(
        &self,
        Parameters(args): Parameters<GetToolArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        match ops::get(&self.client, &args.entity, &args.id, args.select.as_deref()).await {
            Ok(value) => Ok(ok_json(&value)),
            Err(e) => classify_result(&e),
        }
    }

    /// Autocomplete suggestions for a supported type.
    #[tool(description = "Autocomplete suggestions for one of the 8 supported types")]
    #[tracing::instrument(skip(self, args), fields(mcp.tool = "openalex_autocomplete"))]
    async fn openalex_autocomplete(
        &self,
        Parameters(args): Parameters<AutocompleteToolArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        match ops::autocomplete(&self.client, &args.entity_type, &args.q).await {
            Ok(value) => Ok(ok_json(&value)),
            Err(e) => classify_result(&e),
        }
    }

    /// Classify free text into OpenAlex topics.
    #[tool(description = "Classify free text (title + optional abstract) into OpenAlex topics")]
    #[tracing::instrument(skip(self, args), fields(mcp.tool = "openalex_classify_text"))]
    async fn openalex_classify_text(
        &self,
        Parameters(args): Parameters<ClassifyToolArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        match ops::classify_text(&self.client, &args.title, args.abstract_text.as_deref()).await {
            Ok(value) => Ok(ok_json(&value)),
            Err(e) => classify_result(&e),
        }
    }

    /// Report the current OpenAlex rate-limit status.
    #[tool(description = "Report the current OpenAlex rate-limit status")]
    #[tracing::instrument(skip(self), fields(mcp.tool = "openalex_rate_limit"))]
    async fn openalex_rate_limit(&self) -> Result<CallToolResult, ErrorData> {
        match ops::rate_limit(&self.client).await {
            Ok(status) => Ok(ok_json(
                &json!({ "limit": status.limit, "remaining": status.remaining }),
            )),
            Err(e) => classify_result(&e),
        }
    }

    /// Download the open-access PDF of a work.
    #[tool(description = "Download the open-access PDF of a work to a directory")]
    #[tracing::instrument(skip(self, args), fields(mcp.tool = "openalex_download"))]
    async fn openalex_download(
        &self,
        Parameters(args): Parameters<DownloadToolArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let dir = args.dir.unwrap_or_else(|| ".".to_string());
        match ops::download_pdf(
            &self.client,
            &args.work_id,
            std::path::Path::new(&dir),
            args.force,
        )
        .await
        {
            Ok(path) => Ok(ok_json(&json!({ "saved": path.display().to_string() }))),
            Err(e) => classify_result(&e),
        }
    }

    /// Print the self-describing usage document.
    #[tool(description = "Return the full mcp-openalex usage document")]
    #[tracing::instrument(skip(self), fields(mcp.tool = "openalex_skill"))]
    async fn openalex_skill(&self) -> Result<CallToolResult, ErrorData> {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            skill::skill_doc(),
        )]))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for OpenAlexServer {
    fn get_info(&self) -> rmcp::model::ServerInfo {
        use rmcp::model::{ServerCapabilities, ServerInfo};
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "OpenAlex tools. Call openalex_skill for the full usage document, then \
             openalex_list / openalex_get / openalex_autocomplete / openalex_classify_text / \
             openalex_rate_limit / openalex_download.",
        )
    }
}

/// Build a success result carrying pretty JSON.
fn ok_json(value: &Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    CallToolResult::success(vec![ContentBlock::text(text)])
}

/// Classify a [`CoreError`] into the correct MCP error channel.
fn classify_result(e: &CoreError) -> Result<CallToolResult, ErrorData> {
    match e {
        // Caller-fixable bad input => protocol error.
        CoreError::UnknownEntity(_)
        | CoreError::InvalidAutocompleteType(_)
        | CoreError::EmptyQuery
        | CoreError::MissingTitle
        | CoreError::ParamOutOfRange(_) => Err(ErrorData::invalid_params(e.to_string(), None)),
        // Tool ran but failed => domain error the client can display.
        CoreError::NotFound
        | CoreError::NoOaPdf
        | CoreError::BadContentType(_)
        | CoreError::NotWritable(_)
        | CoreError::DownloadIncomplete
        | CoreError::CursorExpired
        | CoreError::RateLimited { .. }
        | CoreError::Upstream(_)
        | CoreError::Timeout
        | CoreError::Unreachable => Ok(CallToolResult::error(vec![ContentBlock::text(
            e.to_string(),
        )])),
        // Infrastructure / bug => not user-visible.
        CoreError::Config(_)
        | CoreError::Dirs(_)
        | CoreError::Http(_)
        | CoreError::Io(_)
        | CoreError::Serde(_) => Err(ErrorData::internal_error(e.to_string(), None)),
    }
}

/// Serve the MCP server over stdio until the client disconnects or `cancel`
/// fires.
pub async fn serve_stdio(config: Arc<Config>, cancel: CancellationToken) -> anyhow::Result<()> {
    let service = OpenAlexServer::new(config)?
        .serve_with_ct(stdio(), cancel)
        .await?;
    service.waiting().await?;
    Ok(())
}

/// Build a Tower/axum service exposing the MCP server over streamable HTTP.
///
/// Mount with `axum::Router::nest_service("/mcp", mcp_http_service(cfg, ct))`.
/// The default config is loopback-only (`allowed_hosts` = localhost/127/::1) to
/// block DNS-rebinding attacks (FR-025). Never disable host validation.
///
/// # Errors
/// Returns an error if the HTTP client cannot be built.
pub fn mcp_http_service(
    config: Arc<Config>,
    cancel: CancellationToken,
) -> Result<StreamableHttpService<OpenAlexServer, LocalSessionManager>, CoreError> {
    // Validate the client can be built up front (surfaces config errors early).
    let _ = OpenAlexClient::new(config.clone())?;
    let http_config =
        rmcp::transport::streamable_http_server::tower::StreamableHttpServerConfig::default()
            .with_cancellation_token(cancel);
    Ok(StreamableHttpService::new(
        move || OpenAlexServer::new(config.clone()).map_err(std::io::Error::other),
        Arc::new(LocalSessionManager::default()),
        http_config,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_constructs() {
        let _server = OpenAlexServer::new(Arc::new(Config::default())).expect("server");
    }

    #[test]
    fn classify_unknown_entity_is_invalid_params() {
        let r = classify_result(&CoreError::UnknownEntity("x".to_string()));
        assert!(r.is_err());
    }

    #[test]
    fn classify_not_found_is_business_error() {
        let r = classify_result(&CoreError::NotFound).expect("ok");
        assert!(r.is_error.unwrap_or(false));
    }

    #[test]
    fn classify_io_is_internal_error() {
        let io = std::io::Error::other("boom");
        let r = classify_result(&CoreError::Io(Box::new(io)));
        assert!(r.is_err());
    }
}
