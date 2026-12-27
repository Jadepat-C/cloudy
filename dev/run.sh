#!/usr/bin/env bash
# Builds and runs Cloudy on http://localhost:8090 with its data in ./dev-data (development only).
set -euo pipefail
cd "$(dirname "$0")/.."
docker compose -f dev/compose.yaml up -d --wait
(cd frontend && { [ -d node_modules ] || npm ci; } && npm run build)
cargo build --manifest-path backend/Cargo.toml
mkdir -p dev-data
[ -f dev-data/secret-key ] || (umask 077; backend/target/debug/cloudy gen-key > dev-data/secret-key)
export DATABASE_URL=postgres://cloudy:cloudy@127.0.0.1:55433/cloudy
export DATA_DIR="$PWD/dev-data/storage" STATIC_DIR="$PWD/frontend/dist"
SECRET_KEY="$(cat dev-data/secret-key)"; export SECRET_KEY
exec backend/target/debug/cloudy serve
