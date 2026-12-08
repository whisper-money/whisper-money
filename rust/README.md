# Whisper Money — Laravel for Rust

The future backend of Whisper Money, built with [Laravel for Rust](https://laravel.com/rust/docs/0.x)
(0.x, beta). It lives next to the PHP app on the long-lived `v1.x` branch and replaces it at
`v1.0.0`, once the parity scorecard says it does everything the PHP app does. Until then the PHP
app is the reference: same MySQL database, same React frontend.

It implements almost nothing yet: `/up`, one Inertia page (`/privacy`) and the test hooks below.

## How it fits in the repository

| What | Where |
| --- | --- |
| Cargo package (the workspace root) | `rust/` |
| Rust toolchain (pinned) | `rust/rust-toolchain.toml` |
| Inertia root view | `rust/resources/views/app.html` |
| React pages, Vite config, `public/` | The PHP app's, at the repository root (`APP_BASE_PATH=..`) |
| Database schema | The PHP app's migrations. Rust has none yet; its tests build their databases from `database/schema/mysql-schema.sql` |

## Running it locally

You need Rust (rustup installs the pinned toolchain on the first `cargo` command), the MySQL
database the PHP app uses, and the PHP app's frontend dependencies (`bun install` at the root).

```sh
cd rust
cp .env.example .env     # set DB_PASSWORD and the other DB_* values the PHP app uses
cargo run -- key:generate
cargo run                # serves http://127.0.0.1:8000; SERVER_PORT=8765 cargo run for another port
```

In another terminal, at the repository root, start Vite: `bun run dev`. It writes `public/hot`,
which the Rust root view reads, so the pages load from the dev server with hot reload. Without
Vite, run `bun run build` once and Rust serves `public/build`.

Open <http://127.0.0.1:8000/privacy>.

The database settings are the PHP app's variables: `DB_HOST`, `DB_PORT`, `DB_DATABASE`,
`DB_USERNAME` and `DB_PASSWORD`. `DATABASE_URL` (such as `mysql://root:secret@127.0.0.1/whisper_money`)
replaces them when set. Sessions use the `cookie` driver, and the cache and queue run in memory,
because the Rust app has no tables of its own yet. Don't run `cargo run -- migrate` against the
PHP app's database.

## Tests and checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --features test-hooks -- -D warnings
cargo test
cargo test --features test-hooks
```

Tests read the database settings from `rust/.env.testing`, `rust/.env` or the environment. They
never write to that database: each test borrows a copy of it (`whisper_money_1`, `whisper_money_2`,
…) built from the PHP schema dump with the `mysql` client, so the database user needs permission
to create databases and the `mysql` client must be installed.

CI runs the same commands in the `rust` job of `.github/workflows/ci.yml`, when `rust/**`,
`database/schema/**` or the workflow changes.

## Test hooks

The `test-hooks` Cargo feature mounts `/_test/*` routes so the PHP test suite can drive the Rust
server over HTTP (the Pest remote driver). They let anyone log in as any user, so they are fenced
three ways: the feature is off by default, a release build with it fails to compile, and the
server refuses to start with it unless `APP_ENV` is `local` or `testing`. Keep such a server on
loopback (the default `SERVER_HOST`).

```sh
cargo run --features test-hooks
```

The routes are in the `web` middleware group, so they share the app's session cookie
(`whisper_money_session`, encrypted; with `SESSION_DRIVER=cookie` the whole session lives in it, so
replay the cookie jar as it was last set). The hooks skip the CSRF check. Other routes don't: send
`Sec-Fetch-Site: same-origin` with a driver's `POST`, `PUT`, `PATCH` and `DELETE` requests, which
Laravel accepts in place of a CSRF token. Send JSON bodies with `Content-Type: application/json`
and `Accept: application/json`, so validation errors come back as `422` JSON instead of a redirect.

Times in responses are ISO 8601 in UTC with microseconds, as Carbon's `toIso8601String()` writes
them with microseconds (`2030-01-02T03:04:05.000000+00:00`). Times in requests may be any RFC 3339
time.

One server holds one clock and serves one test at a time: run one Rust process per parallel
worker. Between tests, a driver starts a new cookie jar (a guest session) and sends
`{ "now": null }` to the clock.

### `GET /_test/health`

Whether the server is up, the application's current time, and who the session is logged in as.

```json
{ "status": "ok", "now": "2026-12-08T21:10:22.977942+00:00", "user_id": null }
```

`user_id` is the logged-in user's UUID, or `null` for a guest.

### `POST /_test/login-as`

Logs an existing `users` row in through the session guard, as `Auth::login($user)` does in PHP.
The response sets the session cookie: keep it for the next requests.

```json
{ "user_id": "01a20ddd-b106-71e3-b27d-9f3405983c71" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "user_id": "<uuid>" }` |
| `404` | `{ "message": "No user with ID <uuid>." }` — no such row |
| `422` | `{ "message": "…", "errors": { "user_id": ["…"] } }` — `user_id` missing or not a UUID |

### `POST /_test/clock`

Stops the application's clock (`laravel::now()`) at a time, like `Carbon::setTestNow()` or
`$this->travelTo()`, or lets it run again. Any offset is accepted; the clock keeps the instant, in
UTC. The clock stays where it is until the next call, across requests.

```json
{ "now": "2030-01-02T03:04:05+00:00" }
```

`{ "now": null }` (or `{}`) lets the clock run again.

| Status | Body |
| --- | --- |
| `200` | `{ "now": "<the application's time after the change>", "frozen": true \| false }` |
| `422` | `{ "message": "…", "errors": { "now": ["…"] } }` — `now` isn't an RFC 3339 time |
