# SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
# SPDX-License-Identifier: CC0-1.0

# just manual: https://github.com/casey/just/#readme

# Ignore the .env file that is only used by the web service
set dotenv-load := false

_default:
    @just --list

# Set up (and update) tooling
setup:
    # Ignore rustup failures, because not everyone might use it
    rustup self update || true
    # cargo-edit is needed for `cargo upgrade`
    cargo install \
        just \
        cargo-edit \
        cargo-hack \
        trunk
    pip install -U pre-commit
    #pre-commit install --hook-type commit-msg --hook-type pre-commit

# Upgrade (and update) dependencies
upgrade: setup
    pre-commit autoupdate --freeze
    # Add --pinned for also considering pinned dependencies from time to time.
    cargo upgrade --ignore-rust-version --incompatible
    cargo update

# Format source code
fmt:
    cargo fmt --all

# Run pre-commit hooks
pre-commit:
    pre-commit run --all-files

audit-dependencies:
    cargo deny check

# Check all lib/bin projects individually with selected features (takes a long time)
check-crates:
    cargo hack --each-feature --exclude-features json-api check --locked --all-targets -p aoide
    cargo hack --feature-powerset check --locked --all-targets -p aoide-backend-embedded
    cargo hack --feature-powerset check --locked --all-targets -p aoide-backend-webapi-json
    cargo hack --feature-powerset --exclude-features js check --locked --all-targets -p aoide-core
    cargo hack --feature-powerset check --locked --all-targets -p aoide-core-api
    cargo check --locked --all-targets --features frontend -p aoide-core-api-json
    cargo check --locked --all-targets --features backend -p aoide-core-api-json
    cargo check --locked --all-targets --features backend,frontend,json-schema -p aoide-core-api-json
    cargo hack --feature-powerset check --locked --all-targets -p aoide-core-json
    cargo hack --feature-powerset check --locked --all-targets -p aoide-desktop-app
    cargo hack --feature-powerset check --locked --all-targets -p aoide-file-collection-app
    cargo hack --feature-powerset check --locked --all-targets -p aoide-media-file
    cargo hack --feature-powerset check --locked --all-targets -p aoide-repo
    cargo hack --feature-powerset check --locked --all-targets -p aoide-repo-sqlite
    cargo hack --feature-powerset check --locked --all-targets -p aoide-search-index-tantivy
    cargo hack --feature-powerset check --locked --all-targets -p aoide-storage-sqlite
    cargo hack --feature-powerset check --locked --all-targets -p aoide-usecases
    cargo hack --feature-powerset check --locked --all-targets -p aoide-usecases-sqlite
    cargo hack --feature-powerset check --locked --all-targets -p aoide-websrv
    cargo hack --feature-powerset check --locked --all-targets -p aoide-websrv-axum-sqlite

check-crates-wasm:
    cargo check --locked --all-targets --features js --target wasm32-unknown-unknown -p aoide-core
    cargo check --locked --all-targets --features js,serde --target wasm32-unknown-unknown -p aoide-core
    cargo check --locked --all-targets --features js --target wasm32-unknown-unknown -p aoide-core-json
    cargo check --locked --all-targets --features js --target wasm32-unknown-unknown -p aoide-core-api
    cargo check --locked --all-targets --features js,frontend --target wasm32-unknown-unknown -p aoide-core-api-json
    cargo check --locked --all-targets --features js,backend --target wasm32-unknown-unknown -p aoide-core-api-json
    cargo check --locked --all-targets --features js,backend,frontend --target wasm32-unknown-unknown -p aoide-core-api-json
    cargo check --locked --all-targets --features js --target wasm32-unknown-unknown -p aoide-repo
    cargo check --locked --all-targets --features js --target wasm32-unknown-unknown -p aoide-usecases

# Run clippy on the workspace (both dev and release profile)
clippy:
    cargo clippy --locked --workspace --all-targets --no-deps --profile dev -- -D warnings --cap-lints warn
    cargo clippy --locked --workspace --all-targets --no-deps --profile release -- -D warnings --cap-lints warn

# Fix lint warnings
fix:
    cargo fix --locked --workspace --all-targets --all-features
    cargo clippy --locked --workspace --no-deps --all-targets --all-features --fix

# Run tests
test:
    RUST_BACKTRACE=1 cargo test --locked --workspace -- --nocapture
    RUST_BACKTRACE=1 cargo test --locked --workspace --no-default-features -- --nocapture
    RUST_BACKTRACE=1 cargo test --locked --workspace --all-features -- --nocapture

# Run all benchmarks (ignored by default when running tests)
bench: bench-sql-like bench-track-search

# Benchmark the custom SQL LIKE function, optionally also on an existing database file
bench-sql-like database='':
    {{ if database == "" { "" } else { "AOIDE_BENCH_DATABASE=" + quote(database) } }} \
    cargo test --locked --release -p aoide-repo-sqlite --lib -- --ignored --nocapture bench_sql_like

# Benchmark the track search of the file collection app with synthetic tracks, optionally reusing a database file
bench-track-search database='':
    {{ if database == "" { "" } else { "AOIDE_BENCH_TRACK_SEARCH_DATABASE=" + quote(database) } }} \
    cargo test --locked --release -p aoide-file-collection-app -- --ignored --nocapture bench_track_search

depgraph-svg:
    cargo depgraph --all-features --focus aoide-core | dot -T svg -o aoide-depgraph.svg

[confirm]
publish dryrun='--dry-run':
    cargo publish '{{dryrun}}' -p aoide-core
    cargo publish '{{dryrun}}' -p aoide-core-api
    cargo publish '{{dryrun}}' -p aoide-core-api-json
    cargo publish '{{dryrun}}' -p aoide-core-json
    cargo publish '{{dryrun}}' -p aoide-media
    cargo publish '{{dryrun}}' -p aoide-repo
    cargo publish '{{dryrun}}' -p aoide-usecases
    cargo publish '{{dryrun}}' -p aoide-storage-sqlite
    cargo publish '{{dryrun}}' -p aoide-repo-sqlite
    cargo publish '{{dryrun}}' -p aoide-usecases-sqlite
    cargo publish '{{dryrun}}' -p aoide-search-index-tantivy
    cargo publish '{{dryrun}}' -p aoide-backend-embedded
    cargo publish '{{dryrun}}' -p aoide-desktop-app
    cargo publish '{{dryrun}}' -p aoide
