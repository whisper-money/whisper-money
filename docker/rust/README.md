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

The OAuth keys: with `PASSPORT_PRIVATE_KEY` unset, the container copies PHP's pair from
`/app/storage/keys/oauth-private.key` and `oauth-public.key` to `/app/storage` when both are there,
so a token either app issues works on the other. It never writes to `/app/storage/keys`, which is
PHP's, and may be mounted read-only. Without that pair it keeps the one in `/app/storage`, or makes
one.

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

## Where background work runs

While PHP serves `whisper.money`, two things can run on either backend, and move one at a time, in
both directions: the **scheduler** and the **webhooks**. Production has three apps on one database
and the same two host directories (`/app/storage/keys`, `/app/storage/app/public`):

| App (Coolify) | What | Queue prefix |
| --- | --- | --- |
| `wm-web` (`ww00sswosco8w80k08c0occ8`) | PHP: `whisper.money`, its workers, and the scheduler unless switched | none |
| `wm-beta` (`5nzgl3brejk3ncko2xspc3yp`) | Rust: `beta.whisper.money` and its workers, `RUN_SCHEDULER=false` always | `rust-` |
| `wm-rust-worker` (`rkx0p2bqqqmnih4i1w7nmiwj`) | Rust: `APP_URL=https://whisper.money`, no domain, workers; the scheduler and the webhooks when switched | `rust-` |

Each app's container is the one `docker ps` names after its uuid:

```sh
php=$(docker ps -q --filter name=ww00sswosco8w80k08c0occ8)
rust=$(docker ps -q --filter name=rkx0p2bqqqmnih4i1w7nmiwj)
```

### What doesn't move

- **Jobs stay with the app that queued them.** A job is `serialize()`d PHP or JSON Rust, so neither
  runs the other's. What `whisper.money`'s web queues runs on PHP's workers; what `beta.whisper.money`
  queues, and what Rust's scheduler and webhooks queue, runs on the `rust-` workers. After a switch
  each side drains its own queue: **keep the workers of both running**, in both directions.
- **The web stays where the domain is.** That includes the Enable Banking return
  (`/open-banking/callback`, a browser redirect), the MCP connectors and `/oauth/token`, the one-click
  unsubscribe POSTs and the newsletter open pixel: they arrive on the domain, from whoever holds the
  link, and both apps answer them alike.
- Tokens: both apps sign with PHP's keys of `/app/storage/keys` (see "What runs"), so moving the web
  later signs no connector out.

### Scheduler

The owner is the one container with `RUN_SCHEDULER=true`: **never both**, or every task runs twice;
none means nothing runs. The variable keeps the choice across deploys; `supervisorctl` makes it now.
The program is `scheduler` in both images.

**Pick the minute.** Stopping a scheduler cuts off the task it runs, and a gap skips what falls in it.
The server's clock is UTC; Madrid is UTC+1 in winter, UTC+2 in summer. Keep away from:

| When | What |
| --- | --- |
| `:00` of every hour | `budgets:generate-periods`, `savings-goals:generate-periods`, `forecast:refresh`, `email:monthly-summary` (3rd–10th of the month) |
| 00:00, 06:00, 12:00, 18:00 UTC, and the half hour after | `banking:sync`, which runs longest |
| 04:00–05:00 Madrid | `demo:reset --press`, `--review`, `achievements:sweep`, `model:prune` |
| 09:00–10:20 Madrid | the daily mails and reports, `banking:health --email` |
| the 1st of the month, 00:00 UTC and 09:00–09:10 Madrid | `real-estate:apply-revaluation`, `loans:generate-balances`, the monthly reports |
| the last day of the month, 18:00 UTC | `banking:cancel-free-enablebanking` |
| Sunday 00:00 UTC | `banks:check-logos` |

`newsletters:send-scheduled` runs every minute and claims each newsletter, so it only waits a minute.
A good slot: `:20`–`:40` past an hour outside the rows above (11:20 Madrid, say).

**PHP → Rust**

1. In Coolify, `wm-web`: `RUN_SCHEDULER=false`. Save; no redeploy needed now.
2. `docker exec $php supervisorctl stop scheduler`, then `docker exec $php supervisorctl status scheduler`: `STOPPED`.
3. `wm-rust-worker`: `RUN_SCHEDULER=true`. Save.
4. `docker exec $rust supervisorctl start scheduler`, then `status scheduler`: `RUNNING`.

**Rust → PHP**: the reverse. `wm-rust-worker`: `RUN_SCHEDULER=false`,
`docker exec $rust supervisorctl stop scheduler`; then `wm-web`: `RUN_SCHEDULER=true`,
`docker exec $php supervisorctl start scheduler`.

Stop first, start second, within the same minute or two. The order means a task can be skipped in the
gap, never run twice. `wm-beta` keeps `RUN_SCHEDULER=false` in both directions.

### Webhooks

The calls a provider makes from its servers to `whisper.money`, in both route tables:

- `POST /stripe/webhook`: Stripe (Cashier's route; `STRIPE_WEBHOOK_SECRET` checks it);
- `POST /api/ses/feedback`: SES bounces and complaints through SNS (signed URL, so the same
  `APP_KEY`; `AWS_SES_TOPIC_ARN` checks the topic).

`wm-rust-worker` has the same variables as PHP, and its `APP_URL` is `https://whisper.money`: Rust
answers `400` to any other host, so the worker takes these on `whisper.money` and nowhere else. The
provider's settings don't change.

**PHP → Rust**: in Coolify, `wm-rust-worker` → Configuration → General → Container Labels, add the
router below to the labels Coolify generated (with no domain they're only Coolify's own), save and
redeploy the worker. The high priority makes Traefik choose it over `wm-web`'s `Host(whisper.money)`
router for these two paths only.

```text
traefik.enable=true
traefik.http.routers.wm-rust-webhooks.rule=Host(`whisper.money`) && (Path(`/stripe/webhook`) || Path(`/api/ses/feedback`))
traefik.http.routers.wm-rust-webhooks.entrypoints=https
traefik.http.routers.wm-rust-webhooks.tls=true
traefik.http.routers.wm-rust-webhooks.tls.certresolver=letsencrypt
traefik.http.routers.wm-rust-webhooks.priority=1000
traefik.http.routers.wm-rust-webhooks.service=wm-rust-webhooks
traefik.http.services.wm-rust-webhooks.loadbalancer.server.port=80
```

Redeploying restarts the worker: when it owns the scheduler, do it in a slot of the table above. A
deploy of `wm-web` doesn't touch the route.

**Rust → PHP**: remove those labels, save and redeploy the worker. With no router left, Traefik sends
the paths back to `wm-web`.

Stripe and SNS retry what fails, so a redeploy loses no delivery. Stripe shows each one under
Developers → Webhooks → the endpoint → Event deliveries.

### Checking a side after a switch

- `docker exec <container> supervisorctl status`: `scheduler` `RUNNING` on the owner only, and every
  worker `RUNNING` on all three apps.
- Rust's queue drains: `SELECT queue, COUNT(*) FROM jobs WHERE queue LIKE 'rust-%' GROUP BY queue`,
  and `SELECT COUNT(*) FROM failed_jobs WHERE queue LIKE 'rust-%'` doesn't grow
  (`docker exec -u www-data $rust whisper-money queue:failed` lists them). PHP's are the rows without
  the prefix.
- After the next `banking:sync`, `SELECT MAX(last_synced_at) FROM banking_connections` moves.
- Sentry, environment `rust-worker`, for the worker's errors (`beta` for the beta's).
- Webhooks: Stripe's Event deliveries answer `200` after the switch, and a Stripe event (a test-mode
  one is enough) lands in the worker's log.

### Overlap

PHP and Rust share no cache locks (`CACHE_PREFIX`), so neither sees the other's "sync running" lock. A
"sync now" on PHP's web can run at the same time as Rust's scheduled `banking:sync` of the same
connection, and the reverse. The import's deduplication drops the transactions both fetch, so the
cost is two calls to the bank.

## At the cutover

The steps, from the beta to the rollback, are in [`rust/README.md`](../../rust/README.md#cutover).
Keep `APP_KEY` and the OAuth keys: with another `APP_KEY`, the bank credentials and two-factor secrets
can't be read; without the keys, the container makes new ones and every token is refused.
