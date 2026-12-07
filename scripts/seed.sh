#!/usr/bin/env bash
set -euo pipefail

# Applies migrations and loads synthetic development seed fixtures into local Postgres.

DATABASE_URL="${DATABASE_URL:-postgres://inkroom:inkroom@127.0.0.1:5432/inkroom}"
export DATABASE_URL

echo "Running migrations..."
cargo run -p inkroom-server -- migrate

echo "Applying synthetic seed fixtures..."
if command -v psql >/dev/null 2>&1; then
  psql "${DATABASE_URL}" -v ON_ERROR_STOP=1 -f scripts/seed.sql
else
  docker compose -f docker/compose.yml exec -T db \
    psql -U "${POSTGRES_USER:-inkroom}" -d "${POSTGRES_DB:-inkroom}" -v ON_ERROR_STOP=1 < scripts/seed.sql
fi

echo "Seed complete."
