# SECURITY_REVIEW (Phase 19 Audit)

Audit date: 2026-12-10  
Target standard: **OWASP ASVS Level 2** + WebSocket & CRDT controls (`docs/SECURITY.md`)

---

## 1. S-01..S-32 Verification Matrix

| ID | Control | Status | Proof (Files, Symbols, Tests, Config) |
|---|---|---|---|
| S-01 | Config from env only; `secrecy` wrappers; fail fast on missing/short secrets; no secrets in logs | **Verified** | `crates/inkroom-server/src/config.rs` (`Config::from_env`, `Config::from_env_with`, `SecretString` on `database_url`, `s3_secret_access_key`, `stripe_secret_key`, `stripe_webhook_secret`, `clerk_webhook_secret`, `MIN_SECRET_LEN = 16`); tests `valid_config_loads_and_redacts_secrets_in_debug`, `missing_database_url_fails_fast`, `short_secret_fails_fast`. |
| S-02 | Security headers (`CSP`, `HSTS`, `X-Content-Type-Options`, `Referrer-Policy`, `Permissions-Policy`, `frame-ancestors 'none'`, `COOP`) | **Verified** | API: `crates/inkroom-server/src/http.rs` (`build_router_with_pool_and_extra`, `SetResponseHeaderLayer::overriding`); Web: `web/public/_headers`; tests `healthz_readyz_and_plans_endpoints_work_with_security_headers`, `assert_security_headers` in `crates/inkroom-server/tests/foundation.rs`. |
| S-03 | CORS allowlist, no wildcard with credentials | **Verified** | `crates/inkroom-server/src/config.rs` (`parse_allowed_origins`, `validate_origin` rejects `*`); `crates/inkroom-server/src/http.rs` (`build_cors_layer`, `AllowOrigin::list` + `.allow_credentials(true)`); tests `wildcard_cors_origin_is_rejected`, `cors_allows_configured_origin_and_denies_unknown_origin`. |
| S-04 | Request body limit, per-request timeout, connection/header read timeouts | **Verified** | `crates/inkroom-server/src/config.rs` (`DEFAULT_REQUEST_TIMEOUT_SECS = 15`, `DEFAULT_HEADER_READ_TIMEOUT_SECS = 10`, `DEFAULT_MAX_BODY_BYTES = 65536`); `crates/inkroom-server/src/http.rs` (`TimeoutLayer`, `RequestBodyLimitLayer`, `DefaultBodyLimit::max`); `crates/inkroom-server/src/server.rs` (`.http1().header_read_timeout`); tests `panic_and_timeout_are_mapped_to_rfc9457_problem_json`, `body_limit_returns_413_problem_json`, `header_read_timeout_closes_incomplete_http_headers`. |
| S-05 | Errors never leak internals; panics caught by layer and mapped to `internal` | **Verified** | `crates/inkroom-server/src/error.rs` (`AppError::Internal`, `ProblemDetails`, `handle_panic`, `normalize_problem_responses`); `crates/inkroom-server/src/http.rs` (`CatchPanicLayer::custom(handle_panic)`); tests `internal_error_never_leaks_source_detail_to_client`, `panic_handler_returns_problem_json_without_panic_payload`. |
| S-06 | SQL only via bind params; `cargo sqlx prepare` offline check in CI | **Verified** | `crates/inkroom-store/src/repos/*.rs` (parameterized `sqlx::query!` / `sqlx::query_as!` / `.bind(...)`); `.sqlx/query-*.json` offline metadata committed; `.github/workflows/ci.yml` (`cargo sqlx prepare --check --workspace -- --all-targets`). |
| S-07 | RLS enabled on all tables; revokes for `anon`/`authenticated`; least-privilege app role (prod) | **Verified** (migrations) / **Deferred P21** (prod role) | `migrations/0005_rls.sql`, `0006_share_links.sql`, `0007_board_versions.sql`, `0008_workspaces_audit.sql`, `0009_billing.sql`; test `rls_is_enabled_with_deny_all_on_every_application_table` in `crates/inkroom-store/tests/store_integration.rs`. Prod `inkroom_app` role setup in `docs/DEPLOYMENT.md` §3 (P21). |
| S-08 | JWT: RS256 only, `kid` required, `iss`, `azp` allowlist, `exp`/`nbf` ≤ 5s leeway; JWKS cached with refetch cooldown | **Verified** | `crates/inkroom-server/src/auth/jwt.rs` (`JwtValidator::verify`, `MAX_CLOCK_LEEWAY_SECS = 5`, `Algorithm::RS256`, `kid` required, `azp` fail-closed allowlist); `crates/inkroom-server/src/auth/jwks.rs` (`JwksClient`, `DEFAULT_REFETCH_COOLDOWN = 30s`, bounded `moka` cache `max_keys = 128`). Upgraded `jsonwebtoken` to `10.4.0` (`aws_lc_rs`) in P19 to remediate `GHSA-h395-gr6q-cpjc`. |
| S-09 | Auth tests: expired, wrong issuer, wrong azp, tampered signature, alg confusion, missing kid, unknown kid | **Verified** | `crates/inkroom-server/tests/auth.rs` (`jwt_negative_matrix_rejects_forged_expired_and_confused_tokens`, `jwks_rotation_and_outage_handling`, `me_requires_bearer_token_and_returns_rfc9457_errors`). |
| S-10 | Authorization: one `authorize()` entry; IDOR test per endpoint; 404-over-403 | **Verified** | `crates/inkroom-server/src/authz.rs` (`authorize`); `crates/inkroom-core/src/board.rs` (`can`); `crates/inkroom-core/tests/acl_and_plans_props.rs`; `crates/inkroom-server/tests/boards_api.rs` (`idor_404_over_403_and_role_forbidden_on_every_endpoint`), `exports_api.rs`, `versions_api.rs`, `workspaces_billing_api.rs`. |
| S-11 | Plan limits enforced server-side only; UI is advisory | **Verified** | `crates/inkroom-core/src/plans.rs` (`PlanLimits`); enforced in `BoardRepo::create_enforcing_limit`, `MemberRepo::upsert_within_limit`, `exports.rs`, `realtime/room.rs`; tests in `boards_api.rs`, `exports_api.rs`. |
| S-12 | Share-link tokens: 256-bit random, SHA-256 stored, constant-time compare, expiry/max-uses/revoke, uniform failure | **Verified** | `crates/inkroom-server/src/share_links.rs` (`create_share_link`, `sha256_token`, `redeem_share_link`, `check_redeem_rate_limit`); `crates/inkroom-store/src/repos/share_links.rs` (`ShareLinkRepo::redeem`, `subtle::ConstantTimeEq::ct_eq`); test `share_links_hashing_uniform_failures_and_redeem_rate_limit`. |
| S-13 | Input validation: lengths, enums, UUID parsing, `deny_unknown_fields`; unicode normalization; no HTML rendering of user text | **Verified** | `crates/inkroom-server/src/validation.rs` (`ValidatedJson`, `parse_id`); `#[serde(deny_unknown_fields)]` on request DTOs; `normalize_board_title`, `normalize_version_label`; zero `dangerouslySetInnerHTML` in `web/src/`; tests `validation_rejects_unknown_fields_bad_lengths_and_invalid_ids`, `title_normalization_is_idempotent_and_enforces_bounds`. |
| S-14 | WS: ticket single-use + TTL + bound to Origin; Origin allowlist; text frames rejected | **Verified** | `crates/inkroom-server/src/ws_tickets.rs` (`DEFAULT_WS_TICKET_TTL = 30s`); `crates/inkroom-server/src/ws_gateway.rs` (`validate_required_origin`); `crates/inkroom-realtime/src/connection.rs` (`WsMessage::Text` rejected `1003`); tests in `ws_tickets.rs`, `realtime_ws.rs`, `room_and_connection.rs`. |
| S-15 | WS limits: max frame, per-conn rate (token bucket), per-IP/room caps, strike counter, heartbeat timeouts | **Verified** | `IpConnectionTracker` (`ws_gateway.rs`), `RoomConfig` (`room.rs`); tests `token_bucket_rate_limit_closes_with_4429`, `strike_counter_closes_connection_after_5_malformed_frames`, `heartbeat_pings_every_20s_and_closes_after_60s_without_pong`, `idle_room_evicts_after_timeout_and_enforces_room_cap`. |
| S-16 | Bounded memory everywhere (queues, caches, maps, buffers); proven by tests and soak | **Verified** | `RoomConfig` (`max_active_rooms = 10_000`, `reliable_queue_cap = 256`, `lossy_queue_cap = 64`, `max_pending_persist_bytes = 8 MiB`), `WsTicketService` (`100_000`), `IpConnectionTracker` (`100_000`), `JwksConfig` (`128`), `RedeemRateLimiter` (`10_000`); soak results in `docs/PERFORMANCE.md`. |
| S-17 | Client validates every remote CRDT object with zod before use; renderer never trusts sizes/counts | **Verified** | `web/src/lib/crdt/schema.ts` (`BoardObjectSchema`, `BoardMetaSchema`, `SafeObjectIdSchema`); `web/src/lib/crdt/doc.ts`; tests `web/src/lib/crdt/crdt.test.ts`, `web/src/lib/render/renderer.test.ts`. |
| S-18 | Fuzz targets: protocol frame decoder, Yjs update decode path, SVG writer inputs (`cargo-fuzz`, ≥ 10 min each before release) | **Verified** | Targets: `crates/inkroom-realtime/fuzz/fuzz_targets/{decode_frame,decode_yjs_update}.rs`, `crates/inkroom-export/fuzz/fuzz_targets/svg_writer.rs`. All 3 ran ≥ 600s (`cargo +nightly fuzz run`) with 0 crashes (see §2). |
| S-19 | Viewer write attempts dropped and counted; role revocation closes sockets | **Verified** | `crates/inkroom-realtime/src/room.rs` (`RoomActor`); tests `viewer_update_is_dropped_and_receives_control_read_only`, `member_changed_downgrades_editor_to_viewer_and_revokes_with_4403`, `forged_viewer_write_is_ignored_and_receives_read_only`, `live_membership_downgrade_and_revocation_propagate_to_connected_ws`. |
| S-20 | Object/doc caps enforced (D-018); offender disconnected | **Verified** | `crates/inkroom-realtime/src/room.rs`; tests `pre_apply_byte_cap_rejects_and_disconnects_offender_4413`, `post_apply_object_cap_disconnects_offender_and_locks_room_read_only`. |
| S-21 | Export: escape all text in SVG; no `<script>`, `<foreignObject>`, external `href`/`url()`; pixel-area cap; timeout; semaphore; bundled fonts only | **Verified** | `crates/inkroom-export/src/svg.rs` (`escape_xml_text`), `render.rs` (`MAX_EXPORT_PIXELS = 40_000_000`, `BUNDLED_NOTO_SANS`), `crates/inkroom-server/src/exports.rs` (`EXPORT_TIMEOUT = 30s`, `export_semaphore`); tests in `export_tests.rs`, `exports_api.rs`. |
| S-22 | Stripe webhook: signature + timestamp tolerance, idempotency table, no trust in client-side plan claims | **Verified** | `crates/inkroom-server/src/billing.rs` (`handle_stripe_webhook`, `verify_stripe_signature`), `migrations/0009_billing.sql` (`webhook_events`), `BillingRepo::record_webhook_event_if_new`; test `stripe_checkout_webhooks_replay_and_downgrade_readonly`. |
| S-23 | Audit log for admin/ACL/version actions; no PII or tokens | **Verified** | `migrations/0008_workspaces_audit.sql` (`audit_log`), `crates/inkroom-store/src/repos/audit_log.rs`, `workspaces.rs`, `billing.rs`; test `workspace_acl_board_inheritance_and_audit_log`. |
| S-24 | Dependency hygiene: `cargo deny`, `cargo audit`, `pnpm audit`/OSV, Dependabot, lockfiles committed | **Verified** | `deny.toml`, `.github/dependabot.yml`, `osv-scanner.toml`, `Cargo.lock`, `web/pnpm-lock.yaml`, `.github/workflows/ci.yml`, `.github/workflows/security.yml`. `cargo deny check`, `cargo audit`, `pnpm --dir web audit --prod`, and OSV-Scanner all pass with 0 unresolved CVEs. |
| S-25 | Secret scanning: `gitleaks` pre-commit + CI + full-history scan before first public push and at P19 | **Verified** | `.github/workflows/ci.yml` (`gitleaks/gitleaks-action`, `fetch-depth: 0`), `.gitleaks.toml` (allowlists synthetic Playwright test key in `web/playwright.config.ts:24`). Full-history `gitleaks detect --source . --verbose` scanned 136 commits with 0 leaks. `git log --all` confirmed 0 local-only files in history. |
| S-26 | CI hardening: workflow `permissions: read-all` default, actions pinned by SHA, no secrets exposed to fork PRs, CodeQL enabled | **Verified** | `.github/workflows/{ci,nightly-loadtest,security}.yml` use `permissions: {}` default, least-privilege job permissions, SHA-pinned actions, and CodeQL (`rust`, `javascript-typescript`). |
| S-27 | Account deletion + data export path; data minimization (no email stored) | **Verified** | `migrations/0001_users.sql` (no email column), `crates/inkroom-server/src/account.rs` (`delete_me` on `DELETE /api/v1/me`, `handle_clerk_webhook` on `POST /api/v1/webhooks/clerk` with Svix HMAC-SHA256 + 5-min tolerance + idempotency), `crates/inkroom-store/src/repos/users.rs` (`UserRepo::soft_delete_account` scrubs `display_name`/`avatar_url`, soft-deletes owned boards, removes memberships); tests in `crates/inkroom-server/tests/account.rs`. |
| S-28 | Container: multi-stage, non-root user, read-only FS where possible, no shell in runtime image, pinned base digests | **Deferred P20** | Scheduled for P20 (`P20-03`). |
| S-29 | TLS everywhere in prod (Cloudflare proxy + origin cert), HSTS, DB `sslmode=require` | **Deferred P21** | Documented in `docs/DEPLOYMENT.md` §§2–3; HSTS header already emitted by `http.rs` and `web/public/_headers`. |
| S-30 | Logging: structured, redacted (`authorization`, `ticket`, `token`, `cookie`), no doc contents | **Verified** | `crates/inkroom-server/src/telemetry.rs` (`redact_uri`, `sensitive_header_list`), `http.rs` (`SetSensitiveRequestHeadersLayer`, `SetSensitiveResponseHeadersLayer`); tests `redact_uri_masks_ticket_token_auth_and_cookie_query_params`, `tracing_logs_redact_authorization_cookie_ticket_and_token`. |
| S-31 | DAST: OWASP ZAP baseline scan against local stack; manual WS abuse tests | **Verified** | Automated WS abuse suite in `crates/inkroom-server/tests/realtime_ws.rs` & `crates/inkroom-realtime/tests/room_and_connection.rs`; OWASP ZAP baseline (`ghcr.io/zaproxy/zaproxy:stable`) passed with `67 PASS`, `0 FAIL`, `1 WARN-NEW` (see §3). |
| S-32 | Backups: Supabase backups verified + restore drill documented | **Deferred P21** | Scheduled for P21 (`docs/DEPLOYMENT.md` §3). |

---

## 2. Fuzzing Campaign (`P19-02`)

All three `cargo-fuzz` targets ran for `601 s` (≥ 10 min) on `nightly-x86_64-unknown-linux-gnu` with **0 crashes** and **0 crash artifacts**:

| Target | Crate | Duration | Runs | Exec/s | Coverage / Features | Corpus | Crashes |
|---|---|---|---|---|---|---|---|
| `decode_frame` | `inkroom-realtime` | `601 s` | `10,885,263` | `18,111` | `1,679` / `4,363` | `1,431` (`117 Kb`) | `0` |
| `decode_yjs_update` | `inkroom-realtime` | `601 s` | `13,964,992` | `23,236` | `2,203` / `7,823` | `1,949` (`274 Kb`) | `0` |
| `svg_writer` | `inkroom-export` | `601 s` | `717,741` | `1,194` | `801` / `2,606` | `709` (`71 Kb`) | `0` |

---

## 3. OWASP ZAP Baseline & WS Abuse Verification (`P19-05`)

- **OWASP ZAP Baseline (`ghcr.io/zaproxy/zaproxy:stable zap-baseline.py -t http://host.docker.internal:8080/api/v1/plans -I`)**:
  - `PASS: 67` (CSP, HSTS, X-Content-Type-Options, X-Frame-Options, Permissions-Policy, CORS, no error/stack disclosure, etc.)
  - `FAIL-NEW: 0`, `FAIL-INPROG: 0`
  - `WARN-NEW: 1` (`Storable and Cacheable Content [10049]` on 404 `/sitemap.xml` — informational only, no sensitive data).
- **WebSocket Abuse Suite (`crates/inkroom-server/tests/realtime_ws.rs`, `crates/inkroom-realtime/tests/room_and_connection.rs`)**:
  - **Flood**: Token-bucket rate limit (`update_rate_per_sec` / `update_burst`) closes connection with `4429` (`token_bucket_rate_limit_closes_with_4429`). Per-IP cap closes 3rd connection with `4429` (`ticket_origin_frame_limits_and_metrics_are_enforced`).
  - **Oversize**: Frame exceeding `max_frame_bytes` closes with `4413` (`ticket_origin_frame_limits_and_metrics_are_enforced`).
  - **Replayed ticket**: Reusing a single-use `ws-ticket` closes with `4408` (`ticket_origin_frame_limits_and_metrics_are_enforced`).
  - **Wrong / missing Origin**: Untrusted or missing `Origin` rejected with HTTP `403` before WS upgrade; ticket-bound Origin mismatch closes with `4403`.
  - **Role forgery**: Viewer sending `0x02 UPDATE` frame is dropped, `ws_viewer_writes_dropped_total` incremented, `Control::ReadOnly` returned, and room state remains unchanged (`forged_viewer_write_is_ignored_and_receives_read_only`).

---

## 4. Dependency & Secret Scan Summary (`P19-03`, `P19-04`)

- **`cargo deny check`**: `advisories ok, bans ok, licenses ok, sources ok` (with `jsonwebtoken 10.4.0` using `aws_lc_rs`).
- **`cargo audit`**: 0 vulnerabilities; 5 unmaintained transitive crate warnings (`chrono`, `humantime`, `rustybuzz`, `smallstr`, `ttf-parser`) + 3 yanked `serde 1.0.229` warnings.
- **`pnpm --dir web audit --prod`**: `No known vulnerabilities found`.
- **OSV-Scanner**: Remediated `GHSA-h395-gr6q-cpjc` (Medium 5.5) by upgrading `jsonwebtoken` `9.3.1 -> 10.4.0` (`aws_lc_rs` backend, avoiding `rsa 0.9.10` / `RUSTSEC-2023-0071`). Remaining 5 unmaintained transitive notices (`RUSTSEC-2026-0543`, `0542`, `0206`, `0215`, `0192`) have no upstream fix and are documented in `osv-scanner.toml` (`effectiveUntil: 2027-06-10`).
- **Gitleaks**: `gitleaks detect --source . --verbose` scanned 136 commits with 0 leaks (`.gitleaks.toml` allowlists the synthetic Clerk test publishable key `pk_test_aW5rcm9vbS5jbGVyay5hY2NvdW50cy5kZXYk` in `web/playwright.config.ts:24`).
- **History hygiene**: `git log --all --oneline -- AGENTS.md HUMAN_APPROVAL.md TASKS.md TRACK.md CLAUDE.md .env .env.local` returned empty.

---

## 5. Data-Minimization Review (`P19-06`)

- `users` table stores only `id`, `clerk_user_id`, `display_name`, `avatar_url`, `plan`, timestamps, and `deleted_at` — **no email, phone, or IP address** is persisted.
- `JwtValidator` (`VerifiedClaims`) extracts only `sub`, display name, and avatar URL; email claims are never read or stored.
- `audit_log` records actor UUID, workspace/board UUID, action name, and sanitized metadata — no PII or tokens.
- On `DELETE /api/v1/me` or Clerk `user.deleted` webhook, `UserRepo::soft_delete_account` sets `deleted_at = now()`, scrubs `display_name = 'Deleted User'` and `avatar_url = NULL`, soft-deletes owned boards, removes `board_members` / `workspace_members` rows, and closes active owned rooms (`4404`).
