# Self-Hosting Inkroom (Enterprise & Docker Compose)

This guide covers running the full Inkroom stack (`db`, `server`, `web`) with Docker Compose for self-hosted deployments.

## 1. Prerequisites

- Docker Engine `24+` and Docker Compose `v2+`
- A [Clerk](https://clerk.com) application (for JWT authentication)
- Optional: S3-compatible object storage (AWS S3, Cloudflare R2, MinIO) for board snapshots and version checkpoints
- Optional: A reverse proxy (Caddy, Nginx, Traefik) with TLS termination for public deployments

## 2. Quick Start (Docker Compose)

1. Clone the repository and create `.env` from the template:

   ```bash
   git clone https://github.com/alokverma9/whiteboard-collaborative.git
   cd whiteboard-collaborative
   cp .env.example .env
   ```

2. Edit `.env` and set your Clerk credentials and public URLs:

   ```dotenv
   POSTGRES_USER=inkroom
   POSTGRES_PASSWORD=change-me-to-a-strong-password
   POSTGRES_DB=inkroom

   CLERK_ISSUER=https://your-instance.clerk.accounts.dev
   CLERK_JWKS_URL=https://your-instance.clerk.accounts.dev/.well-known/jwks.json
   CLERK_AUTHORIZED_PARTIES=https://app.example.com
   ALLOWED_ORIGINS=https://app.example.com

   VITE_CLERK_PUBLISHABLE_KEY=pk_live_...
   VITE_API_URL=https://api.example.com
   ```

   > **Note:** `VITE_CLERK_PUBLISHABLE_KEY` and `VITE_API_URL` are baked into the static frontend bundle at `docker build` time. If you change either value, rebuild the `web` image (`docker compose -f docker/compose.yml --profile full build web`).

3. Start the full stack (runs PostgreSQL, applies migrations, starts `inkroom-server` and `web`):

   ```bash
   docker compose -f docker/compose.yml --profile full up -d --build
   ```

4. Verify health:

   ```bash
   curl -fsS http://127.0.0.1:8080/healthz
   curl -fsS http://127.0.0.1:8080/readyz
   ```

## 3. Container Security & Architecture

- **Multi-stage builds:** `docker/Dockerfile.server` compiles `inkroom-server` in `rust:1.99.1-slim-bookworm` with `SQLX_OFFLINE=true` and copies only the release binary and `migrations/` into `debian:bookworm-slim`.
- **Non-root execution:** Both runtime containers run unprivileged (`inkroom` UID `10001` for `server`; `nginx` UID `101` for `web`).
- **Pinned base images:** Every `FROM` image in `docker/Dockerfile.server`, `docker/Dockerfile.web`, and `docker/compose.yml` is pinned by SHA-256 digest.
- **Metrics isolation:** `METRICS_BIND` (`:9090`) is bound to `127.0.0.1` in `compose.yml`; do not expose `/metrics` to the public internet.

## 4. Object Storage (Local Volume vs. S3 / R2)

By default, `server` stores compacted Yjs V2 snapshots and version checkpoints in the `inkroom_blobs` Docker volume (`BLOB_STORE_URL=file:///var/lib/inkroom/blobs`).

To use S3-compatible object storage instead:

```dotenv
BLOB_STORE_URL=s3://your-inkroom-bucket
S3_ENDPOINT=https://<account-id>.r2.cloudflarestorage.com
S3_ACCESS_KEY_ID=...
S3_SECRET_ACCESS_KEY=...
S3_REGION=auto
```

## 5. Reverse Proxy & WebSockets

Place a TLS-terminating reverse proxy in front of `127.0.0.1:5173` (`web`) and `127.0.0.1:8080` (`server`). Ensure WebSocket upgrades (`Upgrade` / `Connection` headers) are forwarded for `/ws/boards/*`:

```caddyfile
app.example.com {
    reverse_proxy 127.0.0.1:5173
}

api.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

## 6. Upgrades & Backups

- **Backups:** Back up both PostgreSQL (`pg_dump`) and either the `inkroom_blobs` volume or your S3/R2 bucket together so `boards.snapshot_key` references remain consistent.
- **Upgrades:** Pull the new code/images and run `docker compose -f docker/compose.yml --profile full up -d --build`. The `migrate` service runs `inkroom-server migrate` (forward-only migrations) before `server` starts.
