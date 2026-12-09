# Inkroom

Real-time collaborative whiteboard powered by a Rust (`axum` + `yrs`) backend and a React + TypeScript + Canvas2D frontend.

![Inkroom real-time collaboration demo](docs/assets/demo.gif)

## Why Inkroom?

Collaborative whiteboards often degrade on large boards, lose edits on flaky networks, or treat access control, version history, and self-hosting as afterthoughts. Inkroom is engineered around:

- **Room-per-actor concurrency:** Each active board runs as an isolated Tokio actor owning its `yrs::Doc`, presence map, and connection table — no locks on the hot path, and a slow room never blocks another.
- **Bounded memory & backpressure:** Every channel, queue, cache, and export pool has explicit caps (`256` reliable frames, `64` drop-oldest lossy cursor/live-stroke frames, `300s` idle room eviction).
- **Offline-first CRDT sync:** Clients persist boards locally in IndexedDB (`y-indexeddb`) and resync via state vectors on reconnect with zero lost edits.
- **Server-side authority & exports:** Role-based ACL (`owner`, `editor`, `viewer`), plan quotas, and `SVG`/`PNG`/`PDF` rendering (`resvg` + `svg2pdf`) are enforced and executed in Rust.

## Screenshots

| Light Theme (Canvas Editor) | Dark Theme (Canvas Editor) |
|---|---|
| ![Collaborative canvas editor in light theme](docs/assets/editor-collab.png) | ![Collaborative canvas editor in dark theme](docs/assets/editor-collab-dark.png) |

| Light Theme (Boards Dashboard) | Dark Theme (Boards Dashboard) |
|---|---|
| ![Boards dashboard in light theme](docs/assets/dashboard.png) | ![Boards dashboard in dark theme](docs/assets/dashboard-dark.png) |

## Architecture

```mermaid
flowchart LR
    Browser["Browser SPA<br/>(React + Canvas2D + Yjs + y-indexeddb)"]
    WS["WS Gateway<br/>(reader / writer tasks)"]
    HTTP["HTTP API<br/>(Clerk JWT + authorize)"]
    Room["Room Actor (1 per active board)<br/>(yrs::Doc + presence + fan-out)"]
    Persist["Write-Behind Persistence<br/>(1s / 64 KiB batching)"]
    Export["Export Pool<br/>(spawn_blocking + Semaphore)"]
    PG[("PostgreSQL 17<br/>(metadata, ACL, update tail)")]
    Obj[("Object Store<br/>(V2 snapshots, versions, S3/R2/local)")]

    Browser -- "REST JSON" --> HTTP
    Browser <-- "Binary WS frames (0x00..0x21)" --> WS
    HTTP --> PG
    HTTP --> Export
    WS -- "bounded mpsc" --> Room
    Room -- "batched updates" --> Persist
    Persist --> PG
    Persist --> Obj
    Export --> Obj
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full concurrency model, CRDT schema, and authorization matrix.

## Features

- **Canvas & tools:** Pan/zoom, freehand pen (quadratic mid-point smoothing), rectangle, ellipse, line, arrow, text, sticky notes, multi-select, move, resize, duplicate, z-order (fractional indexing), and light/dark themes.
- **Real-time sync & presence:** Binary WebSocket protocol with `yrs` / `Yjs` CRDT convergence, live ephemeral strokes (`LIVE_STROKE`), live cursors, and online member avatars.
- **Per-user undo/redo:** `Y.UndoManager` scoped to local edits so you never undo a collaborator's work.
- **Offline editing:** `y-indexeddb` local persistence with automatic state-vector resync on reconnect and local JSON snapshot export if access is revoked while offline.
- **Large-canvas performance:** Spatial indexing (`rbush` client / `rstar` server), viewport culling, and offscreen static-layer caching.
- **Version history:** Automatic checkpoints, named versions, side-by-side preview, and non-destructive forward-edit restore.
- **Access control & workspaces:** `owner` / `editor` / `viewer` roles, expiring/max-use share links, live role downgrade and `4403` revocation, team workspaces, and append-only audit logs.
- **Server-side exports:** Vector `SVG`, raster `PNG` (`resvg`), and `PDF` (`svg2pdf`) with pixel-area and timeout guards.
- **Plan limits & billing:** Free / Pro / Team / Enterprise quotas enforced server-side with Stripe test-mode checkout/portal webhooks.
- **Self-hosting:** Multi-stage Docker images and full-stack Docker Compose setup (see [docs/SELF_HOSTING.md](docs/SELF_HOSTING.md)).

## Measured Performance

All numbers below were measured on a 4-core/8-thread laptop (`i7-8650U`, 14 GiB RAM) running `inkroom-server`, PostgreSQL 17, and `inkroom-loadtest` (500 simulated `yrs` WebSocket clients across 50 rooms) on the same host. See [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for full methodology, `dhat` heap profiling, allocator benchmarks (`mimalloc` vs `tikv-jemallocator`), and recorded deviations.

| Metric | Measured Result |
|---|---|
| Server apply/enqueue (`500` conns / `50` rooms, `30s` tuned) | `mean = 0.058 ms`, `p99 <= 0.250 ms` |
| Reconnect resync (`~1 MiB` doc) | `p50 = 41.02 ms`, `p95 = 63.39 ms` (`55.01 ms` post-1h soak) |
| Steady-state RSS (`500` conns / `50` rooms) | `116.62 MiB` (`238.8 KiB/conn`, `30s`); `176.41 MiB` (`60s` `mimalloc`) |
| 1-hour soak (`3609.4s`, `1.20M` draws, `1.76M` cursors) | `0` client errors, `0` dropped frames, `0` backpressure disconnects |
| Heap leaks at shutdown (`dhat-heap`) | `0 B` leaked across all top allocation sites |

## Quick Start (Local Development)

### Prerequisites

- **Rust** `1.99.1` (managed via `rust-toolchain.toml`)
- **Node.js** `24` (`.nvmrc`) and **pnpm** `12` (`corepack enable`)
- **Docker** + **Docker Compose**
- A [Clerk](https://clerk.com) development application (publishable key, issuer URL, and JWKS URL)

### 1. Configure environment & start PostgreSQL

```bash
git clone https://github.com/alokverma9/whiteboard-collaborative.git
cd whiteboard-collaborative
cp .env.example .env
# Edit .env and set CLERK_ISSUER, CLERK_JWKS_URL, and VITE_CLERK_PUBLISHABLE_KEY
docker compose -f docker/compose.yml up -d db
```

### 2. Run database migrations & start the Rust server

```bash
set -a && source .env && set +a
cargo run -p inkroom-server -- migrate
cargo run -p inkroom-server
```

The API listens on `http://127.0.0.1:8080` and Prometheus metrics on `http://127.0.0.1:9090/metrics` (configurable via `HTTP_BIND` / `METRICS_BIND` in `.env`).

### 3. Install frontend dependencies & start Vite

```bash
pnpm --dir web install
pnpm --dir web dev
```

Open [http://localhost:5173](http://localhost:5173).

### Full-stack Docker Compose (no Rust/Node toolchain required)

```bash
cp .env.example .env
# Set Clerk keys in .env
docker compose -f docker/compose.yml --profile full up --build
```

See [docs/SELF_HOSTING.md](docs/SELF_HOSTING.md) for production container configuration, object storage (S3/R2), and reverse proxy setup.

### Running Tests & Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
pnpm --dir web lint
pnpm --dir web typecheck
pnpm --dir web test
pnpm --dir web e2e
```

## Project Structure

```text
.
├── crates/
│   ├── inkroom-core/       # Domain types, IDs, RBAC authorize(), plan limits (no IO)
│   ├── inkroom-realtime/   # Binary WS codec, RoomActor, presence, bounded queues (no DB)
│   ├── inkroom-store/      # sqlx PostgreSQL repositories, migrations, ObjectStore wrapper
│   ├── inkroom-export/     # Scene model, spatial culling, SVG/PNG/PDF export
│   ├── inkroom-server/     # Axum HTTP/WS server, Clerk JWT auth, Stripe webhooks, metrics
│   └── inkroom-loadtest/   # Multi-room WebSocket load & soak generator
├── migrations/             # Forward-only PostgreSQL 17 migrations
├── fixtures/               # Shared Rust + TypeScript CRDT conformance fixtures
├── web/                    # React 19 + TypeScript + Tailwind v4 + Canvas2D SPA
├── docker/                 # Multi-stage Dockerfiles & Docker Compose stack
├── scripts/                # Public-file gate & seed helpers
└── docs/                   # Architecture, API, DB schema, security, performance, self-hosting
```

## Documentation

- [Product Requirements](docs/PRD.md)
- [Architecture](docs/ARCHITECTURE.md)
- [API & WebSocket Protocol](docs/API_SPEC.md)
- [Database Schema](docs/DATABASE_SCHEMA.md)
- [Performance & Memory Report](docs/PERFORMANCE.md)
- [Security Architecture](docs/SECURITY.md) & [Security Review](docs/SECURITY_REVIEW.md)
- [Self-Hosting Guide](docs/SELF_HOSTING.md)
- [Deployment Runbook](docs/DEPLOYMENT.md)
- [Testing Strategy](docs/TESTING.md)
- [Architecture Decisions](docs/DECISIONS.md)

## Contributing, Security & License

- [Contributing Guide](CONTRIBUTING.md)
- [Security Disclosure Policy](SECURITY.md)
- [Changelog](CHANGELOG.md)
- [MIT License](LICENSE)
