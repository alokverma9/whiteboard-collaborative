# TECH_STACK

**Version policy.** Versions below are *baselines* (minimum major/minor known to fit this design).
In P00-07 the agent resolves the latest stable compatible versions, pins them (`Cargo.lock`,
`pnpm-lock.yaml`, `rust-toolchain.toml`, `.nvmrc`) and writes the exact values into the
"Resolved versions" table at the bottom. Never use `latest`, `*`, or git dependencies.

## Backend (Rust)

| Concern | Choice | Baseline | Why |
|---|---|---|---|
| Toolchain | Rust stable, edition 2024 | latest stable (≥ 1.90) | No GC pauses, predictable p99 |
| Async runtime | `tokio` | 1.x | Ecosystem standard |
| HTTP/WS | `axum` (+ `tower`, `tower-http`) | 0.8 / 0.5 / 0.6 | Built-in WebSocket, tower middleware (timeouts, limits, CORS, tracing) |
| CRDT | `yrs` | 0.2x (latest) | Yjs-compatible wire format, GC, tested |
| DB access | `sqlx` (postgres, rustls, migrate) | 0.8 | Compile-checked SQL, async, no ORM overhead |
| Blob storage | `object_store` | latest | One trait for local FS (dev) and S3-compatible R2 (prod) |
| Auth | `jsonwebtoken` + `reqwest` (rustls) for JWKS | 10.4+ / 0.12+ | Verify Clerk RS256 session JWTs (`aws_lc_rs` backend) |
| Caching | `moka` | 0.12 | JWKS cache, tickets, TTL |
| Rate limiting | `governor` (+ `tower_governor`) | latest | Per-IP and per-user limits |
| Errors | `thiserror` (libs), `anyhow` (bin only) | latest | Typed errors at boundaries |
| Config/secrets | `envy` or `figment`, `secrecy` | latest | Env-only config, secrets never logged |
| Observability | `tracing`, `tracing-subscriber` (JSON), `metrics` + `metrics-exporter-prometheus` | latest | Structured logs, Prometheus metrics |
| IDs/time | `uuid` (v7), `time` | latest | Index-friendly IDs |
| Export | `resvg`/`usvg`/`tiny-skia`, `svg2pdf`, `fontdb` | latest | Pure-Rust PNG + PDF, no headless browser |
| Spatial index | `rstar` | latest | Region queries for export |
| Allocator | `mimalloc` (benchmark vs `tikv-jemallocator` in P18) | latest | Flat RSS on long-running server |
| Billing | `stripe` via plain `reqwest` + webhook signature check (HMAC-SHA256) | — | Avoid heavy unofficial SDKs |

**Test/dev crates:** `tokio-test`, `proptest`, `insta`, `criterion`, `hdrhistogram`, `dhat`,
`cargo-nextest`, `cargo-llvm-cov`, `cargo-fuzz`, `cargo-deny`, `cargo-audit`, `wiremock`.

**Avoid:** `actix-web` (different runtime model), Diesel/SeaORM (unneeded), `automerge` (heavier memory),
`unsafe` (forbidden unless justified in DECISIONS), `unwrap()/expect()` in non-test code, `std::sync::Mutex`
held across `.await`, Supabase Realtime/Storage/Auth, shelling out to headless Chrome.

## Frontend (web/)

| Concern | Choice | Baseline |
|---|---|---|
| Language | TypeScript strict (`noUncheckedIndexedAccess`) | 5.x |
| Build | Vite | latest stable |
| UI | React | 19 |
| Routing | React Router (library mode) | 7 |
| Styling | Tailwind CSS + CSS variables (tokens in DESIGN_SYSTEM.md) | 4 |
| Primitives | Radix UI + `lucide-react` icons | latest |
| Server state | TanStack Query | 5 |
| UI state | Zustand | 5 |
| Auth | `@clerk/react` | 6.x |
| CRDT | `yjs`, `y-protocols`, `y-indexeddb` | 13.6.x |
| Validation | `zod` (validate every remote object before render) | latest |
| Spatial index | `rbush` | 4.x |
| Fonts | `@fontsource-variable/inter`, `@fontsource/jetbrains-mono` (self-hosted) | latest |
| Tests | Vitest, Testing Library, Playwright | latest |
| Package manager / Node | pnpm 10 / Node LTS (≥ 22) | — |

Rendering is a **custom Canvas2D renderer** (no Pixi/Konva) so culling, caching and hit-testing are ours.
**Avoid:** Redux, Next.js (SPA hosted on Cloudflare Pages is enough), `y-websocket` (custom provider needed
for ticket auth and extra message types), `localStorage` for tokens, any CDN-loaded scripts/fonts.

## Data and infrastructure

| Layer | Local | Production (P21 only) |
|---|---|---|
| Postgres | Docker `postgres:17-alpine` | Supabase Postgres (plain Postgres only: no Supabase Auth/Realtime/Storage) |
| Blobs (snapshots, versions) | `object_store` LocalFileSystem under `./.data/blobs` | Cloudflare R2 (S3 API) |
| Auth | Clerk development instance | Clerk production instance |
| Frontend host | Vite dev server | Cloudflare Pages |
| Rust server | `cargo run` / Docker | Hetzner VPS or Oracle Cloud free ARM VM (Docker) |
| Payments | Stripe test mode + Stripe CLI | Stripe test mode (demo) |
| CI | GitHub Actions | GitHub Actions |

## Resolved versions (filled in P00-07)

| Tool | Version | Date |
|---|---|---|
| rustc | `1.99.1` (`58cf8f9c3 2026-10-13`, pinned in `rust-toolchain.toml`) | 2026-12-08 |
| node / pnpm | `v24.22.1` (`.nvmrc`) / `12.21.0` (`packageManager`) | 2026-12-08 |
| axum / yrs / sqlx | `axum 0.8.9` (`ws`, `tower 0.5.3`, `tower-http 0.7.1`, `tokio 1.54.1`) / `yrs 0.28.2` / `sqlx 0.9.1` | 2026-12-08 |
| realtime (P06) | `yrs 0.28.2`, `futures-util 0.3.34`, `tokio-tungstenite 0.29.0` (dev), `libfuzzer-sys 0.4.13` (fuzz) | 2026-12-08 |
| auth / cache (P03) | `jsonwebtoken 10.4.0` (`aws_lc_rs`), `moka 0.12.16`, `reqwest 0.12.28` (`rustls`), `wiremock 0.6.5` (dev) | 2026-12-08 (updated 2026-12-10) |
| boards / share links (P04) | `governor 0.10.4`, `sha2 0.11.3`, `rand 0.10.4`, `subtle 2.6.1`, `unicode-normalization 0.1.26`, `proptest 1.12.0` (dev) | 2026-12-08 |
| react / vite / yjs | `react 19.3.1` / `vite 8.4.1` / `yjs 13.6.33` (`zustand 5.1.0`, `rbush 4.0.1`, `typescript 6.0.3`, `tailwindcss 4.3.5`, `vitest 5.1.2`) | 2026-12-08 |
| web shell (P05) | `@clerk/react 6.20.1`, `react-router 7.18.7`, `@tanstack/react-query 5.108.6`, `radix-ui 1.8.3`, `lucide-react 1.88.0`, `zod 4.6.7`, `@playwright/test 1.65.2`, `axe-core 4.14.1` | 2026-12-08 |
| postgres image | `postgres:17-alpine@sha256:f9cf3e1f0066f0eb0c48707d864f0ac5941e9ff454a072077d97a4d278d07d73` | 2026-12-08 |
| object storage (P09) | `object_store 0.14.2` (`LocalFileSystem` / `InMemory`) | 2026-12-08 |
