#!/usr/bin/env bash
# Prepares a new worktree from the main checkout at $1: its env files and keys, and the frontend's
# packages. The Rust backend compiles on its first `cargo run` (rust/README.md).

ROOT_PATH=$1

cp "$ROOT_PATH/rust/.env" rust/.env 2>/dev/null \
    || echo "No $ROOT_PATH/rust/.env: create it from rust/.env.example (DB_*, APP_KEY, PROD_DB_URL)." >&2
# Vite reads the frontend's VITE_* values from the root .env.
cp "$ROOT_PATH/.env" .env 2>/dev/null || true
cp -r "$ROOT_PATH/storage/keys" ./storage/keys 2>/dev/null || true
# The OAuth signing keys of the MCP server.
cp "$ROOT_PATH"/storage/oauth-*.key ./storage/ 2>/dev/null || true

bun i
