# Makefile

The Makefile is the single interface for all operations. It is a thin wrapper over `cargo`; never call `cargo test`/`cargo clippy` directly, use the targets below.

## Targets -> cargo

| Target | Command |
|--------|---------|
| `sync` | `cargo fetch` + `cargo build --workspace` |
| `run` | `cargo run -p $(BIN) -- $(ARGS)` |
| `run-dev` | `RUST_LOG=debug cargo run -p $(BIN) -- $(ARGS)` |
| `build` | `cargo build --workspace` |
| `release` | `cargo build --workspace --release` (unwinding; safe for tests/backtraces) |
| `release-dist` | `cargo build -p $(BIN) --profile release-dist` (release + panic=abort) |
| `test` | `cargo nextest run --workspace` (+ doctests), else `cargo test` |
| `test-cov` | `cargo llvm-cov --workspace --fail-under-lines $(COV_MIN)` |
| `lint` | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| `lint-fix` | `cargo clippy --fix` + `cargo fix` |
| `format` / `format-check` | `cargo fmt --all [-- --check]` |
| `typecheck` | `cargo check --workspace --all-targets` |
| `security` | `cargo audit` + `cargo deny check` |
| `doc` | `RUSTDOCFLAGS="-D rustdoc::broken_intra_doc_links" cargo doc --workspace --no-deps` |
| `check` | `format-check` + `lint` + `typecheck` + `security` + `test-cov` + `doc` |
| `install` | build `release-dist`, `install -m 0755` to `$(BINDIR)` (+ codesign on macOS) |
| `uninstall` | remove `$(BINDIR)/$(BIN)` |
| `bench` | `cargo bench --workspace` (criterion) |
| `bloat` | `cargo bloat --release -p $(BIN) --crates` |
| `deps-dupes` | `cargo tree -d` |
| `docker-build` / `docker-push` / `docker` | build (cargo-chef) / push / both |
| `run-up` / `run-down` | `docker compose up -d` / `down` |
| `clean` / `clean-all` | `cargo clean` / clean + uninstall |
| `info` / `help` | project info / target help |

## Variables
- `BIN` — which binary crate to run/install (default `hello`).
- `ARGS` — arguments passed to the binary.
- `COV_MIN` — coverage floor (default 80).
- `PREFIX` — install prefix; `/usr/local` if root, `$(HOME)/.local` otherwise. Override for packaging (`make install PREFIX=/opt/hello`).
- `BINDIR` — `$(PREFIX)/bin`.
- `VERSION` — from `git describe`, used for Docker tags.
- `MAKE_DOCKER_PREFIX`, `DOCKER_TAG` — Docker registry prefix and tag.

## Notes
- `check` is the pre-commit quality gate (now includes `doc`).
- Install goes to `~/.local/bin` (non-root) or `/usr/local/bin` (root); NOT `~/.cargo/bin`. Mind the PATH note the target prints.
- `release-dist` (panic=abort) is used only for the shipped binary; tests/benches always run on the unwinding `release`/`test` profiles.
- Optional tools (nextest, llvm-cov, audit, deny, bloat) degrade gracefully with an install hint if missing; CI installs them all.
