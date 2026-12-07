# PRD — Inkroom (working name)

> Real-time collaborative whiteboard with a Rust backend. Status: v1 spec. Owner: Av.
> "Inkroom" is a working name; renaming is a single find-and-replace (see DECISIONS D-001).

## 1. Goal

Build a Miro-like whiteboard that stays **fast for every user in a room** and **predictable in memory**,
with offline editing, per-user undo, version history, and exports. The project doubles as a public
portfolio piece for Rust distributed/real-time systems work, so engineering quality, tests and docs are
first-class deliverables, not extras.

## 2. Problem

Existing whiteboards get slow on large boards, lose edits on flaky networks, and make
permissions/version history a paid afterthought. Teams want: instant local feedback, no lost work,
clear access control, and the ability to self-host.

## 3. Target users

| Segment | Core need |
|---|---|
| Software teams | Architecture sketches, retros, planning, quick diagrams |
| Educators | Live classroom boards, read-only student view, export after class |
| Agencies | Client workshops, access control, shareable links |
| Remote teams | Reliable sync on bad connections, presence, history |

## 4. Features

### Must-have (v1)
| ID | Feature | Phase |
|---|---|---|
| F-01 | Sign-in with Clerk; board dashboard (create, rename, delete, list) | P03–P05 |
| F-02 | Canvas: pan/zoom, pen, rectangle, ellipse, line/arrow, text, sticky note | P07 |
| F-03 | Select, multi-select, move, resize, delete, duplicate, z-order | P07 |
| F-04 | Real-time sync over WebSockets, binary protocol | P06, P08 |
| F-05 | CRDT conflict resolution (Yjs client, `yrs` server) | P06–P08 |
| F-06 | Persistence, lazy room load, idle eviction, compaction | P09 |
| F-07 | Presence: live cursors, names, colors, who's online | P10 |
| F-08 | Room ACL: owner / editor / viewer, share links, enforced server-side | P04, P11 |
| F-09 | Offline editing with automatic merge on reconnect | P12 |
| F-10 | Per-user undo/redo (never undoes someone else's work) | P13 |
| F-11 | Version history: auto checkpoints, named versions, preview, restore | P14 |
| F-12 | Large canvas: viewport culling, spatial index, smooth at 20k objects | P15 |
| F-13 | Export to SVG, PNG, PDF (server-side Rust) | P16 |
| F-14 | Plans: Free / Pro / Team / Enterprise limits enforced server-side | P04, P17 |
| F-15 | Workspaces, admin roles, audit log (Team) | P17 |
| F-16 | Self-host package for Enterprise (Docker Compose) | P20 |

### Nice-to-have (only after v1 ships)
Image upload, comments, templates, frames/sections, connector binding to shapes, pressure-sensitive
strokes, touch/pen gestures polish, keyboard-shortcut cheat sheet, board thumbnails.

## 5. Plans and limits (single source of truth: `crates/inkroom-core/src/plans.rs`)

| | Free | Pro | Team | Enterprise (self-host) |
|---|---|---|---|---|
| Boards | 3 | Unlimited | Unlimited | Unlimited |
| Collaborators per board (incl. owner) | 3 | 25 | 50 | Configurable |
| Objects per board | 2,000 | 20,000 | 50,000 | Configurable |
| Export | PNG, SVG | PNG, SVG, PDF | PNG, SVG, PDF | PNG, SVG, PDF |
| Version history | — | — | 30 days + named versions | Configurable |
| Workspaces, admin, audit log | — | — | Yes | Yes |

Prices shown in the UI are **demo prices** (Stripe test mode only). Numbers above are defaults and can be
tuned in one file.

## 6. Success criteria

**Functional:** every must-have feature passes its phase acceptance tests and a two-browser E2E
collaboration test.

**Performance targets** (measured by `inkroom-loadtest` in P18, results published in `docs/PERFORMANCE.md`):

| Metric | Target |
|---|---|
| Server time from frame received to enqueued for all peers | p99 ≤ 5 ms (20 clients/room, 500 connections, 2 vCPU) |
| Cursor end-to-end latency (localhost/LAN) | p95 ≤ 50 ms |
| Reconnect resync of a 1 MiB document | ≤ 500 ms |
| Memory per idle connection (server buffers) | ≤ 64 KiB |
| RSS at 500 connections / 50 rooms | ≤ 400 MiB, growth < 5% over a 1 h soak |
| Idle room eviction | Within 5 min of last disconnect (configurable) |
| Client frame rate, 20k objects, pan/zoom | ≥ 55 fps on a mid-range laptop |

**Quality gates:** CI green (fmt, clippy `-D warnings`, tests, audit, gitleaks); Rust line coverage ≥ 75%
on core/realtime/store crates; zero known high/critical vulnerabilities at release (SECURITY.md).

**Portfolio:** public repo with readable history, README with architecture diagram and measured numbers,
reproducible local setup in ≤ 10 minutes.

## 7. Out of scope (v1)

Native mobile apps, video/voice chat, AI features, multi-region replication, OT-based sync,
SAML/SSO (documented only for Enterprise), end-to-end encryption, live-mode Stripe billing, real customer
data, fake testimonials or fake usage numbers in the public repo.

## 8. Assumptions and risks

| Risk | Mitigation |
|---|---|
| CRDT memory growth (tombstones) | GC on, compaction, per-plan caps, checkpoints instead of in-doc snapshots |
| Schema drift between TS and Rust | `fixtures/` conformance tests in both languages |
| Free hosting limits (Supabase pauses, free-tier DB size) | Snapshots live in object storage; keep-alive plan in DEPLOYMENT.md |
| Scope creep | Phase gates; nice-to-haves blocked until P21 |
