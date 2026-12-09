# API_SPEC

Base path `/api/v1`. JSON (`application/json`), UTF-8, camelCase fields. Time = RFC 3339 UTC. IDs = UUID strings.
**Auth:** `Authorization: Bearer <Clerk session JWT>` on every route except those marked *public*.
**Errors:** RFC 9457 `application/problem+json`:
`{ "type": "https://inkroom.dev/errors/<code>", "title": "...", "status": 403, "code": "forbidden", "detail": "...", "requestId": "..." }`
Never include stack traces, SQL, or internal IDs of other users. Unknown JSON fields are rejected (`deny_unknown_fields`).
**Pagination:** cursor-based `?limit=1..100&cursor=<opaque>` → `{ items: [], nextCursor: string|null }`.
**Rate limits:** per-IP (public routes) and per-user (authenticated) via `governor`; `429` with `Retry-After`.

## Error codes
`unauthenticated 401` · `forbidden 403` · `not_found 404` (also returned instead of 403 when the caller must not learn a board exists) ·
`validation_failed 422` · `conflict 409` · `plan_limit_reached 402` · `payload_too_large 413` · `rate_limited 429` · `busy 503` · `internal 500`.

## Operational (public, no auth)
| Method | Path | Notes |
|---|---|---|
| GET | `/healthz` | liveness: `200 {"status":"ok"}` |
| GET | `/readyz` | readiness: checks DB (and blob store); `503` if not ready |
| GET | `/api/v1/plans` | static plan limits (drives pricing page) |
| GET | `:9090/metrics` | **separate internal port**, Prometheus text format, never exposed publicly |

## Identity
| Method | Path | Request | Response |
|---|---|---|---|
| GET | `/me` | — | `{ id, displayName, avatarUrl, plan, boardCount, limits }` |
| DELETE | `/me` | — | `204`; soft-deletes user, scrubs PII (`displayName`/`avatarUrl`), soft-deletes owned boards, removes memberships, closes live owned rooms (`4404`) |

## Boards
| Method | Path | Request | Response / Notes |
|---|---|---|---|
| GET | `/boards?scope=owned\|shared\|all&limit&cursor` | — | `{ items: [Board], nextCursor }` |
| POST | `/boards` | `{ title }` | `201 Board`; `402 plan_limit_reached` when over board limit |
| GET | `/boards/{id}` | — | `Board` incl. `myRole` |
| PATCH | `/boards/{id}` | `{ title?, visibility? }` | owner/admin only |
| DELETE | `/boards/{id}` | — | `204`, soft delete, closes live room with `4404` |

`Board = { id, title, visibility, ownerId, workspaceId, myRole, objectCount, updatedAt, createdAt }`

## Members and sharing
| Method | Path | Request | Notes |
|---|---|---|---|
| GET | `/boards/{id}/members` | — | `[ { userId, displayName, avatarUrl, role } ]` |
| PUT | `/boards/{id}/members/{userId}` | `{ role: "editor"\|"viewer" }` | `200 { userId, displayName, avatarUrl, role }`; owner/admin; `402` if collaborator limit hit |
| DELETE | `/boards/{id}/members/{userId}` | — | `204`; owner/admin or self-leave; live connection closed `4403` |
| POST | `/boards/{id}/share-links` | `{ role, expiresInSeconds?, maxUses? }` | `201 { id, token, url }` (`{origin}/s/{token}`) — **token shown once** |
| GET | `/boards/{id}/share-links` | — | no tokens, metadata only |
| DELETE | `/boards/{id}/share-links/{linkId}` | — | `204`, revoke |
| POST | `/share-links/redeem` | `{ token }` | `200 Board` (with `myRole`); `402` if collaborator limit hit; `404` for invalid/expired/revoked/exhausted (same response, no oracle); `429` per-user rate limit |

## Realtime
| Method | Path | Notes |
|---|---|---|
| POST | `/boards/{id}/ws-ticket` | → `{ ticket, expiresAt, wsUrl }`. Requires ≥ viewer. Ticket: 256-bit random, 30 s TTL, single use, bound to user + board + role + allowed Origin. |
| GET (upgrade) | `/ws/boards/{id}?ticket=…` | Origin must be in allowlist, else `403` before upgrade. |

### WebSocket protocol (binary frames only; text frames → close `1003`)
Frame = `[type: u8][payload…]`. Max frame 1 MiB. Fixed-width numbers and `f32` values are big-endian (network byte order); `varuint` uses canonical unsigned LEB128 (up to 64 bits).

| Type | Name | Dir | Payload |
|---|---|---|---|
| `0x00` | SYNC_STEP1 | both | Yjs state vector V1 (`y-protocols`, non-empty) |
| `0x01` | SYNC_STEP2 | both | Yjs update V1 (diff for the sender's state vector) |
| `0x02` | UPDATE | both | Yjs update V1. Server drops it and sends CONTROL `read_only` if sender is a viewer |
| `0x10` | PRESENCE_LOCAL | c→s | `varuint clientSeq, f32 x, f32 y, u8 tool, u32 selectionHash` (≤ 30 Hz, server clamps to 20 Hz; finite floats) |
| `0x11` | PRESENCE_BATCH | s→c | `varuint cursorCount, cursors × (u32 connId, f32 x, f32 y, u8 tool, u32 selectionHash), varuint joinCount, joins × (u32 connId, [u8;16] userId, varstr name, varstr color), varuint leaveCount, leaves × u32 connId` |
| `0x12` | LIVE_STROKE | both | `u32 strokeId, u8 flags(0x01 start / 0x02 end), varuint pointCount, points × (i16 dx, i16 dy), u8 hasStyle (0\|1)` + optional `(f32 originX, f32 originY, f32 width, varstr color)`; lossy |
| `0x20` | CONTROL | s→c | small JSON: `{ "code": "read_only"\|"limit_reached"\|"role_changed"\|"version_restored"\|"server_restarting", "detail": "..." }` |
| `0x21` | CONTROL_ACK | c→s | reserved (≤ 256 bytes) |

Close codes: `1000` normal · `1001` going away · `1012` service restart · `1013` try again (backpressure) ·
`4401` unauthorized · `4403` forbidden / role revoked · `4404` board not found or deleted · `4408` ticket expired/used ·
`4413` frame or document too large · `4429` rate limited / too many connections.

Limits (configurable): 200 UPDATE frames/s per connection (burst 400), 50 connections per room, 20 per IP, strike counter
closes the connection after 5 malformed frames.

## Versions (Team plan; P14)
| Method | Path | Request | Response |
|---|---|---|---|
| GET | `/boards/{id}/versions` | — | `[ { id, kind, label, createdAt, createdBy, objectCount } ]` |
| POST | `/boards/{id}/versions` | `{ label }` | `201 Version` (editor+) |
| GET | `/boards/{id}/versions/{versionId}/snapshot` | — | binary Yjs update V1 for read-only preview |
| POST | `/boards/{id}/versions/{versionId}/restore` | — | `202`; creates `pre_restore` checkpoint, applies forward edit; owner/admin |

## Export (P16)
`POST /boards/{id}/exports`
```json
{ "format": "svg|png|pdf", "scope": "all|bounds", "bounds": {"x":0,"y":0,"w":1200,"h":800},
  "scale": 1, "background": "transparent|white|dark", "versionId": null }
```
Response: streamed file with `Content-Type` of the format and `Content-Disposition: attachment`.
`422` if pixel area > 40 MP (after scale) · `403 plan_limit_reached` for PDF on Free · `503 busy` + `Retry-After` when the export
semaphore is full · hard timeout 30 s.

## Workspaces (Team; P17)
`POST /workspaces` · `GET /workspaces` · `GET /workspaces/{id}` · `PUT|DELETE /workspaces/{id}/members/{userId}` ·
`GET /workspaces/{id}/audit-log?limit&cursor` (admin). Boards created with `workspaceId` inherit workspace membership as `editor`.

## Billing (P17, Stripe test mode)
| Method | Path | Notes |
|---|---|---|
| POST | `/billing/checkout-session` | `{ plan: "pro"\|"team", subject: {type, id} }` → `{ url }` |
| POST | `/billing/portal-session` | → `{ url }` |
| POST | `/webhooks/stripe` | *public*; verifies `Stripe-Signature` (HMAC-SHA256, 5-min tolerance), idempotent via `webhook_events` |
| POST | `/webhooks/clerk` | *public*; verifies `svix-id`/`svix-timestamp`/`svix-signature` (HMAC-SHA256, 5-min tolerance), idempotent via `webhook_events`; handles `user.deleted` |

## Required HTTP behavior
CORS: explicit origin allowlist, no wildcard with credentials. Request body limit 64 KiB (JSON routes). Request timeout 15 s.
Security headers on every response (see SECURITY.md). `X-Request-Id` accepted/generated and echoed.
