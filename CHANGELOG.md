# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
