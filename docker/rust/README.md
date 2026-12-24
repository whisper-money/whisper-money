# The production image of the Rust backend

`Dockerfile.rust` builds the image that replaces `Dockerfile.production` at the cutover: the
`whisper-money` binary, Vite's build, and what the app runs or reads while it works (Bun for the
SSR server and the widget compiler, Chromium for the summary cards). It has no PHP, nginx or Redis.
CI publishes it from `v1.x` as
`ghcr.io/whisper-money/whisper-money:rust` (`.github/workflows/rust-image.yml`). To build it yourself:

```sh
docker build -f Dockerfile.rust -t whisper-money-rust .
```

`--build-arg CARGO_BUILD_JOBS=6` compiles fewer crates at once on a machine short of memory. The
Sentry arguments and the `sentry_auth_token` secret are the ones of `Dockerfile.production`.

Vite writes the frontend's settings into the bundle while the image builds, so they are build
arguments, not the container's variables: `VITE_APP_NAME` (the tab title; `Whisper Money` unless
set), `VITE_POSTHOG_ENABLED`, `VITE_POSTHOG_API_KEY`, `VITE_POSTHOG_HOST`, `VITE_POSTHOG_UI_HOST`,
`VITE_POSTHOG_SESSION_RECORDING_ENABLED`, `VITE_POSTHOG_ONBOARDING_RECORDING_ENABLED` and
`SENTRY_LARAVEL_DSN` (the browser's Sentry), with the values PHP's application has. CI passes the
repository variables (Settings → Secrets and variables → Actions → Variables) of the same names;
they ship in every browser, so none of them is a secret. Without them the browser sends nothing to
PostHog or Sentry. With them, so does every copy of the published image, self-hosted ones
included, since the values can't be changed without building it again. Leave
`VITE_POSTHOG_SESSION_RECORDING_ENABLED` unset: the privacy page promises no recording outside
onboarding.

## What runs

One container, as with PHP. `entrypoint.sh` checks the settings, waits for MySQL and migrates; then
supervisor (`supervisord.conf`) keeps up:

- `server`, on port 80, which also serves `public/`. Point the platform's health check at `/up`.
- the queue workers, on the queues and in the numbers of the PHP image;
- `scheduler` (`schedule:work`): run one container only, or the schedule runs twice;
- `inertia-ssr`.

All of them log to the container's output (`docker logs`). To run a command:
`docker exec -u www-data <container> whisper-money <command>`.

Mount the PHP app's storage volume at `/app/storage`: it holds the bank logos, the cards, the
OAuth keys and the Enable Banking key when its path is under it.

## Running a part of it

These are `true` unless set to `false`; the container refuses to start with anything else.

| Variable | With `false` |
| --- | --- |
| `RUN_MIGRATIONS` | Never runs `migrate`. It runs `schema:check`, which only reads, and doesn't start when the database lacks a migration the image was built with, naming it. Migrations the image doesn't know are fine. |
| `RUN_WORKERS` | No queue workers. What the web queues waits until another container's workers take it. |
| `RUN_SCHEDULER` | No scheduler. |

The server and `inertia-ssr` always run. A container beside a running PHP app, on its database, needs:

```sh
RUN_MIGRATIONS=false
RUN_SCHEDULER=false
DB_QUEUE_PREFIX=rust-
CACHE_PREFIX=rust-cache-
```

PHP keeps migrating the database and running the schedule. With the prefix, the container's workers
read only its own jobs, so leave them on: with `RUN_WORKERS=false` too, those jobs never run. Without
the prefix, PHP's workers take the web's jobs and fail them.

After deploying PHP migrations, the container goes on with the schema it checked when it started.

## Rehearsing on a copy of a database

`rust/scripts/f4-local-rehearsal.sh up <dump.gz> [env-file]` loads a gzipped mysqldump of one
database into a MySQL 8.0 of its own and runs this image against it. It runs `schema:check` and
`migrate:status`, starts the server with the start-up migrations on (workers and scheduler off),
and fails if that `migrate` changed the schema or the recorded migrations. Mail goes to the log,
the Stripe, bank, AI, mail provider, Discord and Sentry keys are blank, and both containers sit on
an internal Docker network, so the server reaches nothing outside the machine. The dump and the
env file (`~/.cache/wm-qa/f4/prod.env` by default, mode `600`, with production's `APP_KEY` and
`PASSPORT_*` keys) stay in `~/.cache/wm-qa/f4`, never in the repository. `down` removes the
containers with their data and deletes the dump (`--keep-dump` keeps it for another `up`).

## Settings

The variables are the PHP app's. These have to change, and the container refuses to start with
PHP's values:

| Variable | PHP | Rust | With PHP's value |
| --- | --- | --- | --- |
| `LOG_CHANNEL` | `stack` | `stderr` (or `daily`) | The framework refuses to start. `LOG_STACK` isn't read. |
| `SESSION_DRIVER` | `database`, `redis` | `database` | `database` is fine ([Signing in](../../rust/README.md#signing-in)). The `redis` driver isn't compiled in. |
| `CACHE_STORE` | `redis` | `database` | No Redis support is compiled in, and the processes share their locks in the cache. |
| `QUEUE_CONNECTION` | `database` | `database` | |

The image sets Rust's values, so removing the variables works too. `templates/coolify/whisper-money.yaml`
has Redis's in the compose file itself: with it, edit the file. The image also
sets `SERVER_PORT=80`, `SERVER_HOST=0.0.0.0` and `INERTIA_SSR=true`.

- In production, Rust answers `400` to hosts that aren't `APP_URL`'s or its subdomains (`/up` aside).
- `REDIS_HOST` and `REDIS_PORT` aren't read, nor are nginx's and php-fpm's settings.
- A request may take 60 seconds and a JSON or form body 8 MB, as on PHP; an upload, 16 MB. A command run
  from `/admin/commands` isn't cut off: like PHP's, it may use 60 seconds of processor time.
- `TRUSTED_PROXIES` means the same: nothing sits between the platform's proxy and the app.

## Beside PHP, on its database

A Rust container that shares the database with a running PHP app needs queues of its own: a job is
JSON in Rust and `serialize()`d in PHP, and each backend's workers fail the other's.

Set `DB_QUEUE_PREFIX=rust-` on the Rust container. Its jobs then go to `rust-emails`,
`rust-default` and so on in the `jobs` table, which PHP's workers don't read, and its own workers read
only those. The prefix is added in the database alone: the `--queue` options of `supervisord.conf`
and of `queue:work` keep the plain names. Without the variable, the names are PHP's.

- Every Rust process on that database takes the same prefix. Jobs under a prefix no worker has wait
  for ever.
- `failed_jobs`, which both share, records the prefixed name.
- Before you change or remove the prefix, wait until no row of `jobs` has it: nothing would read
  what is left.
- The cache needs a prefix too, `CACHE_PREFIX=rust-cache-`. With PHP's `CACHE_STORE` on `database`, both
  write the `cache` table under the same keys, each in a format the other can't read: PHP answers
  `500`. The locks are then each app's own.
- Sessions need nothing: both apps keep theirs in the `sessions` table, under different ids
  ([Signing in](../../rust/README.md#signing-in)). Give both the same `SESSION_LIFETIME`, and no
  `SESSION_COOKIE`.
- The prefixes cover nothing else. The container also runs the scheduler and migrates the database
  when it starts: beside PHP, the scheduler has to be off, or every scheduled task runs twice.

## At the cutover

The steps, from the beta to the rollback, are in [`rust/README.md`](../../rust/README.md#cutover).
Keep `APP_KEY` and the OAuth keys: with another `APP_KEY`, the bank credentials and two-factor secrets
can't be read; without the keys, the container makes new ones and every token is refused.
