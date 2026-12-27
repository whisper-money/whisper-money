---
name: querying-the-database
description: "Query the local or production database from the CLI via the Rust backend's `agent:db` command. Activates when the user asks to inspect, count, look up, or run a query against the database; asks 'how many X', 'what's in prod', 'check the prod DB', 'query the database'; or mentions production data, the prod database, or running SQL."
metadata:
  author: whisper-money
---

# Querying the Database

## When to Apply

Activate this skill whenever you need to read data from the database to answer a
question — especially anything about **production** data.

## The `agent:db` command

Runs a query (`SELECT`, `SHOW`, `DESCRIBE`, `DELETE`, etc.) and prints the result. It is a
command of the Rust backend: run it from `rust/`, where `cargo run` reads `rust/.env` (the local
`DB_*` values and `PROD_DB_URL`; a checkout set up for the PHP app has `PROD_DB_URL` in the root `.env`
instead: copy the line over). The first run compiles the app; later ones only what changed.

```bash
cd rust
cargo run -q -- agent:db "<query>"
```

### Options

- `--format=json` (default) — pretty-printed JSON, best for parsing the result yourself.
- `--format=table` — classic console table, best when showing the result to the user.
- `--prod` — run against the **production** database (the `prod` connection backed by
  `PROD_DB_URL`, which must be set in `rust/.env`). Without this flag the query runs against the
  local DB.

  `PROD_DB_URL` holds a MySQL user with **read-only grants**, so any write —
  `INSERT`, `UPDATE`, `DELETE`, DDL — fails with an access-denied error from the
  server. That is deliberate, and it is the only thing enforcing read-only: the
  command itself hands the query straight to the connection. If a prod write fails, the
  guardrail is working; run it against the local connection, or ship it as a
  migration or a release command. Never work around it.

### Examples

```bash
# Local, JSON (default)
cargo run -q -- agent:db "select id, email from users limit 5"

# Local, human-readable table
cargo run -q -- agent:db --format=table "select count(*) as total from transactions"

# Production
cargo run -q -- agent:db --prod "select count(*) from users"
cargo run -q -- agent:db --prod --format=table "select status, count(*) from subscriptions group by status"
```

## Guidelines

- **`--prod` is read-only by credentials, not by convention** (see above), but it is still live customer data. Only run prod queries the
  user explicitly asked for, keep them scoped (add `LIMIT`, filter by id), and never
  dump large or sensitive datasets unprompted. This app is privacy-first.
- Use `--format=json` when you need to read the values to continue working; use
  `--format=table` when presenting results back to the user.
- Inspect the schema first when you're unsure of column names: `rust/database/schema/mysql-schema.sql`,
  or `cargo run -q -- agent:db "describe <table>"`.
