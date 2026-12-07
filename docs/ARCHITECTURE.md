# ARCHITECTURE

## 1. System context

```
 Browser (React SPA on Cloudflare Pages in prod)
 ├─ Canvas2D renderer  ── reads ──▶ Yjs Doc (source of truth for board content)
 ├─ y-indexeddb (offline copy)
 └─ custom WS provider ──binary frames──▶ ┐
                                           │  REST (JSON) + WS upgrade
 ┌─────────────────────────────────────────▼───────────────────────────┐
 │ inkroom-server (axum, one process)                                  │
 │  HTTP routes ─▶ auth (Clerk JWT) ─▶ authorize(role, plan)           │
 │  WS gateway ─▶ per-connection reader/writer tasks                   │
 │        │ mpsc (bounded)                                             │
 │        ▼                                                            │
 │  Room registry ─▶ Room actor (1 tokio task per ACTIVE board)        │
 │        │ owns yrs::Doc, presence map, connection table              │
 │        ▼ write-behind (batched)                                     │
 │  Persistence worker ─▶ Postgres (metadata, ACL, update log)         │
 │                     └▶ ObjectStore (snapshots, versions)            │
 │  Export pool (spawn_blocking + semaphore) ─▶ SVG / PNG / PDF        │
 └─────────────────────────────────────────────────────────────────────┘
 External: Clerk (JWKS), Stripe (webhooks), Supabase Postgres (prod), R2 (prod)
```

## 2. Repository layout

```
inkroom/
├─ Cargo.toml                 # workspace
├─ rust-toolchain.toml  rustfmt.toml  deny.toml  justfile
├─ crates/
│  ├─ inkroom-core/           # domain: ids, Role, Action, can(), plans, doc-schema helpers. NO IO.
│  ├─ inkroom-realtime/       # protocol codec, room actor, presence, backpressure. No DB.
│  ├─ inkroom-store/          # sqlx repos, migrations runner, ObjectStore wrapper
│  ├─ inkroom-export/         # Scene model, SVG writer, PNG/PDF rendering
│  ├─ inkroom-server/         # bin: config, routes, auth, ws gateway, wiring, metrics
│  └─ inkroom-loadtest/       # bin: load generator
├─ migrations/                # sqlx migrations (plain Postgres, Supabase-compatible)
├─ fixtures/                  # CRDT conformance fixtures shared by Rust + TS tests
├─ web/
│  └─ src/
│     ├─ app/                 # router, providers, layouts
│     ├─ features/{boards,editor,presence,history,export,billing,workspaces}/
│     ├─ lib/{api,crdt,ws,render,geometry,content}/
│     ├─ components/          # design-system primitives
│     └─ styles/              # tokens.css, globals.css
├─ docker/                    # compose.yml, Dockerfile.server, Dockerfile.web
├─ scripts/                   # check-public-files.sh, seed, dev helpers
├─ docs/                      # public design docs (this folder)
└─ .github/                   # workflows, templates, dependabot
```

**Dependency rules (enforced by review + `cargo deny` bans):**
`core` ← `realtime`, `store`, `export` ← `server`. `realtime` never touches the DB; `store` never touches
sockets; `core` has no async and no IO.

## 3. Concurrency model (the latency + memory story)

- **Room = actor.** One tokio task owns the `yrs::Doc`, the presence map and the connection table. No locks on the
  hot path. A slow room cannot block another.
- **Connection = two tasks.** Reader (socket → decode → `RoomCommand`) and writer (queues → socket).
- **Two outbound queues per connection:**
  1. *Reliable* (bounded mpsc, default 256 frames): doc updates, control messages. Overflow ⇒ close with `1013`;
     client reconnects and resyncs via state vectors (cheap, correct).
  2. *Lossy* (bounded ring, default 64, drop-oldest): presence and live-stroke points. Never blocks the room.
  The writer uses `select! { biased; reliable first }`.
- **Zero-copy fan-out.** A broadcast frame is one `bytes::Bytes`; each connection gets a refcounted clone, not a copy.
- **Never hold a yrs transaction across `.await`.** Apply update → collect outgoing bytes → drop txn → send.
- **CPU-heavy work off the runtime.** Exports and snapshot encoding use `spawn_blocking` behind a `Semaphore`.
- **Room tick (default 20 Hz):** coalesces presence into one batched frame per recipient. Doc updates are
  forwarded immediately (no tick delay). Under load, adaptive micro-batching (≤ 8 ms window) merges updates.
- **Heartbeats:** server ping every 20 s, close after 60 s without pong.

## 4. CRDT document schema (the contract between TS and Rust)

One `Y.Doc` per board. Wire format: Yjs update V1 (y-protocols). Storage format: update V2 (smaller).

```
meta:    Y.Map   { schemaVersion: 1 }
objects: Y.Map<objectId(uuid string), Y.Map>
           common:  type, x, y, w, h, rotation, z (fractional index string),
                    createdBy, createdAt
           stroke:  points (Uint8Array, int16 delta-quantized), color, width
           shape:   fill, stroke, strokeWidth, (rect|ellipse|line|arrow specifics)
           text:    text (Y.Text), fontSize, color
           sticky:  text (Y.Text), color
```

Rules:
- **Each property is its own key** so concurrent edits to different properties both survive.
- **Strokes are immutable once committed** (move/recolor only change other keys).
- **Z-order uses fractional indexing**, never array positions.
- **Pen points are not written to the doc while drawing.** They stream as ephemeral `LIVE_STROKE` frames;
  one object is committed on pointer-up. This keeps the doc small and sync fast.
- Clients **validate every remote object with zod** before it reaches the renderer (hostile data defense).
- Server never trusts the doc shape for security; it only enforces size/count limits and ACL.
- Conformance: `fixtures/*.bin` + JSON expectations are decoded by both Rust and TS tests.

**Rendering parity (v1):** constant-width strokes, quadratic mid-point smoothing, identical algorithm in
`web/src/lib/render/stroke.ts` and `crates/inkroom-export/src/stroke.rs`. Documented with test vectors.

## 5. Data flows

**Join.** `POST /boards/:id/ws-ticket` (Bearer JWT) → ACL check → single-use ticket (30 s, in-memory, bound to
user, board, role, origin) → `GET /ws/boards/:id?ticket=…` → Origin check → ticket consumed → room
`get_or_spawn` → load snapshot + tail from store (first joiner) → y-sync handshake → presence snapshot.

**Edit.** Client applies locally (instant) → batched update frame (16–50 ms) → reader decodes, size/rate checks →
room actor: role check → `apply_update` → enqueue same `Bytes` to peers → append to persistence buffer.

**Live stroke.** `LIVE_STROKE` frames (stroke id + point deltas) → lossy queue to peers → peers render
ephemeral strokes; on commit the real object arrives via the reliable path and the ephemeral one is dropped.

**Reconnect/offline.** Client keeps its Yjs doc (and IndexedDB copy). On connect: `SYNC_STEP1` with its state
vector; server answers with the missing diff and asks for the client's diff. Nothing is lost; CRDT merges.

**Persistence.** Update buffer flushes every 1 s or 64 KiB (merged with `merge_updates_v1`) into
`board_updates`. Compaction: when tail > 500 rows or > 2 MiB, or on eviction, encode full state V2 → object store
→ update `boards.snapshot_key/snapshot_seq` → delete compacted rows. Crash window = one flush interval; clients
re-send what they hold on reconnect.

**Eviction.** Room with 0 connections for `ROOM_IDLE_SECS` (300) → final snapshot → actor exits → memory freed.
Memory scales with *active* rooms, not total boards.

**Version restore.** Load checkpoint into a scratch doc → in the live doc, in one transaction, delete objects
absent from the checkpoint and overwrite the rest. It is a *forward edit*, so all clients converge and nobody's
history is lost. A `pre_restore` checkpoint is taken first.

**Export.** Auth + plan check → read doc (live room via command, or snapshot) → `Scene` → region filter with
`rstar` → SVG string (escaped, no external refs) → `resvg` PNG / `svg2pdf` PDF → stream. Pixel-area cap,
timeout, semaphore.

## 6. Authorization (server-side only)

Order: **authn → membership/role → plan entitlement → resource limit.** Every handler calls
`authorize(ctx, board, Action)`; no handler reads a board without it.

| Action | Owner | Editor | Viewer | Workspace admin |
|---|---|---|---|---|
| View board, receive updates/presence | ✔ | ✔ | ✔ | ✔ |
| Send doc updates | ✔ | ✔ | ✘ | ✔ |
| Send presence/cursor | ✔ | ✔ | ✔ | ✔ |
| Rename / change visibility | ✔ | ✘ | ✘ | ✔ |
| Manage members, share links | ✔ | ✘ | ✘ | ✔ |
| Delete board | ✔ | ✘ | ✘ | ✔ |
| Export | ✔ | ✔ | ✔ | ✔ |
| Create named version | ✔ | ✔ | ✘ | ✔ |
| Restore version | ✔ | ✘ | ✘ | ✔ |

Role changes while connected: `RoomCommand::MemberChanged` updates the live connection or closes it (`4403`).

## 7. Client architecture

- **Board content = Yjs doc.** Never mirrored into React state.
- **Ephemeral UI state = Zustand** (tool, selection, camera, hover). Read in the render loop via `getState()`.
- **Server state = TanStack Query** (boards, members, versions, plans).
- **Render loop:** `requestAnimationFrame` with a dirty flag; draws only visible objects (rbush query), DPR-aware,
  static layer cached to an offscreen bitmap and invalidated by region.
- **Input:** pointer events with `getCoalescedEvents()`, batched network sends, remote cursor interpolation.
- **Undo:** `Y.UndoManager` with tracked origin = local client only.

## 8. Memory management plan

| Mechanism | Setting |
|---|---|
| Max WS message | 1 MiB (`WS_MAX_MESSAGE_BYTES`) |
| Max doc encoded size | Per plan (Free 2 MiB, Pro 16 MiB, Team 32 MiB) |
| Max objects | Per plan; hard check on room load and soft post-apply check (offender disconnected, room read-only until under cap) |
| Max connections per room / per IP | 50 / 20 |
| Outbound queues | Bounded (256 reliable, 64 lossy) |
| Room eviction | 300 s idle |
| yrs GC | Enabled; version history uses checkpoints, never in-doc snapshots |
| Update log | Compacted (see Persistence) |
| Allocator | mimalloc vs jemalloc decided in P18 |
| Measurement | `dhat` heap profiles, RSS soak, `/metrics` gauges per room |

## 9. Observability

Metrics (Prometheus, served on a separate internal port): `rooms_active`, `connections_active`,
`ws_frames_in/out_total`, `ws_dropped_lossy_total`, `ws_backpressure_disconnects_total`,
`room_update_apply_seconds` (histogram), `room_broadcast_fanout`, `persist_flush_seconds`,
`snapshot_bytes`, `export_seconds{format}`, `http_request_seconds{route,status}`, `process_resident_bytes`.
Logs: JSON, one `request_id` per request, `board_id`/`user_id` span fields, **never** tokens, tickets or doc contents.

## 10. Failure modes

| Failure | Behavior |
|---|---|
| DB down | `/readyz` fails; live rooms keep working from memory, flushes retry with backoff, buffer capped then room goes read-only with a clear control message |
| Blob store down | Snapshots retry; update log keeps growing within cap |
| Slow client | Lossy frames dropped; reliable overflow ⇒ disconnect + resync |
| Server restart | Graceful: stop accepting, flush all rooms (≤ 15 s), close sockets with `1012`; clients auto-reconnect |
| Clerk JWKS unreachable | Cached keys keep validating; unknown `kid` refetch has a cooldown |
| Malformed frame/update | Counted, connection closed after N strikes; never panics |
