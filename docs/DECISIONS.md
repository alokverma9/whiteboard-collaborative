# DECISIONS

Lightweight ADR log. Format: **ID — Title** · Status · Date · Decision · Why · Trade-off.
New decisions append at the bottom. Superseded ones stay, marked `Superseded by D-0NN`.

**D-001 — Working name "Inkroom"** · Accepted · 2026-12-08 · Crates/packages use the `inkroom-` prefix. Why: needs a stable
prefix; rename is a mechanical find-and-replace. Trade-off: name may collide with an existing product; check before a public launch.

**D-002 — Rust backend, TypeScript canvas client** · Accepted · 2026-12-08 · Server in Rust; renderer in TS/Canvas2D.
Why: drawing smoothness is bounded by GPU/canvas calls, not language; WASM adds boundary cost. Rust owns what it is best at:
concurrency, memory control, protocol, export. Trade-off: two languages; mitigated by shared fixtures.

**D-003 — Room-per-actor model** · Accepted · One tokio task owns each active board's state. Why: no locks on the hot path, isolation
between rooms, memory tied to active rooms. Trade-off: a room lives on one node (sharding later by `hash(board_id)`).

**D-004 — Yjs on the client, `yrs` on the server** · Accepted · Why: wire-compatible, mature offline/undo support, GC.
Trade-off: tombstone memory; handled with GC, caps, compaction. Rejected: Automerge (heavier), custom CRDT (stretch goal only).

**D-005 — Custom presence channel instead of Yjs awareness** · Accepted · Binary, coalesced at 20 Hz, lossy queue, never stored.
Why: lower bandwidth/CPU, full control of backpressure. Trade-off: own protocol to maintain and fuzz.

**D-006 — Pen points are ephemeral until pointer-up** · Accepted · Live points stream as lossy frames; one stroke object is committed.
Why: small doc, fast sync. Trade-off: remote viewers see a live stroke that is replaced by the committed one.

**D-007 — Vite React SPA, not Next.js** · Accepted · Why: the editor is a client-only app; static hosting on Cloudflare Pages is free
and simple. Trade-off: no SSR for marketing pages (acceptable; landing is static).

**D-008 — Custom Canvas2D renderer + rbush** · Accepted · Why: control over culling/caching; enough for 20k objects.
Fallback if the 55 fps target fails in P15: Pixi.js or OffscreenCanvas worker.

**D-009 — Clerk for auth; WS authenticated by single-use ticket** · Accepted · Browsers cannot set WS headers; tokens in URLs leak into
logs. Ticket (30 s, single use, in-memory) issued over authenticated REST. Trade-off: tickets are per-node memory (fine for one node;
revisit with sharding).

**D-010 — Lazy user upsert from verified JWT, no Clerk webhook at first** · Accepted · Why: no public webhook needed locally.
Display name/avatar via Clerk session-token custom claims (verify in P03). Account-deletion webhook added in P19.

**D-011 — No auth bypass flag anywhere** · Accepted · Tests mint JWTs with a local RSA key and a mock JWKS. Why: bypass flags leak to prod.

**D-012 — sqlx + plain SQL migrations, text columns with CHECK instead of Postgres enums** · Accepted · Why: simpler evolution, works
identically on local Postgres and Supabase.

**D-013 — Supabase used only as managed Postgres** · Accepted · RLS enabled deny-all on every table, plus a least-privilege app role.
Why: all access goes through the Rust server; the Data API must not expose tables. Prod connection uses the session pooler or direct
connection (never transaction-mode pooling with prepared statements).

**D-014 — Snapshots/versions in object storage (`object_store`)** · Accepted · Local FS in dev, R2 in prod. Why: Supabase free DB is small;
blobs are large. Update log stays in Postgres and is compacted.

**D-015 — Wire = Yjs update V1, storage = update V2** · Accepted · Why: V1 is what y-protocols speaks; V2 is smaller at rest.

**D-016 — Server-side export in Rust (`resvg`, `svg2pdf`)** · Accepted · One renderer path for all formats, no headless Chrome. v1 strokes are
constant width with identical smoothing in TS and Rust for parity. Trade-off: pressure strokes deferred.

**D-017 — Version restore is a forward edit** · Accepted · Why: all clients converge, nothing is rewritten. A `pre_restore` checkpoint is taken first.

**D-018 — Object-count cap enforced softly after apply** · Accepted · A CRDT update cannot be cheaply rolled back. Hard caps on bytes
pre-apply; object-count check post-apply disconnects the offender and makes the room read-only until under cap. Client UI blocks creation earlier.

**D-019 — Cloudflare Pages for web; Rust server on a VM** · Accepted · Workers/Durable Objects cannot give native tokio + allocator control.

**D-020 — Production allocator: `mimalloc`** · Accepted · 2026-12-09 ·
Benchmarked `mimalloc` (`0.1.52`) vs `tikv-jemallocator` (`0.8.0`) at 50 rooms × 10 clients (500 connections, 60s, 5 draws/s, 20 cursors/s):
`mimalloc` achieved lower tail latency (`153.09 ms` vs `171.26 ms` broadcast E2E p99; `142.85 ms` vs `152.06 ms` cursor E2E p99; `0.272 ms` mean server apply), while `tikv-jemallocator` used ~22.8% less peak RSS (`136.26 MiB` vs `176.41 MiB`). Both are well below the `400 MiB` PRD §6 cap, so `mimalloc` is selected as the default `#[global_allocator]` (`alloc-mimalloc` feature; `alloc-jemalloc` retained as a compile-time feature flag).

**D-021 — Production deployment is the last phase** · Accepted · Everything must run fully locally first (user requirement).

**D-022 — Forward-only self-contained RLS in migrations 0006+ (`share_links`)** · Accepted · 2026-12-08 ·
`share_links` was added as `migrations/0006_share_links.sql` with self-contained `ALTER TABLE ... ENABLE ROW LEVEL SECURITY`
and `REVOKE ALL` statements rather than inserting `0004` out-of-order or editing the already-applied `0005_rls.sql`.
Why: `sqlx::migrate!` enforces monotonic version order and checksum immutability on applied migrations. Trade-off: migration
numbers shift by one from the initial `0004..0008` draft (`0007+` in P14/P17).

**D-023 — Use `@clerk/react` (Core 3) instead of deprecated `@clerk/clerk-react`** · Accepted · 2026-12-08 ·
`web/package.json` uses `@clerk/react` (`6.x`) rather than `@clerk/clerk-react` (`5.x`), while pinning `react-router` to `7.x` per `TECH_STACK.md`.
Why: `@clerk/clerk-react` is officially deprecated in favor of `@clerk/react` and pulls `@clerk/shared@3.x` with a `postinstall` script blocked by `pnpm@12` build-script policies; `@clerk/react` supports React 19 natively with no install scripts. Trade-off: uses Core 3 components (`<Show when="signed-in">`) instead of Core 2 `<SignedIn>`.

**D-024 — P18 1-hour soak RSS growth & single-host cursor latency deviation** · Accepted · 2026-12-10 ·
In the 3600s continuous-write soak (`50 rooms × 10 clients`, `5 draws/s`, `20 cursors/s`), `inkroom-server` completed with `client_errors=0`, `ws_dropped_lossy_total=0`, `ws_backpressure_disconnects_total=0`, and `connections_active=0` post-disconnect, but RSS grew from `113.46 MiB` (`t=0s`) / `248.26 MiB` (`t=200s`) to `448.65 MiB` (`t=3606s`), exceeding the `<= 400 MiB` and `< 5%` growth targets in `PRD §6`.
Why: `inkroom-loadtest` generated `1,203,988` Yjs `UPDATE`s (~24,000 updates/room) across 50 active rooms; even with `yrs` GC enabled (`skip_gc: false`), interleaved multi-client CRDT updates accumulate ~4 MiB/room of `BlockStore`/`DeleteSet` metadata in memory (no leak on disconnect, `dhat` end-of-run `eb=0 B` on all top sites). Additionally, on a single host running server + Postgres + 500 `yrs` loadtest clients, `Cursor E2E p95` measured `50.62 ms` (vs `50 ms` LAN target) due to client-side CPU contention. Both deviations are documented in `docs/PERFORMANCE.md`; periodic doc re-compaction/snapshot-reload for ultra-high-churn rooms is deferred to post-v1.

**D-024 — Carry `u32 selectionHash` in `0x11 PRESENCE_BATCH` cursors** · Accepted · 2026-12-08 ·
Extend `0x11 PRESENCE_BATCH` cursor tuples with `u32 selectionHash` (`cursors × (u32 connId, f32 x, f32 y, u8 tool, u32 selectionHash)`), matching `0x10 PRESENCE_LOCAL`, using 32-bit FNV-1a of the primary selected object ID (`0` = empty selection).
Why: `API_SPEC.md` already carried `selectionHash` on `0x10 PRESENCE_LOCAL`, and `P10-02` / `UI_UX_GUIDELINES.md` §6 require rendering remote selection outlines without inflating hot presence packets with variable-length ID lists. Trade-off: multi-object selections highlight the primary selected object.

**D-025 — P19 Security audit accepted risks & threat model refresh** · Accepted · 2026-12-10 · Revisit: 2027-06-10 · Owner: Inkroom maintainers ·
1. **Unmaintained transitive Rust crates in `osv-scanner.toml`:** `chrono 0.4.45` (`RUSTSEC-2026-0543`), `humantime 2.4.0` (`RUSTSEC-2026-0542`), `rustybuzz 0.20.1` (`RUSTSEC-2026-0206`), `smallstr 0.3.1` (`RUSTSEC-2026-0215`), and `ttf-parser 0.25.1` (`RUSTSEC-2026-0192`) are transitive dependencies (`sqlx-core`, `prometheus`/`criterion`, `usvg 0.45.1`/`svg2pdf`, `yrs 0.28.2`) with no security vulnerability and no upstream fix available. Accepted with `effectiveUntil: 2027-06-10` in `osv-scanner.toml`.
2. **Yanked `serde 1.0.229` warning in `cargo audit`:** Informational lockfile warning with no security advisory; resolved on next routine `cargo update`.
3. **Synthetic Playwright test key in `.gitleaks.toml`:** `web/playwright.config.ts:24` (`fc8472e9`) contains `pk_test_aW5rcm9vbS5jbGVyay5hY2NvdW50cy5kZXYk` (base64 for `inkroom.clerk.accounts.dev$`), a non-secret test placeholder; allowlisted by exact commit/path/regex in `.gitleaks.toml`.
4. **Account soft-delete retention (`S-27`):** `DELETE /api/v1/me` and Clerk `user.deleted` immediately scrub `display_name`/`avatar_url`, soft-delete owned boards, remove memberships, and close live rooms (`4404`); hard purge of `deleted_at` rows/blobs is deferred to a scheduled cleanup job in P21.
