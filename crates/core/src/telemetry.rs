//! Observability: tracing + OpenTelemetry.
//!
//! Rust collapses logging and distributed tracing into ONE stack: `tracing`.
//! Structured logs are events, spans are spans, and OpenTelemetry is a layer
//! over those same spans. There is no separate logging vs OTel wiring.
//!
//! Sinks (each with its own filter):
//! - human `fmt` layer to **stderr** (dev/interactive),
//! - JSON rolling **file** layer under `~/.cache/mcp-openalex/logs/` (always on),
//! - optional **OTLP** exporter when [`Config::otel_destination`] is set.

use std::fs;

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{WithExportConfig, WithTonicConfig};
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, Layer, fmt, layer::SubscriberExt, util::SubscriberInitExt};

use crate::config::Config;

/// Guard that flushes file logs and shuts OpenTelemetry down on drop.
///
/// Keep it alive for the whole process (bind it in `main`).
pub struct TelemetryGuard {
    provider: Option<SdkTracerProvider>,
    _file_guard: WorkerGuard,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(provider) = self.provider.take() {
            let _ = provider.shutdown();
        }
    }
}

/// Build an [`EnvFilter`] from `RUST_LOG`, falling back to `default_directive`
/// (e.g. `"info"`, `"hello=debug,info"`).
fn env_filter(default_directive: &str) -> EnvFilter {
    EnvFilter::builder()
        .with_env_var("RUST_LOG")
        .parse_lossy(std::env::var("RUST_LOG").unwrap_or_else(|_| default_directive.to_string()))
}

/// Initialize tracing and (optionally) OpenTelemetry export.
///
/// `default_directive` is used when `RUST_LOG` is unset.
pub fn init(config: &Config, default_directive: &str) -> anyhow::Result<TelemetryGuard> {
    // Human-readable to stderr.
    let stderr_layer = fmt::layer()
        .with_target(true)
        .with_writer(std::io::stderr)
        .with_filter(env_filter(default_directive));

    // JSON, daily-rolled file under ~/.cache/mcp-openalex/logs/.
    let log_dir = Config::cache_dir()?.join("logs");
    fs::create_dir_all(&log_dir)?;
    let file_appender = tracing_appender::rolling::daily(&log_dir, "mcp-openalex.log");
    let (file_writer, file_guard) = tracing_appender::non_blocking(file_appender);
    let file_layer = fmt::layer()
        .json()
        .with_ansi(false)
        .with_writer(file_writer)
        .with_filter(env_filter(default_directive));

    let registry = tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer);

    if let Some(endpoint) = config.otel_destination.clone() {
        let mut builder = opentelemetry_otlp::SpanExporter::builder()
            .with_tonic()
            .with_endpoint(endpoint);

        // Bearer auth: attach Authorization metadata when a key is configured.
        if let Some(key) = config.otel_api_key.clone() {
            let mut md = tonic::metadata::MetadataMap::new();
            md.insert(
                "authorization",
                format!("Bearer {key}")
                    .parse()
                    .map_err(|e| anyhow::anyhow!("invalid OTEL api key: {e}"))?,
            );
            builder = builder.with_metadata(md);
        }

        let exporter = builder.build()?;
        // opentelemetry_sdk 0.32: the batch exporter runs on its own thread and
        // is runtime-agnostic — no `rt-tokio` feature required. (tonic itself
        // needs an ambient Tokio runtime, provided by `#[tokio::main]`.)
        let provider = SdkTracerProvider::builder()
            .with_batch_exporter(exporter)
            .build();
        let tracer = provider.tracer(crate::config::APP_NAME);
        let otel_layer = tracing_opentelemetry::layer()
            .with_tracer(tracer)
            .with_filter(env_filter(default_directive));

        registry.with(otel_layer).init();
        Ok(TelemetryGuard {
            provider: Some(provider),
            _file_guard: file_guard,
        })
    } else {
        registry.init();
        Ok(TelemetryGuard {
            provider: None,
            _file_guard: file_guard,
        })
    }
}
