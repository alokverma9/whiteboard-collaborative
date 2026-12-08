# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
