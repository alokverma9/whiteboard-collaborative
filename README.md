# Inkroom

Real-time collaborative whiteboard powered by a Rust (`axum` + `yrs`) backend and a React + TypeScript + Canvas2D frontend.

## Architecture & Docs

Engineering and product specifications live in [`docs/`](docs/):

- [Product Requirements](docs/PRD.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Tech Stack](docs/TECH_STACK.md)
- [API & Protocol Spec](docs/API_SPEC.md)
- [Database Schema](docs/DATABASE_SCHEMA.md)
- [Security](docs/SECURITY.md)
- [Testing](docs/TESTING.md)
- [Deployment](docs/DEPLOYMENT.md)

## Quick Start (Local Development)

Copy the environment template and start Postgres:

```bash
cp .env.example .env
docker compose -f docker/compose.yml up -d db
```
cargo run -p inkroom-server 

pnpm --dir web dev

Build and test the Rust workspace and web app:

```bash
cargo build --workspace
cargo nextest run --workspace
pnpm --dir web install
pnpm --dir web test
pnpm --dir web build
```

## License

[MIT](LICENSE)
