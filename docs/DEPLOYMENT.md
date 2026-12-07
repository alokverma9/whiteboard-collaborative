# DEPLOYMENT

> **Do not start this until P00–P20 are done and the full stack runs locally.** Production is phase P21, the last phase.

## 1. Local environment (used for all of P00–P20)

`docker/compose.yml` runs `postgres:17-alpine` bound to `127.0.0.1:5432` with a named volume and healthcheck.
Optional later services in the same compose file: the server and web containers (P20), Stripe CLI is run on the host.

`.env.example` (copy to `.env`, never commit `.env`):

| Variable | Used by | Example / note |
|---|---|---|
| `DATABASE_URL` | server | `postgres://inkroom:inkroom@127.0.0.1:5432/inkroom` |
| `HTTP_BIND` / `METRICS_BIND` | server | `127.0.0.1:8080` / `127.0.0.1:9090` |
| `ALLOWED_ORIGINS` | server | `http://localhost:5173` (comma list) |
| `CLERK_ISSUER` | server | `https://<your-dev>.clerk.accounts.dev` |
| `CLERK_JWKS_URL` | server | `<issuer>/.well-known/jwks.json` |
| `CLERK_AUTHORIZED_PARTIES` | server | `http://localhost:5173` |
| `BLOB_STORE_URL` | server | `file://./.data/blobs` (dev) / `s3://bucket` (prod) |
| `S3_ENDPOINT`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, `S3_REGION` | server (prod) | R2 credentials |
| `STRIPE_SECRET_KEY`, `STRIPE_WEBHOOK_SECRET`, `STRIPE_PRICE_PRO`, `STRIPE_PRICE_TEAM` | server (P17) | test-mode values |
| `ROOM_IDLE_SECS`, `WS_MAX_MESSAGE_BYTES`, `MAX_CONNECTIONS_PER_ROOM` | server | defaults in ARCHITECTURE |
| `VITE_CLERK_PUBLISHABLE_KEY` | web | public key |
| `VITE_API_URL` | web | `http://localhost:8080` |

## 2. Production topology (P21)

```
Cloudflare DNS + proxy (TLS, DDoS, WebSocket passthrough)
 ├─ app.<domain>  → Cloudflare Pages (static SPA)
 └─ api.<domain>  → VPS: Caddy/nginx (TLS to origin) → inkroom-server (Docker, non-root)
                         ├─▶ Supabase Postgres (same region as VPS)
                         └─▶ Cloudflare R2 (snapshots, versions)
 Clerk (prod instance) · Stripe (test mode) · Grafana Cloud (metrics, free tier)
```

| Component | Service | Cost note |
|---|---|---|
| Web | Cloudflare Pages | Free |
| Rust server | Hetzner VPS (~€4/mo, reliable) **or** Oracle Cloud Always Free ARM (free, more setup friction) | Only likely paid item |
| Database | Supabase Postgres | Free tier; projects pause after inactivity and DB is small, so keep snapshots in R2 and add a keep-alive check |
| Blobs | Cloudflare R2 | Free tier, no egress fees |
| Auth | Clerk production instance | Free tier |
| Metrics | Grafana Cloud | Free tier |
| Domain | any registrar | ~$10/year |

Free-tier limits change; verify provider pricing pages at P21 start and record the date in `TRACK.md`.
Avoid free app hosts that sleep (they break WebSockets and in-memory rooms).

## 3. Supabase setup checklist

1. Create project in the region closest to the VPS. Save the DB password in the secret store.
2. Use the **session pooler** or **direct** connection string for the long-running server (IPv4 vs IPv6 depends on plan; check the
   dashboard's Connect panel). Do not use transaction-mode pooling with prepared statements unless `statement_cache_capacity(0)` is set.
3. Create roles: `inkroom_migrator` (DDL) and `inkroom_app` (DML only). Run migrations as the migrator: `inkroom-server migrate`.
4. Confirm RLS is enabled on every table and `anon`/`authenticated` have no grants (query `pg_policies`, `information_schema.role_table_grants`).
5. Disable unused Data API exposure if the dashboard allows it. Enforce `sslmode=require`.
6. Enable backups and perform one restore drill into a scratch project.

## 4. CI/CD (GitHub Actions)

| Workflow | Trigger | Steps |
|---|---|---|
| `ci.yml` | PR, push to main | rust job, web job, security job (see TESTING) |
| `e2e.yml` | nightly + `run-e2e` label | compose up, Playwright |
| `release-server.yml` | tag `v*` | build multi-stage image → push to GHCR (public repo) → SSH deploy (pull, `migrate`, restart, health check) |
| Cloudflare Pages | push to main | Pages git integration or `wrangler pages deploy` with scoped token |

Rules: actions pinned by SHA; `permissions` minimal; deploy secrets only in a protected `production` environment with required reviewer;
never echo secrets; image runs as non-root.

## 5. Release procedure

1. Merge to `main`, CI green, tag `vX.Y.Z`, update `CHANGELOG.md`.
2. Pipeline builds image, runs `inkroom-server migrate` (forward-only), restarts with a graceful drain (`SIGTERM`, ≤ 15 s flush).
3. Smoke test: `/readyz`, sign-in, create board, two-browser sync, export PNG.
4. Rollback: redeploy previous image tag; migrations are additive so the previous binary remains compatible for one release.

## 6. Operations

Alerts (Grafana): readyz failing > 2 min, `rooms_active` flat zero during business hours, RSS > 80% of box, backpressure disconnects spike,
export `busy` rate. Logs: `docker logs` + journald, 7-day rotation. Secret rotation: Clerk keys, Stripe webhook secret, R2 keys, DB passwords every 90 days
or on suspicion; document each step in `TRACK.md`.
