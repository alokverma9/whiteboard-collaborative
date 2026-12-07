set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Start local Postgres database
db:
    docker compose -f docker/compose.yml up -d db

# Stop local Docker services
db-down:
    docker compose -f docker/compose.yml down

# Run database migrations
migrate:
    cargo run -p inkroom-server -- migrate

# Seed local database with synthetic dev fixtures
seed:
    bash scripts/seed.sh

# Regenerate sqlx offline query metadata
sqlx-prepare:
    cargo sqlx prepare --workspace -- --all-targets

# Verify sqlx offline query metadata is up to date
sqlx-check:
    cargo sqlx prepare --check --workspace -- --all-targets

# Run Rust server locally
server:
    cargo run -p inkroom-server

# Run web frontend dev server
web:
    pnpm --dir web dev

# Check formatting (Rust + Web)
fmt:
    cargo fmt --all -- --check
    pnpm --dir web format:check

# Auto-format (Rust + Web)
fmt-fix:
    cargo fmt --all
    pnpm --dir web format

# Run linters (Rust + Web)
lint:
    cargo clippy --workspace --all-targets -- -D warnings
    pnpm --dir web lint

# Run TypeScript typecheck
typecheck:
    pnpm --dir web typecheck

# Run unit tests (Rust + Web)
test:
    cargo nextest run --workspace
    pnpm --dir web test

# Build workspace and web bundle
build:
    cargo build --workspace
    pnpm --dir web build

# Run supply-chain security checks
supply-chain:
    cargo deny check
    cargo audit
    pnpm --dir web audit

# Verify no local-only or secret files are tracked/staged
public-files:
    bash scripts/check-public-files.sh

# Full CI suite
ci: public-files fmt lint typecheck test build supply-chain
