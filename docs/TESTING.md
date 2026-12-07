# TESTING

## Strategy (test pyramid)

| Level | Tools | What |
|---|---|---|
| Unit (Rust) | `cargo nextest`, `proptest`, `insta` | `can()` matrix, plan limits, protocol codec, geometry, SVG writer, stroke smoothing |
| Unit (TS) | Vitest | geometry, camera math, schema validation, stroke smoothing (same vectors as Rust), content strings |
| Integration (Rust) | `sqlx::test` against Docker Postgres, `wiremock` for Clerk JWKS/Stripe | repos, HTTP routes end-to-end via `tower::ServiceExt`, ticket flow, room actor with fake connections |
| Realtime | Rust test clients over real WS (`tokio-tungstenite`) | convergence of N clients, backpressure, viewer rejection, reconnect resync, eviction |
| Contract | `fixtures/` shared by Rust + TS | CRDT schema and encoded updates decode identically in both languages |
| E2E | Playwright with multiple browser contexts | two-user draw/sync, presence, offline merge, undo isolation, export download |
| Fuzz | `cargo-fuzz` | frame decoder, Yjs update decoding path, SVG writer |
| Performance | `criterion`, `inkroom-loadtest`, `dhat` | latency histograms, memory, soak |
| Security | see SECURITY.md | auth negative tests, IDOR, ZAP baseline |

## Rules

- Tests are written **with** the code in the same commit. Bugs get a regression test first.
- No sleeps for synchronization: use channels/`tokio::time::pause()`/Playwright auto-wait.
- Deterministic: seeded RNG for proptest/fuzz corpora; no network access except local Docker services and mocks.
- Auth in tests = real RS256 JWTs signed by a test key served by a mock JWKS (D-011).
- Property tests required for: ACL matrix, plan limit resolution, CRDT convergence (shuffled update order → same state), presence coalescing.

## Coverage and quality gates

| Gate | Threshold |
|---|---|
| Rust line coverage (`cargo llvm-cov`) core/realtime/store | ≥ 75% (core ≥ 90%) |
| Web unit coverage (lib/crdt, lib/geometry, lib/render) | ≥ 80% |
| Clippy | `-D warnings` (pedantic subset from P01) |
| ESLint / tsc | zero errors, zero warnings |
| Flaky tests | quarantine within 24 h, fix before phase gate |

## Multi-user E2E scenarios (Playwright)

1. A draws a stroke → B sees it within 200 ms (localhost).
2. A and B move the same shape → both converge to the same position.
3. A goes offline, edits; B edits; A reconnects → union of edits, no loss.
4. A presses undo → only A's last change reverts.
5. Viewer cannot modify (UI disabled and forged frames are ignored).
6. Revoked member is disconnected within 2 s.
7. Restore version → all clients converge, pre-restore checkpoint exists.
8. Export SVG/PNG/PDF downloads open and match object count.

## Load and soak (P18)

`inkroom-loadtest --rooms 50 --clients-per-room 10 --duration 3600s --draw-rate 5/s --cursor-rate 20/s`
records HDR histograms for broadcast latency, cursor latency, resync time; samples RSS every 10 s. Output committed as
`docs/PERFORMANCE.md` (numbers only from real runs, with machine specs).

## CI matrix

`rust` (fmt, clippy, nextest, deny, audit, llvm-cov) · `web` (lint, typecheck, vitest, build) · `e2e` (Playwright, on PR label + nightly) ·
`security` (gitleaks, CodeQL, OSV) · Postgres service container `postgres:17-alpine`.
