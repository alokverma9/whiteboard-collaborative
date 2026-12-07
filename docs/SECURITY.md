# SECURITY (design + checklist)

Target: **OWASP ASVS Level 2** for the web/API surface, plus WebSocket- and CRDT-specific controls.
The public disclosure policy lives in the root `SECURITY.md` (created in P20); this file is the engineering spec.
Every phase ends with a **security gate**: the rows tagged with that phase must be verified (test or documented check).

## 1. Threat model (STRIDE summary)

| Threat | Example | Control |
|---|---|---|
| Spoofing | Stolen/forged JWT, WS hijack from another site | RS256 pinned, `iss`/`azp`/`exp`/`nbf` checks, JWKS rotation; single-use WS tickets; Origin allowlist |
| Tampering | Viewer sends doc updates; malformed CRDT update | Role checked per frame in room actor; strict decode, size caps, fuzzing |
| Repudiation | "Who deleted this?" | Audit log (Team), structured logs with request IDs |
| Information disclosure | IDOR on boards, token in logs, tables exposed via Supabase Data API | `authorize()` on every handler, 404-over-403, redaction, RLS deny-all, no tokens in URLs/logs |
| Denial of service | Slow-loris, huge updates, connection floods, export bombs, CRDT bloat | Timeouts, body/frame limits, per-IP/user rate limits, bounded queues, per-room caps, export semaphore + pixel cap |
| Elevation of privilege | Editor changes ACL, link role escalation | Action matrix in `core::can()` with property tests; link tokens hashed, role fixed at creation |

## 2. Checklist

| ID | Control | Phase |
|---|---|---|
| S-01 | Config from env only; `secrecy` wrappers; fail fast on missing/short secrets; no secrets in logs | P01 |
| S-02 | Security headers: `Content-Security-Policy` (strict, allows only self + Clerk + own API/WS), `Strict-Transport-Security`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`, `frame-ancestors 'none'`, `Cross-Origin-Opener-Policy` | P01 (API), P05 (web) |
| S-03 | CORS allowlist, no wildcard with credentials | P01 |
| S-04 | Request body limit, per-request timeout, connection/header read timeouts | P01 |
| S-05 | Errors never leak internals; panics caught by layer and mapped to `internal` | P01 |
| S-06 | SQL only via bind params; `cargo sqlx prepare` offline check in CI | P02 |
| S-07 | RLS enabled on all tables; revokes for `anon`/`authenticated`; least-privilege app role (prod) | P02, P21 |
| S-08 | JWT: algorithm allowlist (RS256 only, reject `none`/HS*), `kid` required, `iss`, `azp` ∈ allowlist, `exp`/`nbf` with ≤ 5 s leeway; JWKS cached with refetch cooldown | P03 |
| S-09 | Auth tests: expired, wrong issuer, wrong azp, tampered signature, alg confusion, missing kid, unknown kid | P03 |
| S-10 | Authorization: one `authorize()` entry; IDOR test per endpoint (user B cannot read/modify user A's resources); 404-over-403 | P04 |
| S-11 | Plan limits enforced server-side only; UI is advisory | P04 |
| S-12 | Share-link tokens: 256-bit random, stored as SHA-256, constant-time compare, expiry/max-uses/revoke, uniform failure response | P04 |
| S-13 | Input validation: lengths, enums, UUID parsing, `deny_unknown_fields`; unicode normalization for titles; no HTML rendering of user text | P04, P05 |
| S-14 | WS: ticket single-use + TTL + bound to Origin; Origin allowlist (blocks cross-site WS hijacking); text frames rejected | P06 |
| S-15 | WS limits: max frame, per-conn rate (token bucket), per-IP and per-room connection caps, strike counter, heartbeat timeouts | P06 |
| S-16 | Bounded memory everywhere (queues, caches, maps, buffers); proven by tests and soak | P06, P18 |
| S-17 | Client validates every remote CRDT object with zod before use; renderer never trusts sizes/counts | P07, P08 |
| S-18 | Fuzz targets: protocol frame decoder, Yjs update decode path, SVG writer inputs (`cargo-fuzz`, ≥ 10 min each before release) | P06, P16, P19 |
| S-19 | Viewer write attempts dropped and counted; role revocation closes sockets | P11 |
| S-20 | Object/doc caps enforced (D-018); offender disconnected | P09 |
| S-21 | Export: escape all text in SVG; no `<script>`, `<foreignObject>`, external `href`/`url()`; pixel-area cap; timeout; semaphore; bundled fonts only (no system font probing) | P16 |
| S-22 | Stripe webhook: signature + timestamp tolerance, idempotency table, no trust in client-side plan claims | P17 |
| S-23 | Audit log for admin/ACL/version actions; no PII or tokens | P17 |
| S-24 | Dependency hygiene: `cargo deny` (advisories, licenses, bans), `cargo audit`, `pnpm audit`/OSV, Dependabot, lockfiles committed | P00 onward |
| S-25 | Secret scanning: `gitleaks` pre-commit + CI + full-history scan before first public push and at P19 | P00, P19 |
| S-26 | CI hardening: workflow `permissions: read-all` default, actions pinned by SHA, no secrets exposed to fork PRs, CodeQL enabled | P00, P19 |
| S-27 | Account deletion + data export path; data minimization (no email stored) | P19 |
| S-28 | Container: multi-stage, non-root user, read-only FS where possible, no shell in runtime image, pinned base digests | P20 |
| S-29 | TLS everywhere in prod (Cloudflare proxy + origin cert), HSTS, DB `sslmode=require` | P21 |
| S-30 | Logging: structured, redacted (`authorization`, `ticket`, `token`, `cookie`), no doc contents | P01 onward |
| S-31 | DAST: OWASP ZAP baseline scan against local stack; manual WS abuse tests | P19 |
| S-32 | Backups: Supabase backups verified + restore drill documented | P21 |

## 3. Secrets handling

- `.env` is local and gitignored; `.env.example` has placeholders only. Prod secrets live in the host's secret store / GitHub Actions
  environment secrets. Rotation procedure documented in DEPLOYMENT.md.
- Server needs only: DB URL, Clerk JWKS URL + issuer + authorized parties, Stripe secret + webhook secret, R2 keys. **No Clerk secret key
  at runtime** (D-010).
- If a secret is ever committed: rotate first, then purge history; do not rely on deletion alone.

## 4. Security gate (every phase)

1. Tag-matched rows above verified; new endpoints have authz + validation tests.
2. `cargo deny check`, `cargo audit`, `pnpm audit --prod` show no unresolved high/critical.
3. `gitleaks` clean on staged and history.
4. No new `unsafe`, `unwrap`, `dangerouslySetInnerHTML`, wildcard CORS.
5. Findings logged in `TRACK.md`; accepted risks recorded in `DECISIONS.md` with an owner and revisit date.
