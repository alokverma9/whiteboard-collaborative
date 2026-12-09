# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.14.0] - 2026-12-10

### Added

- `DELETE /api/v1/me` self-service account deletion and `POST /api/v1/webhooks/clerk` (`user.deleted` Svix HMAC-SHA256 verification, idempotent replay protection, PII scrubbing, and live WebSocket room closure `4404`) (`P19-06`).
- `.github/workflows/security.yml` with SHA-pinned CodeQL (`rust`, `javascript-typescript`) and OSV-Scanner, plus `.gitleaks.toml` and `osv-scanner.toml` (`P19-03`, `P19-04`).
- `docs/SECURITY_REVIEW.md` covering `S-01`–`S-32` audit, `cargo-fuzz` runs (`decode_frame`, `decode_yjs_update`, `svg_writer`), OWASP ZAP baseline scan, and accepted risks (`D-025`) (`P19-01`, `P19-02`, `P19-05`, `P19-07`).

### Fixed

- Upgraded `jsonwebtoken` from `9.3.1` to `10.4.0` (`aws_lc_rs` backend) to resolve `GHSA-h395-gr6q-cpjc` (`P19-03`).

## [0.13.0] - 2026-12-09

### Added

- `inkroom-loadtest` binary simulating multi-room `yrs` WebSocket clients with latency histograms, RSS sampling, and JSON/CSV outputs, plus nightly regression CI workflow (`P18-01`, `P18-06`).
- `docs/PERFORMANCE.md` with measured 30s, 60s allocator comparison (`mimalloc` vs `tikv-jemallocator`, `D-020`), `dhat-heap` profiling, and 1-hour soak benchmarks (`P18-04`, `P18-05`, `P18-07`).

### Changed

- Reduced allocations on the `RoomActor` broadcast and presence paths (`has_dirty_cursor`, `filter_into`, `WRITER_BATCH_LIMIT = 16`, outside-loop `record_frames_out`) and enabled `mimalloc` as the default global allocator (`P18-02`, `P18-03`, `P18-04`).

## [0.12.0] - 2026-12-09

### Added

- Migrations `0008_workspaces_audit.sql` and `0009_billing.sql` adding `workspaces`, `workspace_members`, `audit_log`, `billing_accounts`, and `webhook_events` with deny-all RLS and role revokes (`P17-01`).
- Workspace management endpoints (`POST /workspaces`, `GET /workspaces`, `GET /workspaces/{id}`, `PUT|DELETE /workspaces/{id}/members/{userId}`), board membership/plan inheritance, and `/workspaces` admin & audit UI (`P17-01`, `P17-05`).
- Append-only `audit_log` writes for workspace, member, board, version, and billing events, plus admin-only `GET /workspaces/{id}/audit-log` pagination (`P17-02`).
- Stripe test-mode billing (`POST /billing/checkout-session`, `POST /billing/portal-session`, `POST /webhooks/stripe`) with constant-time HMAC-SHA256 `Stripe-Signature` verification, 5-minute timestamp tolerance, and `webhook_events` idempotency (`P17-03`).
- Webhook-only plan transitions; downgrades preserve all boards and enforce read-only (`402 plan_limit_reached` / `viewer` role on WS) for over-limit boards (`P17-04`).

## [0.11.0] - 2026-12-09

### Added

- `inkroom-export` crate implementing the `Scene` model, `rstar` region culling, escaped SVG writer, `resvg` PNG rasterization, and `svg2pdf` PDF export (`P16-01`).
- Server-side export endpoint (`GET /api/v1/boards/{id}/export`) with plan entitlement checks, pixel-area caps, bounded `spawn_blocking` semaphore, and timeouts (`P16-02`).
- Export dialog in the web editor (`PNG`, `SVG`, `PDF`) and golden/parity/fuzz tests (`P16-03`, `P16-04`).

## [0.10.0] - 2026-12-09

### Added

- `rbush` client-side spatial index and viewport culling in `CanvasController` (`P15-02`).
- Offscreen static-layer bitmap cache with region invalidation and zoom-based level-of-detail rendering (`P15-03`, `P15-04`).
- Playwright canvas frame-rate benchmark for 20k-object boards (`P15-05`).

## [0.9.0] - 2026-12-09

### Added

- Migration `0007_board_versions.sql` and `inkroom-store` version metadata/object-store persistence (`P14-01`, `P14-02`).
- Automatic checkpoints, named versions, and non-destructive forward-edit `restore` in `RoomActor` with `pre_restore` checkpointing (`P14-03`, `P14-05`).
- Version history side panel with preview and restore flow in the web editor (`P14-04`).

## [0.8.0] - 2026-12-09

### Added

- Per-user collaborative undo/redo (`Y.UndoManager` scoped to `objects`, tracking `LOCAL_ORIGIN` only with `captureTimeout: 400`) grouping stroke commits and move/resize drags into single steps (`P13-01`).
- Undo/redo edge-case hardening: `stack-cleared` listener, `stopCapturing()` boundaries around text/sticky creation, double-click edit entry, and `finishTextEditing`, safe no-op undo after remote object deletion, and automatic redo stack clearing on new local edits (`P13-02`).
- Toolbar Undo/Redo buttons with disabled states, `Ctrl/Cmd+Z`, `Ctrl/Cmd+Shift+Z`, and `Ctrl/Cmd+Y` keyboard shortcuts, and view-only omission for viewers (`P13-03`).
- Unit tests (`canvas-controller.test.ts`, `board-editor-page.test.tsx`) and Playwright E2E Scenario 4 (`collaboration.spec.ts`) verifying per-user undo isolation and redo convergence (`P13-04`).

## [0.7.0] - 2026-12-08

### Added

- Per-board `y-indexeddb` offline persistence (`openBoardOfflinePersistence`) loading local state before opening the WebSocket, with bounded LRU cache cap (`20` boards / `50 MiB`) and automatic eviction of old boards (`P12-01`).
- Offline status banner (`You're offline. Changes are saved on this device and will sync when you reconnect.`), queueless state-vector resync on reconnect, and `Back online. Your changes are synced.` toast (`P12-02`).
- Revoked-while-offline persistent banner with `Download local copy` JSON snapshot export (`buildLocalBoardSnapshot` / `downloadLocalBoardSnapshot`) (`P12-03`).
- Throttled local `Y.Doc` size and object-count watch warning when a board exceeds its plan cap (`P12-04`).
- Unit tests (`offline-persistence.test.ts`, `board-editor-page.test.tsx`) and Playwright E2E Scenarios 3 & 3b (offline union + same-shape conflict convergence, and 1,000-object / ~950 KiB batch resync ≤ 500 ms localhost) (`P12-05`).

## [0.6.0] - 2026-12-08

### Added

- Live ACL enforcement via `RoomCommand::MemberChanged` and `RoomRegistry::member_changed` in `inkroom-realtime`, wired into `PUT /boards/{id}/members/{userId}`, `DELETE /boards/{id}/members/{userId}`, and `POST /share-links/redeem` in `inkroom-server`, plus role re-verification during WebSocket upgrade (`P11-01`).
- Live downgrade (`editor` → `viewer`) emitting `0x20 CONTROL role_changed` and dropping subsequent writes (`ws_viewer_writes_dropped_total` + `CONTROL read_only`), and immediate socket revocation closing with `4403` within 2 s (`P11-01`, `P11-03`, `S-19`).
- Sharing UI (`features/sharing`): `ShareDialog` (member list, role selector with optimistic rollback, confirmation dialog for member removal, one-time share-link creation with expiry and max-uses, and link revocation) and `/s/:token` `ShareRedeemPage` with React StrictMode-safe deduplication (`P11-02`).
- Live ACL and view-only editor UX in `BoardEditorPage` and `BoardController` (mutating gesture cancellation on downgrade, view-only toolbar switch, revoked access error banner/toast, and keyboard shortcut gating) (`P11-03`).
- Rust integration tests and Playwright E2E coverage for Scenarios 5–6 (viewer write blocking + server metric counting, live role downgrade, live `4403` revocation within 2 s, one-time token display, expiry, revocation, and max-uses enforcement) (`P11-04`).

## [0.5.0] - 2026-12-08

### Added

- Coalesced per-room presence (`RoomPresence`) in `inkroom-realtime` emitting 20 Hz `0x11 PRESENCE_BATCH` frames (`cursors`, `joins`, `leaves`, late-joiner snapshots, and `hash(userId) % 8` colors from `DESIGN_SYSTEM.md`) exclusively over the drop-oldest lossy queue without persistence (`P10-01`, `D-005`).
- Extended `0x11 PRESENCE_BATCH` cursor tuples with `u32 selectionHash` (`D-024`) to carry primary remote selection outlines and name tags in `docs/API_SPEC.md`, Rust, and TypeScript codecs.
- Client presence stack (`features/presence`, `BoardController`, `BoardRenderer`, `BoardEditorPage`) with ≤ 30 Hz throttled `0x10 PRESENCE_LOCAL` sending, smooth cursor interpolation (disabled under `prefers-reduced-motion`), 5 s idle fade-out, WCAG-contrasted cursor name pills hidden when > 12 peers unless hovered, remote selection outlines, header `AvatarStack` (`role="group"`), and `aria-live` join/leave announcements (`P10-02`, `P10-03`).
- Property, integration, unit, and Playwright E2E coverage verifying coalescing, lossy queue isolation from reliable `UPDATE` delivery, zero presence rows in Postgres/object storage, `< 100 ms` localhost cursor E2E latency, live-region announcements, and presence join/leave lifecycle (`P10-04`).

### Fixed

- Stripped stale `Content-Encoding` / `Transfer-Encoding` headers in `normalize_problem_responses` when rebuilding compressed `AppError` responses into uncompressed `application/problem+json`.

## [0.4.0] - 2026-12-08

### Added

- `BlobStore` wrapper over `object_store` (`LocalFileSystem` and `InMemory`) in `inkroom-store` with `boards/{id}/snapshots/{ts}.bin` key layout, `/readyz` blob store health probe, and `BoardUpdatesRepo` for loading, appending, and compacting `board_updates` (`P09-01`).
- Room state hydration (`RoomPersistence` / `ServerRoomPersistence`) reconstructing `yrs::Doc` from compacted V2 snapshot plus uncompacted V2 update tail on first join, with `room_first_join_seconds` latency metric (`P09-02`).
- Write-behind persistence buffer in `RoomActor` merging V1 updates into V2 storage (`1 s` / `64 KiB` triggers), exponential backoff retries on transient DB errors, `persist_flush_seconds` metric, and bounded-buffer `CONTROL read_only` protection (`P09-03`).
- Automatic snapshot compaction (> 500 tail rows or > 2 MiB tail bytes, and on idle eviction), updating `boards.snapshot_key`, `snapshot_update_id`, `object_count`, and `size_bytes`, with `snapshot_bytes` and `room_compactions_total` metrics (`P09-04`).
- Configurable idle room eviction (`ROOM_IDLE_SECS`) writing a final snapshot before freeing room memory (`rooms_active` returns to 0), plus graceful shutdown flushing all active rooms within `SHUTDOWN_TIMEOUT_SECS` (`P09-05`).
- Per-plan document byte cap enforced pre-apply and object-count cap enforced on load and post-apply (`D-018`, `S-20`), disconnecting offending connections with `CONTROL limit_reached` and `4413` and locking over-cap rooms read-only (`P09-06`).
- End-to-end persistence lifecycle integration tests covering graceful shutdown, `kill -9` abrupt restart with client re-merge, compaction, idle eviction returning `rooms_active` to `0`, and byte/object caps (`P09-07`).

## [0.3.0] - 2026-12-08

### Added

- Custom WebSocket sync provider (`lib/ws`) with binary protocol frame codec (`0x00..0x21`), single-use WS ticket fetching, Yjs `SYNC_STEP1`/`SYNC_STEP2`/`UPDATE` handshake, exponential backoff + jitter reconnects (fresh ticket per attempt), `online`/`offline` handling, and `CONTROL` / close-code handling.
- Batched local Yjs update transmission (25 ms via `Y.mergeUpdates`), `REMOTE_ORIGIN` transaction tagging preserving local `Y.UndoManager` isolation, `ConnectionStatusChip` (`Connected`, `Syncing`, `Reconnecting…`, `Offline`), and server role / view-only enforcement in `BoardEditorPage`.
- Ephemeral `LIVE_STROKE` streaming while drawing with the pen tool, remote live-stroke rendering, automatic replacement on commit, and per-frame object/stroke/time-budget caps in `BoardRenderer`.
- Two-browser Playwright E2E collaboration tests against live `inkroom-server` and PostgreSQL covering draw/move/delete convergence, concurrent shape edits, and mid-session server kill/reconnect resync.
- Local-only Yjs board document schema (`lib/crdt`) with fractional z-indexing, strict Zod hostile-object validation, `int16` delta-quantized stroke packing, quadratic mid-point smoothing, and shared conformance fixtures in `fixtures/`.
- DPR-aware Canvas2D renderer (`lib/render`) with `requestAnimationFrame` dirty-flag scheduling, `rbush` viewport culling, pan/zoom/pinch/Space-drag camera, dot grid, and theme-adaptive palette.
- Drawing and selection tools (`features/editor`): select, pen (`getCoalescedEvents()`), rectangle, ellipse, line, arrow, inline text, sticky note, hand pan, marquee/shift multi-select, move/resize handles, duplicate, z-order, style inspector, local `Y.UndoManager`, `?` shortcuts dialog, `aria-live` announcements, and prop-driven view-only mode.

## [0.2.0] - 2026-12-08

### Added

- Binary WebSocket protocol frame codec (`0x00..0x21`) in `inkroom-realtime` with strict bounds, zero-copy `Bytes` payload slicing, defensive Yjs V1 pre-validation (`yjs_guard`), `proptest` round-trip/fuzz tests, and `cargo-fuzz` targets (`decode_frame`, `decode_yjs_update`).
- Single-use `moka`-backed WebSocket ticket service (30 s TTL, 256-bit random, bound to user, board, role, and Origin) and `POST /api/v1/boards/{id}/ws-ticket`.
- Uncompressed `GET /ws/boards/{id}?ticket=...` WebSocket gateway enforcing strict `Origin` allowlist before upgrade (`403`), single-use ticket consumption (`4408`/`4403`), per-IP (`20`) and per-room (`50`) connection caps (`4429`), and binary-only frames (`1003`).
- Per-connection reader/writer tasks with bounded reliable (`256`) and drop-oldest lossy (`64`) queues, `biased` select priority, 20 s / 60 s ping/pong heartbeats, 5-strike malformed-frame disconnect (`1002`), and token-bucket `UPDATE` rate limiting (`200/s`, burst `400`).
- Room-per-actor registry (`get_or_spawn`, idle eviction, graceful shutdown `1012`) owning `yrs::Doc` (GC enabled), `SYNC_STEP1`/`SYNC_STEP2`/`UPDATE` sync, 20 Hz coalesced `PRESENCE_BATCH`, viewer write enforcement (`CONTROL read_only`), and Prometheus realtime metrics.

## [0.1.0] - 2026-12-08

### Added

- Design tokens (`tokens.css` dark and light themes), Tailwind CSS v4 theme mapping, self-hosted `Inter Variable` and `JetBrains Mono` fonts, and persistent theme toggle (`web/`).
- Accessible Radix UI primitives (`Button`, `Input`, `Dialog`, `Toast`, `Skeleton`, `EmptyState`, `Avatar`, `Badge`, `Tooltip`) with unit and `axe-core` tests.
- Clerk authentication integration (`@clerk/react`), protected routes, sign-in/sign-up pages, typed Zod-validated API client with fresh token injection, TanStack Query setup, and global error boundary.
- Centralized copy module (`lib/content/strings`), landing page, `/pricing` page reading `/api/v1/plans`, and `/privacy` page.
- Boards dashboard (`/boards`) with `All` / `Owned by me` / `Shared with me` tabs, create/rename/delete dialogs, undo delete toast, loading/empty/error states, and plan limit banner.
- Protected `/b/:id` board workspace placeholder route (UUID-validated), 404 page, dev/build Content-Security-Policy and security headers (`vite.config.ts` and `public/_headers`), and Playwright + `axe-core` accessibility smoke tests.
