# syntax=docker/dockerfile:1
# Multi-stage build with cargo-chef for dependency-layer caching.
# Build:  docker build -t mcp-openalex --build-arg APP_VERSION=$(git describe --tags) .
# The crate version comes from Cargo.toml; APP_VERSION is used for image tagging.

ARG RUST_VERSION=1.88
ARG APP_VERSION=dev
ARG BIN=mcp-openalex

# --- Chef base (cargo-chef installed) ---
FROM rust:${RUST_VERSION}-slim AS chef
RUN cargo install cargo-chef --locked
WORKDIR /build

# --- Plan: compute the dependency recipe ---
FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

# --- Build: cook deps (cached), then build the app ---
FROM chef AS builder
COPY --from=planner /build/recipe.json recipe.json
# Cached layer: only rebuilt when recipe.json (deps) changes.
RUN cargo chef cook --release --workspace --recipe-path recipe.json
COPY . .
ARG BIN
RUN cargo build --release -p ${BIN} \
    && cp target/release/${BIN} /build/app

# --- Runtime: debian-slim, non-root ---
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 appuser
COPY --from=builder /build/app /usr/local/bin/app
USER appuser:appuser
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/app"]
CMD ["serve", "--http", "--port", "8080"]
