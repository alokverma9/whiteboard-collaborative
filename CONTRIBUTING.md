# Contributing to Inkroom

Thank you for your interest in contributing to Inkroom!

## Prerequisites

- **Rust:** `1.99.1` (pinned in `rust-toolchain.toml` with `rustfmt` and `clippy`)
- **Node.js:** `24` (`.nvmrc`) and **pnpm** `12.21.0`
- **Docker** & **Docker Compose** (for PostgreSQL 17)
- Optional tools: `just`, `cargo-nextest`, `cargo-deny`, `cargo-audit`, `sqlx-cli`

## Local Setup

```bash
cp .env.example .env
set -a && source .env && set +a
docker compose -f docker/compose.yml up -d db
cargo run -p inkroom-server -- migrate
cargo run -p inkroom-server
```

In a second terminal:

```bash
pnpm --dir web install
pnpm --dir web dev
```

## Code Conventions

### Rust

- `#![forbid(unsafe_code)]` is enabled in every workspace crate.
- No `unwrap()`, `expect()`, or `panic!` in non-test code; use typed errors with `thiserror`.
- Never hold a `std::sync::Mutex` guard across an `.await` point.
- All SQL queries must use `sqlx` with bind parameters (`sqlx::query!` / `sqlx::query_as!`). If you add or modify queries, run `cargo sqlx prepare --workspace -- --all-targets` so offline `.sqlx/` metadata stays in sync.
- Crate dependency boundaries: `inkroom-core` has no IO/async; `inkroom-realtime` never touches the DB; `inkroom-store` never touches sockets.

### TypeScript (`web/`)

- `strict` mode is enabled; avoid `any` (use `unknown` + `zod` validation).
- Files use `kebab-case.ts(x)`; React components are function components with named exports.
- User-visible copy lives in `web/src/lib/content/` (mirroring `docs/CONTENT.md`).
- Design tokens live in `web/src/styles/tokens.css` (mirroring `docs/DESIGN_SYSTEM.md`).

## Git & Commit Style

- Branch from `main` using a descriptive slug (e.g., `fix/ws-ticket-expiry` or `feat/export-options`).
- Follow [Conventional Commits](https://www.conventionalcommits.org/): `type(scope): imperative summary` (<= 72 chars).
  - **Types:** `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`
  - **Scopes:** `core`, `realtime`, `store`, `export`, `server`, `web`, `docker`, `db`, `ci`, `docs`
- Keep commits atomic (code + tests + docs together).

## Pre-PR Verification

Run the full CI check suite before opening a pull request (or `just ci` if `just` is installed):

```bash
bash scripts/check-public-files.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
cargo deny check
cargo audit
pnpm --dir web format:check
pnpm --dir web lint
pnpm --dir web typecheck
pnpm --dir web test
pnpm --dir web build
```

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
