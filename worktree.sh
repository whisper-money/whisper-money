#!/usr/bin/env bash
# Prepares a new worktree from the main checkout at $1: its env files and keys, and the frontend's
# packages. The Rust backend compiles on its first `cargo run` (rust/README.md).

ROOT_PATH=$1

# Whether $1 has a value in rust/.env. The first assignment counts, as it does for the server.
has_value() {
    grep -E -m1 "^[[:space:]]*(export[[:space:]]+)?$1[[:space:]]*=" rust/.env \
        | grep -qE "^[^=]*=[[:space:]]*(\"[^\"]|'[^']|[^\"'#[:space:]])"
}

if cp "$ROOT_PATH/rust/.env" rust/.env 2>/dev/null; then
    # Only warnings: the frontend works without them. Don't generate a key here: the worktrees share
    # a database, and what one encrypts with its own key the others can't read.
    has_value APP_KEY \
        || echo "APP_KEY is empty in $ROOT_PATH/rust/.env: set the key its database was encrypted with or, if that is new, run \`cargo run -- key:generate\` in $ROOT_PATH/rust (not here), then copy the file here again." >&2
    has_value DATABASE_URL || has_value DB_PASSWORD \
        || echo "DB_PASSWORD is empty in $ROOT_PATH/rust/.env: unless your MySQL user has no password, set the DB_* values there (rust/README.md), then copy the file here again." >&2
else
    echo "No $ROOT_PATH/rust/.env: create it from rust/.env.example (DB_*, APP_KEY, PROD_DB_URL)." >&2
fi
# Vite reads the frontend's VITE_* values from the root .env.
cp "$ROOT_PATH/.env" .env 2>/dev/null || true
cp -r "$ROOT_PATH/storage/keys" ./storage/keys 2>/dev/null || true
# The OAuth signing keys of the MCP server.
cp "$ROOT_PATH"/storage/oauth-*.key ./storage/ 2>/dev/null || true

bun i
