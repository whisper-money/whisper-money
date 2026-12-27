# The production image of the Rust backend

`Dockerfile.rust` builds the image production and self-hosters run: the
`whisper-money` binary, Vite's build, and what the app runs or reads while it works (Bun for the
SSR server and the widget compiler, Chromium for the summary cards). It has no PHP, nginx or Redis.
CI publishes it as `ghcr.io/whisper-money/whisper-money`
(`.github/workflows/rust-image.yml`, whose header lists the tags): `latest` and the versions for
self-hosters, and `rust-<commit>`, which production pins. To build it yourself:

```sh
docker build -f Dockerfile.rust -t whisper-money-rust .
```

`--build-arg CARGO_BUILD_JOBS=6` compiles fewer crates at once on a machine short of memory. The
Sentry build arguments are `SENTRY_RELEASE` (the release the source maps are uploaded under) and
`SENTRY_UPLOAD_REQUIRED=true` (fail when they can't be), with the `sentry_auth_token` secret
(`--secret id=sentry_auth_token,env=SENTRY_AUTH_TOKEN`); without the secret no map is uploaded.

Vite writes the frontend's settings into the bundle while the image builds, so they are build
arguments, not the container's variables: `VITE_APP_NAME` (the tab title; `Whisper Money` unless
set), `VITE_POSTHOG_ENABLED`, `VITE_POSTHOG_API_KEY`, `VITE_POSTHOG_HOST`, `VITE_POSTHOG_UI_HOST`,
`VITE_POSTHOG_SESSION_RECORDING_ENABLED`, `VITE_POSTHOG_ONBOARDING_RECORDING_ENABLED` and
`SENTRY_LARAVEL_DSN` (the browser's Sentry), with the values PHP's application has. CI passes the
repository variables (Settings → Secrets and variables → Actions → Variables) of the same names;
they ship in every browser, so none of them is a secret. Without them the browser sends nothing to
PostHog or Sentry. With them, so does every copy of the published image, self-hosted ones
included, each event tagged with its domain (`instance_host`, `is_official_instance`), unless the
container has `TELEMETRY_ENABLED=false`. Leave
`VITE_POSTHOG_SESSION_RECORDING_ENABLED` unset: the privacy page promises no recording outside
onboarding.

**Where things stand.** `whisper.money` has run on this image since 2026-12-27 (10:56 UTC): the web,
the scheduler, the queues and the webhooks. What follows about running beside PHP, or moving work
between the two, is for rolling back while the PHP app is still around.

## What runs

One container, as with PHP. `entrypoint.sh` checks the settings, waits for MySQL and migrates; then
supervisor (`supervisord.conf`) keeps up:

- `server`, on port 80, which also serves `public/`. Point the platform's health check at `/up`.
- the queue workers, on the queues and in the numbers of the PHP image;
- `scheduler` (`schedule:work`): run it in one container (during a deploy, two may overlap: each task
  still runs once);
- `inertia-ssr`.

All of them log to the container's output (`docker logs`). To run a command:
`docker exec -u www-data <container> whisper-money <command>`.

Mount the PHP app's storage volume at `/app/storage`: it holds the bank logos, the cards, the
OAuth keys and the Enable Banking key when its path is under it.

The OAuth keys: with `PASSPORT_PRIVATE_KEY` unset, the container copies PHP's pair from
`/app/storage/keys/oauth-private.key` and `oauth-public.key` to `/app/storage` when both are there,
so a token either app issues works on the other. It never writes to `/app/storage/keys`, which is
PHP's, and may be mounted read-only: it doesn't change the owner of its files either, so they (the
Enable Banking key too) must be readable by `www-data` (uid 33, as in PHP's image). Without that pair it
keeps the one in `/app/storage`, or makes one. It copies at start only: after PHP first writes the
pair, or a new one, redeploy the Rust apps. Once PHP is gone, put a new pair in `/app/storage/keys` by
hand and redeploy: one made in the container's `/app/storage` is lost on the next deploy, unless all of `/app/storage` is a
volume, as in `docker-compose.production.yml` and the Coolify template.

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

## Deploying production

Every push to `main` deploys itself. Once `rust-image.yml` has pushed `rust-<commit>`, its `deploy` job
runs `deploy-production.sh`, which for `wm-rust-worker` and then `wm-web` sets the tag in Coolify, deploys
it and waits until Coolify says it finished. Last, it checks `https://whisper.money/up`. If the worker's
deploy fails, the web isn't touched. (`wm-web` is the Rust app `5nzgl3brejk3ncko2xspc3yp`, which
["Where background work runs"](#where-background-work-runs) calls `wm-beta`; PHP's is now `wm-php`.)

It needs, once:

- The repository secrets `COOLIFY_API_URL` (`http://<host>:8000`, without `/api/v1`; `https` if the
  panel has it, as the token travels with each request) and `COOLIFY_API_TOKEN` (permissions `read`,
  `write` and `deploy`). Without them the job deploys nothing, says so in a notice and stays green.
- The health check of both apps turned on in Coolify (`/up`, port 80). Coolify keeps the old container
  when the new one doesn't get healthy; with the check off it takes any container for a good one, so the
  job refuses to deploy. It also refuses with port mappings, a consistent container name or `--ip` in
  the Docker options, as Coolify then stops the old container first. Don't set a custom internal name
  either.
- `RUN_MIGRATIONS=true` on `wm-rust-worker`, and `false` on `wm-web`.

**Migrations.** The worker's new container runs `migrate` before anything else, and the web follows once
it's healthy. So each one is applied once: `migrate` takes no lock, but that is the only container that
runs it, one deploy at a time. It records them in the `migrations` table, which has PHP's too, and does nothing when
none is pending. With `RUN_MIGRATIONS=false` on the worker, a deploy with a new migration fails there
and changes nothing. When writing one:

- The old web, and for a moment the old worker, run on the new schema: add first, and drop what no
  code uses in a later deploy.
- It has to end within the time the worker's health check allows (start period, plus retries times
  interval), or Coolify stops the container halfway, and MySQL doesn't undo what a migration already did.
  Raise the start period before a slow one, and `DEPLOY_TIMEOUT` (600 seconds) in the job with it.
- One that fails isn't recorded, and runs again each time Docker restarts the container and on the next
  deploy. So make each a single schema change, or safe to repeat, and never mix data changes in it.
- Rust adds none while going back to PHP is possible ([Rolling back](../../rust/README.md#rolling-back)).

**The schedule.** During a deploy the old and the new worker run side by side until the new one is
healthy, both with the scheduler. Each task still runs once: the first to reach it claims it
([The schedule](../../rust/README.md#the-schedule)). One the deploy cuts off isn't run again.

**Rolling back.** In Coolify, set the previous `rust-<commit>` as the tag of `wm-web` and
`wm-rust-worker` and deploy both. Don't use Coolify's Rollback button: 4.0.0 deploys the configured tag
again, and newer versions don't keep the one you chose for the next deploy. Re-running the `deploy` job
of that commit's run in GitHub Actions also works, for 30 days and if that run has the job. The database stays as it is: an image starts on a schema
newer than its own. The next push to `main` deploys again, so revert the commit there too.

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
| `SESSION_DRIVER` | `database`, `redis` | `database` or `redis` | Both work ([Signing in](../../rust/README.md#signing-in)). `redis` keeps the sessions out of MySQL, so a backup that locks the tables doesn't hold up every request. |
| `CACHE_STORE` | `redis` | `database` | The server, the workers and the scheduler share their locks in PHP's `cache_locks` table. |
| `QUEUE_CONNECTION` | `database` | `database` | |

The image sets Rust's values, so removing the variables works too. `templates/coolify/whisper-money.yaml`
had PHP's in the compose file itself up to v0.2.16: on an install made from it, edit the file. The image also
sets `SERVER_PORT=80`, `SERVER_HOST=0.0.0.0` and `INERTIA_SSR=true`.

- In production, Rust answers `400` to hosts that aren't `APP_URL`'s or its subdomains (`/up` aside).
- With `SESSION_DRIVER=redis`, Redis is reached from PHP's variables: `REDIS_HOST` (a `tls://` host
  connects over TLS), `REDIS_PORT`, `REDIS_USERNAME`, `REDIS_PASSWORD` and `REDIS_DB`, or
  `REDIS_URL` instead of them all, which has to be a `redis://` or `rediss://` URL with its own
  credentials. The image runs no Redis of its own, so `REDIS_HOST=127.0.0.1` from PHP's compose file
  reaches nothing: the container refuses to start when `session:check` can't store a session.
  Nginx's and php-fpm's settings aren't read.
- A request may take 60 seconds and a JSON or form body 8 MB, as on PHP; an upload, 16 MB. A command run
  from `/admin/commands` isn't cut off: like PHP's, it may use 60 seconds of processor time. Nor are
  Stripe's and SES's webhooks, which wait out a backup that locks the tables. Each one holds a database
  connection meanwhile, so back up with `mysqldump --single-transaction`, which locks nothing.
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
- Sessions need no prefix: in the `sessions` table both apps keep theirs under different ids, and
  in Redis Rust keeps them under keys of its own ([Signing in](../../rust/README.md#signing-in)).
  Give both the same `SESSION_LIFETIME`, and no `SESSION_COOKIE`.
- The prefixes cover nothing else. The container also runs the scheduler and migrates the database
  when it starts: beside PHP, the scheduler has to be off, or every scheduled task runs twice.

## Where background work runs

This is how production ran until the switch, while PHP served `whisper.money`. Two things could run
on either backend, and move one at a time, in both directions: the **scheduler** and the **webhooks**.
Production had three apps on one database
and the same two host directories (`/app/storage/keys`, `/app/storage/app/public`):

| App (Coolify) | What | Queue prefix |
| --- | --- | --- |
| `wm-web` (`ww00sswosco8w80k08c0occ8`) | PHP: `whisper.money`, its workers, and the scheduler unless switched | none |
| `wm-beta` (`5nzgl3brejk3ncko2xspc3yp`) | Rust: `beta.whisper.money`, `RUN_SCHEDULER=false` always; its workers only while nothing is switched | `rust-` |
| `wm-rust-worker` (`rkx0p2bqqqmnih4i1w7nmiwj`) | Rust: `APP_URL=https://whisper.money`, no domain, workers; the scheduler and the webhooks when switched | `rust-` |

Set these again before each step that uses them: a deploy replaces the container, and during one
`docker ps` lists two (wait until it lists one):

```sh
php=$(docker ps -q --filter name=ww00sswosco8w80k08c0occ8)
beta=$(docker ps -q --filter name=5nzgl3brejk3ncko2xspc3yp)
rust=$(docker ps -q --filter name=rkx0p2bqqqmnih4i1w7nmiwj)
```

### Before the first switch

- PHP's image reads `RUN_SCHEDULER`: `docker exec $php grep -c RUN_SCHEDULER /etc/supervisor/conf.d/supervisord.conf`
  prints `1` or more. With `0`, PHP's scheduler starts on every deploy whatever the variable says:
  don't switch it.
- The three containers sign with the same OAuth keys:
  `docker exec <container> sha256sum /app/storage/oauth-public.key` prints the same hash on all three.
  If a Rust one differs, `wm-web` hadn't written `/app/storage/keys/oauth-*.key` when it started:
  redeploy it.
- The Rust image is as new as PHP's production ([Cutover](../../rust/README.md#cutover), steps 1 and 2 of
  "Beta host"), or a scheduled command `main` added since stops running.

### What doesn't move

- **Jobs stay with the backend that queued them.** A job is `serialize()`d PHP or JSON Rust, so neither
  runs the other's. What `whisper.money`'s web queues runs on PHP's workers; what Rust's scheduler and
  webhooks queue runs on the `rust-` workers. After a switch each side drains its own queue: **keep
  the workers of both backends running**, in both directions.
- **But not on the beta.** `wm-beta` reads the same `rust-` queues, and a job builds its links from the
  `APP_URL` of the worker that runs it: the scheduler's mails would send production's users to
  `beta.whisper.money`. While the scheduler or the webhooks are on Rust, `wm-beta` has
  `RUN_WORKERS=false` (set it, redeploy it, before the switch); `wm-rust-worker` then also runs what the
  beta queues, with `whisper.money` links. Put it back to `true` once both are on PHP again.
- **The web stays where the domain is.** That includes the Enable Banking return
  (`/open-banking/callback`, a browser redirect), the MCP connectors and `/oauth/token`, the one-click
  unsubscribe POSTs and the newsletter open pixel: they arrive on the domain, and both apps answer
  them alike.

### Scheduler

The owner is the one container with `RUN_SCHEDULER=true`: **never both**, or every task runs twice;
none means nothing runs. The program is `scheduler` in both images. `supervisorctl` switches it now;
the variable reaches the container only when Coolify redeploys it. Until both apps are redeployed, a
restart brings back the old choice (two schedulers, or none): so finish with the redeploys.

**Pick the slot.** A gap skips what falls in it, and while Coolify replaces a container the old and
new one run side by side for a moment. The server's clock is UTC; Madrid is UTC+1 in winter, UTC+2 in
summer. Keep away from:

| When | What |
| --- | --- |
| `:00` of every hour | `budgets:generate-periods`, `savings-goals:generate-periods`, `forecast:refresh`, `email:monthly-summary` (3rd–10th of the month) |
| 00:00, 06:00, 12:00, 18:00 UTC | `banking:sync` |
| 04:00–05:00 Madrid | `demo:reset --press`, `--review`, `achievements:sweep`, `model:prune` |
| 09:00–10:20 Madrid | the daily mails and reports, `banking:health --email` |
| the 1st of the month, 00:00 UTC and 09:00–09:10 Madrid | `real-estate:apply-revaluation`, `loans:generate-balances`, the monthly reports |
| the last day of the month, 18:00 UTC | `banking:cancel-free-enablebanking` |
| Sunday 00:00 UTC | `banks:check-logos` |

`newsletters:send-scheduled` runs every minute and claims each newsletter, so it can't send one twice.
A good slot: `:15`–`:45` past an hour outside the rows above (11:15–11:45 Madrid, say). Leave
yourself the whole slot: the redeploys go in it too.

**PHP → Rust**

1. `wm-beta` has `RUN_WORKERS=false` (above).
2. In Coolify, `wm-web`: `RUN_SCHEDULER=false`; `wm-rust-worker`: `RUN_SCHEDULER=true`. Save both.
3. `docker exec $php supervisorctl stop scheduler`, then `docker exec $php supervisorctl status scheduler`:
   `STOPPED`. The stop waits for a running task, up to a minute: if it took that long, the task may go
   on after it, so give it a few minutes before step 4.
4. `docker exec $rust supervisorctl start scheduler`, then `status scheduler`: `RUNNING`.
5. Still in the slot, redeploy `wm-rust-worker`, then `wm-web`. Afterwards `status scheduler` again on
   both (with the variables set again): `RUNNING` on Rust, `STOPPED` on PHP.

**Rust → PHP**: the same steps the other way round. `wm-rust-worker`: `RUN_SCHEDULER=false`, `wm-web`:
`RUN_SCHEDULER=true`; `docker exec $rust supervisorctl stop scheduler` (`STOPPED`, as in step 3), then
`docker exec $php supervisorctl start scheduler`; redeploy `wm-web` and `wm-rust-worker` in the slot.
Once the webhooks are on PHP too, `wm-beta`: `RUN_WORKERS=true`, redeploy.

Stop first, start second: a task may be skipped in the gap, never run twice. To run a skipped one, on
the new owner: `docker exec -u www-data $rust whisper-money <command>` or
`docker exec -u www-data $php php artisan <command>`.

### Webhooks

The calls a provider makes from its servers to `whisper.money`, in both route tables:

- `POST /stripe/webhook`: Stripe (Cashier's route; `STRIPE_WEBHOOK_SECRET` checks it);
- `POST /api/ses/feedback`: SES bounces and complaints through SNS (a signed URL, so `APP_KEY` and
  `APP_URL` check it; `AWS_SES_TOPIC_ARN` checks the topic).

`wm-rust-worker` has the variables a Rust container beside PHP needs ("Beside PHP, on its database"),
with PHP's `APP_KEY`, `STRIPE_WEBHOOK_SECRET` and `AWS_SES_TOPIC_ARN`, and `APP_URL=https://whisper.money`:
Rust answers `400` to any other host. The providers' settings don't change.

Before switching, check that both sides would accept SNS's URL (SNS doesn't retry a `4xx`, so a
rejected bounce is lost): `docker exec -u www-data $php php artisan ses:feedback-url | sha256sum` and
`docker exec -u www-data $rust whisper-money ses:feedback-url | sha256sum` print the same hash.

**PHP → Rust**: `wm-beta` has `RUN_WORKERS=false` (above). In Coolify, `wm-rust-worker` → Configuration
→ General → Container Labels (untick "Readonly labels" if it's set), add this router after the labels
Coolify generated, save and redeploy the worker in a slot of the scheduler's table, since a redeploy
stops its workers too. The high priority makes Traefik pick it over `wm-web`'s `Host(whisper.money)`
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

A deploy of `wm-web` doesn't touch the route.

**Rust → PHP**: remove those labels, save and redeploy the worker. With no router left, Traefik sends
the paths back to `wm-web`.

**Which side answers**: an unsigned POST gets `403` from both, and only PHP's nginx adds a `Server`
header:

```sh
curl -s -o /dev/null -D - -X POST https://whisper.money/stripe/webhook | grep -i '^server:'
curl -s -o /dev/null -D - -X POST https://whisper.money/api/ses/feedback | grep -i '^server:'
```

`server: nginx…` means PHP; nothing means Rust. Then, in Stripe, Developers → Webhooks → the endpoint
→ Event deliveries: the next live events answer `200`. Stripe retries a failed delivery for days; SNS
only for a minute or so.

### Checking a side after a switch

- `docker exec <container> supervisorctl status`: `scheduler` `RUNNING` on the owner only; the workers
  `RUNNING` on `wm-web` and `wm-rust-worker` (and on `wm-beta` only while nothing is switched).
- Rust's queue drains: `SELECT queue, COUNT(*) FROM jobs WHERE queue LIKE 'rust-%' GROUP BY queue`,
  and `SELECT COUNT(*) FROM failed_jobs WHERE queue LIKE 'rust-%'` doesn't grow
  (`docker exec -u www-data $rust whisper-money queue:failed` lists them). PHP's are the rows without
  the prefix.
- After the next `banking:sync`, `SELECT MAX(last_synced_at) FROM banking_connections` moves.
- Sentry, environment `rust-worker`, for the worker's errors (`beta` for the beta's).

### Overlap

PHP and Rust share no cache (`CACHE_PREFIX`), so no lock and no "already done" mark kept there:

- A "sync now" on PHP's web can run with Rust's scheduled `banking:sync` of the same connection, and
  the reverse. The import's deduplication drops the transactions both fetch; the extra access can use
  up one of the four a day some banks allow, and a later sync of that connection gets a `429`.
- `banking:health --email` remembers in the cache which banks it reported: the first run after a
  switch reports them again.
- A Stripe event one side handled and Stripe retried on the other can send its mail or Discord post
  twice.

## The cutover

The steps it followed, from the beta to the rollback, are in [`rust/README.md`](../../rust/README.md#cutover).
Keep `APP_KEY` and the OAuth keys: with another `APP_KEY`, the bank credentials and two-factor secrets
can't be read; without the keys, the container makes new ones and every token is refused.
