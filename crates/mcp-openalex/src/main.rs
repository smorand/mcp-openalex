//! `mcp-openalex` binary — thin entry point.
//!
//! Parses CLI args (clap), loads config (defaults < file < env < CLI),
//! initializes telemetry, and dispatches to logic in `openalex_core`. No
//! domain logic lives here.
//!
//! `main` is sync and owns the process exit code; `run` is async
//! (`#[tokio::main]`) and returns a rich result. Local validation errors exit
//! with code 2 (spec E2E-004); other runtime failures exit with code 1.

use std::{path::PathBuf, process::ExitCode, sync::Arc};

use clap::{Parser, Subcommand};
use clap_verbosity_flag::{InfoLevel, Verbosity};
use openalex_core::{
    Config, CoreError, OpenAlexClient, config::ConfigOverrides, mcp, ops, ops::ListParams,
    shutdown_signal, skill, telemetry,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

// Opt-in global allocator. Off by default; enable per shipped binary after
// measuring p99 on the real workload (`--features mimalloc` / `--features jemalloc`).
#[cfg(all(feature = "mimalloc", not(feature = "jemalloc")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(all(
    feature = "jemalloc",
    not(feature = "mimalloc"),
    not(target_env = "msvc")
))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Exit code for local validation errors (unknown entity/type, param out of
/// range, empty query, missing title). Distinguishable from runtime failures.
const EXIT_VALIDATION: u8 = 2;
/// Exit code for runtime failures (network, upstream, io, ...).
const EXIT_FAILURE: u8 = 1;

/// mcp-openalex: CLI + MCP server for the full OpenAlex API.
#[derive(Parser)]
#[command(name = "mcp-openalex", version, about, long_about = None)]
struct Cli {
    /// Config file (default: ~/.config/mcp-openalex/config.toml).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Bypass the disk cache (no read, no write).
    #[arg(long, global = true)]
    no_cache: bool,

    /// Cache directory override.
    #[arg(long, global = true, value_name = "DIR")]
    cache_dir: Option<PathBuf>,

    /// Per-request timeout, in seconds.
    #[arg(long, global = true, value_name = "SECS")]
    timeout: Option<u64>,

    /// Override the MCP HTTP port.
    #[arg(long, global = true)]
    port: Option<u16>,

    #[command(flatten)]
    verbosity: Verbosity<InfoLevel>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List or search an entity.
    List {
        /// Entity type (one of the 24 OpenAlex types).
        entity: String,
        /// OpenAlex `filter` expression.
        #[arg(long)]
        filter: Option<String>,
        /// Full-text search term.
        #[arg(long)]
        search: Option<String>,
        /// Sort expression (e.g. cited_by_count:desc).
        #[arg(long)]
        sort: Option<String>,
        /// Group-by field.
        #[arg(long)]
        group_by: Option<String>,
        /// Results per page (1..=100).
        #[arg(long)]
        per_page: Option<u32>,
        /// Page number (>= 1).
        #[arg(long)]
        page: Option<u32>,
        /// Cursor value for deep pagination.
        #[arg(long)]
        cursor: Option<String>,
        /// Random sample size (<= 10000).
        #[arg(long)]
        sample: Option<u32>,
        /// Comma-separated field selection.
        #[arg(long)]
        select: Option<String>,
        /// Follow the cursor and aggregate all pages.
        #[arg(long)]
        all: bool,
        /// Cap on the number of pages when `--all` is set.
        #[arg(long)]
        max_pages: Option<u32>,
        /// Pretty-print the JSON output.
        #[arg(long)]
        pretty: bool,
    },
    /// Get one entity by identifier.
    Get {
        /// Entity type (one of the 24 OpenAlex types).
        entity: String,
        /// Identifier: OpenAlex ID, DOI, ORCID, or PMID.
        id: String,
        /// Comma-separated field selection.
        #[arg(long)]
        select: Option<String>,
        /// Pretty-print the JSON output.
        #[arg(long)]
        pretty: bool,
    },
    /// Autocomplete suggestions for a supported type.
    Autocomplete {
        /// Autocomplete type (one of the 8 supported types).
        entity_type: String,
        /// The (non-empty) query string.
        q: String,
        /// Pretty-print the JSON output.
        #[arg(long)]
        pretty: bool,
    },
    /// Classify free text into OpenAlex topics.
    Classify {
        /// The required title text.
        #[arg(long)]
        title: String,
        /// Optional abstract text.
        #[arg(long = "abstract")]
        abstract_text: Option<String>,
        /// Pretty-print the JSON output.
        #[arg(long)]
        pretty: bool,
    },
    /// Report the current OpenAlex rate-limit status.
    RateLimit,
    /// Download the open-access PDF of a work.
    Download {
        /// The work identifier.
        work_id: String,
        /// Target directory (default: current directory).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Overwrite an existing file.
        #[arg(long)]
        force: bool,
    },
    /// Serve the MCP server.
    Serve {
        /// Use stdio transport (for local MCP clients).
        #[arg(long, conflicts_with = "http")]
        stdio: bool,
        /// Use streamable HTTP transport.
        #[arg(long)]
        http: bool,
    },
    /// Print the self-describing usage document.
    Skill,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(AppError::Validation(msg)) => {
            eprintln!("error: {msg}");
            ExitCode::from(EXIT_VALIDATION)
        }
        Err(AppError::Runtime(err)) => {
            eprintln!("error: {err:#}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

/// Binary-level error distinguishing local validation (exit 2) from runtime
/// failures (exit 1).
enum AppError {
    Validation(String),
    Runtime(anyhow::Error),
}

impl From<CoreError> for AppError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::UnknownEntity(_)
            | CoreError::InvalidAutocompleteType(_)
            | CoreError::EmptyQuery
            | CoreError::MissingTitle
            | CoreError::ParamOutOfRange(_) => Self::Validation(e.to_string()),
            other => Self::Runtime(anyhow::Error::new(other)),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        Self::Runtime(e)
    }
}

#[tokio::main]
async fn run() -> Result<(), AppError> {
    let cli = Cli::parse();

    let overrides = ConfigOverrides {
        timeout_secs: cli.timeout,
        cache_dir: cli.cache_dir.clone(),
        no_cache: if cli.no_cache { Some(true) } else { None },
        port: cli.port,
        ..Default::default()
    };
    let config = Config::load(cli.config.as_deref(), &overrides).map_err(AppError::from)?;

    // Verbosity flag sets the EnvFilter default; RUST_LOG still overrides.
    let default_directive = cli.verbosity.tracing_level_filter().to_string();
    let _telemetry = telemetry::init(&config, &default_directive).map_err(AppError::Runtime)?;

    let config = Arc::new(config);

    match cli.command {
        Command::List {
            entity,
            filter,
            search,
            sort,
            group_by,
            per_page,
            page,
            cursor,
            sample,
            select,
            all,
            max_pages,
            pretty,
        } => {
            let client = client(&config)?;
            let params = ListParams {
                filter,
                search,
                sort,
                group_by,
                per_page,
                page,
                cursor,
                sample,
                select,
            };
            let result = ops::list(&client, &entity, &params, all, max_pages).await?;
            if let Some(warning) = &result.warning {
                eprintln!("warning: {warning}");
            }
            print_json(&result.value, pretty);
        }
        Command::Get {
            entity,
            id,
            select,
            pretty,
        } => {
            let client = client(&config)?;
            let value = ops::get(&client, &entity, &id, select.as_deref()).await?;
            print_json(&value, pretty);
        }
        Command::Autocomplete {
            entity_type,
            q,
            pretty,
        } => {
            let client = client(&config)?;
            let value = ops::autocomplete(&client, &entity_type, &q).await?;
            print_json(&value, pretty);
        }
        Command::Classify {
            title,
            abstract_text,
            pretty,
        } => {
            let client = client(&config)?;
            let value = ops::classify_text(&client, &title, abstract_text.as_deref()).await?;
            print_json(&value, pretty);
        }
        Command::RateLimit => {
            let client = client(&config)?;
            let status = ops::rate_limit(&client).await?;
            let value = serde_json::json!({ "limit": status.limit, "remaining": status.remaining });
            print_json(&value, true);
        }
        Command::Download {
            work_id,
            dir,
            force,
        } => {
            let client = client(&config)?;
            let dir = dir.unwrap_or_else(|| PathBuf::from("."));
            let path = ops::download_pdf(&client, &work_id, &dir, force).await?;
            println!("saved {}", path.display());
        }
        Command::Serve { stdio, http } => {
            serve(config, stdio, http).await?;
        }
        Command::Skill => {
            print!("{}", skill::skill_doc());
        }
    }
    Ok(())
}

/// Build the shared OpenAlex client from config.
fn client(config: &Arc<Config>) -> Result<OpenAlexClient, AppError> {
    OpenAlexClient::new(config.clone()).map_err(AppError::from)
}

/// Serve the MCP server over the chosen transport.
async fn serve(config: Arc<Config>, stdio: bool, http: bool) -> Result<(), AppError> {
    let cancel = CancellationToken::new();
    if http {
        let service = mcp::mcp_http_service(config.clone(), cancel.clone())?;
        let app = axum::Router::new().nest_service("/mcp", service);
        let addr = format!("{}:{}", config.host, config.port);
        tracing::info!(%addr, "serving MCP over streamable HTTP at /mcp");
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| AppError::Runtime(e.into()))?;
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown_signal().await;
                cancel.cancel();
            })
            .await
            .map_err(|e| AppError::Runtime(e.into()))?;
    } else if stdio {
        tracing::info!("serving MCP over stdio");
        let ct = cancel.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            ct.cancel();
        });
        mcp::serve_stdio(config.clone(), cancel)
            .await
            .map_err(AppError::Runtime)?;
    } else {
        return Err(AppError::Validation(
            "choose a transport: --stdio or --http".to_string(),
        ));
    }
    Ok(())
}

/// Print a JSON value: compact by default, indented when `pretty`.
fn print_json(value: &Value, pretty: bool) {
    let text = if pretty {
        serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
    } else {
        value.to_string()
    };
    println!("{text}");
}
