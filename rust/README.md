# Whisper Money — Laravel for Rust

The backend of Whisper Money, built with [Laravel for Rust](https://laravel.com/rust/docs/0.x) (0.x,
beta), on MySQL and with a React frontend.

It replaced a PHP app, which v1.0.1 removed. Some of what that app wrote is still there: tables, cookies,
and class names stored as data (`App\Jobs\…`, `App\Models\…`), which must not be renamed. To upgrade an
install from 0.x, follow [Upgrading from 0.x](../README.md#upgrading-from-0x).

## How it fits in the repository

| What | Where |
| --- | --- |
| Cargo package (the workspace root) | `rust/` |
| Rust toolchain (pinned) | `rust/rust-toolchain.toml` |
| Inertia root view | `rust/resources/views/app.html` |
| React pages, Vite config, `public/` | At the repository root (`APP_BASE_PATH=..`) |
| Database schema | `rust/database/schema/mysql-schema.sql` ([The database schema](#the-database-schema)) |

## Running it locally

You need Rust (rustup installs the pinned toolchain on the first `cargo` command), a MySQL
database, and the frontend's dependencies (`bun install` at the root).

```sh
cd rust
cp .env.example .env     # set DB_PASSWORD and the other DB_* values
cargo run -- key:generate
cargo run                # serves http://127.0.0.1:8000; SERVER_PORT=8765 cargo run for another port
```

In another terminal, at the repository root, start Vite: `bun run dev`. It writes `public/hot`,
which the Rust root view reads, so the pages load from the dev server with hot reload. Without
Vite, run `bun run build` once and Rust serves `public/build`.

Open <http://127.0.0.1:8000/privacy>.

The database settings are `DB_HOST`, `DB_PORT`, `DB_DATABASE`,
`DB_USERNAME` and `DB_PASSWORD`, and `DB_CONNECTION`, which can only be `mysql` (or unset): the app
refuses to start on another. `DATABASE_URL` (such as `mysql://root:secret@127.0.0.1/whisper_money`)
replaces them when set. `.env.example` keeps sessions in the `cookie` driver, the cache in memory
and the queue `sync`; production runs the queue and cache on the database
(`QUEUE_CONNECTION=database`, `CACHE_STORE=database`: [Queue and scheduler](#queue-and-scheduler)).

### Building the frontend

The pages import their URLs from `resources/js/{actions,routes,wayfinder}`, which Vite has this
app's `wayfinder:generate` write before each build, and again when the list of routes changes
(`bun run wayfinder` at the root: it compiles and runs the app, with `APP_BASE_PATH=.` and
`LOG_CHANNEL=stderr`, the latter for a root `.env` with another channel). It needs no database.
`WAYFINDER_COMMAND` replaces that command, such as with a binary already built (CI does):

```sh
export WAYFINDER_COMMAND="env APP_BASE_PATH=. LOG_CHANNEL=stderr rust/target/debug/whisper-money wayfinder:generate"
```

The pages know each route by a name and a controller (`@/actions/App/Http/Controllers/…`) that the
app's own routes don't have, so `resources/wayfinder/routes.txt` lists them. Add a line for each new
route a page links to (the header of `src/services/wayfinder/routes.rs` has the format), and rewrite the
hashes `tests/wayfinder.rs` checks with `UPDATE_WAYFINDER_FIXTURE=1 cargo test --features test-hooks
--test console wayfinder::`. The list is compiled in: rebuild after changing it.

The command fails when the app lacks a route of the list, unless `NOT_IN_THE_TABLE`
(`src/services/wayfinder/routes.rs`) excuses it.

## Signing in

`src/http/handlers/auth` signs users in, out and up (`/login`, `/logout`, `/register`), behind the
`auth`, `guest` and `throttle:login` middleware (`src/http/middleware/auth.rs`). A user with confirmed
two-factor authentication isn't signed in yet: `login.id` and `login.remember` go in the session and the
login redirects to `/two-factor-challenge` ([Two-factor authentication](#two-factor-authentication)).

Passwords are bcrypt hashes. Those that start with `$2y$`, which PHP wrote, are verified too
(`tests/hashing.rs`).

Sessions are JSON, in the `whisper_money_session` cookie, and live where `SESSION_DRIVER` says,
`database` unless set:

- **`database`** uses the `sessions` table, with `last_activity` in Unix seconds
  (`src/support/session_store.rs`). Its payloads start with `rust:`. A row without that, left by the PHP
  app, counts as no session at all.
- **`redis`** keeps each session at `<REDIS_PREFIX>rust-session:<id>`, in the connection
  `SESSION_CONNECTION` names (the default one, database `REDIS_DB`), and Redis expires it after
  `SESSION_LIFETIME` idle minutes (`src/support/redis_sessions.rs`, settings in `src/config/redis.rs`).
  Production runs it: the nightly `mysqldump` locks the tables for minutes, and every request saves its
  session at the end. The image runs no Redis of its own, and checks that it reaches one before serving
  (`session:check`). Other requests still write MySQL (rate limits in the `cache` table, `users`), so back
  up with `mysqldump --single-transaction` too.

"Remember me" is the `remember_web` cookie, holding JSON. A guest who still brings the PHP app's
(`remember_web_<sha1>`, holding `id|token|password hash`) is checked, signed in and given the new one in
its place (`src/http/middleware/remember_cookie.rs`). That needs the `APP_KEY` the PHP app had,
`base64:` included. So on upgrading from 0.x only those who didn't tick "remember me" sign in again,
once. Production moved on 2026-12-27: the middleware can go 400 days after it, when the last of the old
cookies has expired there.

Changing the password leaves the other devices' sessions signed in and ends their remember cookies
(`src/http/session_users.rs`).

### Two-factor authentication

The challenge that finishes a login is `/two-factor-challenge`, behind `guest` and
`throttle:two-factor` (five attempts a minute per `login.id`). The settings page calls the
`/user/two-factor-*` endpoints, which like `settings/two-factor` are behind `auth` and
`password.confirm`. The handlers are in `src/http/handlers/auth` and `src/http/handlers/settings`, the
actions in `src/actions/two_factor.rs`, and the TOTP and QR code in `src/totp.rs`.

- **The columns.** `two_factor_secret` holds the base32 secret and `two_factor_recovery_codes` the JSON
  list of eight codes, two random strings of 10 characters joined by a `-`. Each is encrypted after being
  written in PHP's `serialize()` format (`support::crypt::{encrypt,decrypt}_serialized`): the rows the PHP
  app left are still read, so nobody sets it up again on upgrading. `two_factor_confirmed_at` marks it on.
- **The codes** are RFC 6238 with HMAC-SHA1, 6 digits, 30-second steps, accepted one step either side,
  with 16-character secrets.
- **A code is accepted once**: the step it was accepted at is kept in the cache for a minute under
  `fortify.2fa_codes.<md5 of the code>`.

### OAuth access tokens

Apps sign in with OAuth (Claude, ChatGPT, API clients) and get RS256 JWTs. The tables
(`oauth_access_tokens`, `oauth_clients`) and the token format are the ones the PHP app used, so the tokens
it issued still work. The app verifies them with `PASSPORT_PUBLIC_KEY` or `storage/oauth-public.key` under
`APP_BASE_PATH`: with another key pair every token is refused. The key is read when a token arrives, not
at boot, and one that can't be read is a `500` for OAuth clients only, so after touching the keys call
`/api/v1` with a live OAuth token. `src/services/oauth/` holds the code, and
`tests/oauth_access_tokens_parity.rs` checks it against tokens the PHP app minted.

A token with `api:use` alone opens `/api/v1`, and one with `mcp:use` opens `/mcp/oauth` (see "MCP
server"). The discovery documents
(`/.well-known/oauth-*`) are served, and apps register themselves at `/oauth/register`, whose allowlist
of redirect hosts is in `src/services/oauth/registration.rs`.
Without a bearer token, `/mcp/oauth` also takes the `laravel_token` cookie `/oauth/token/refresh`
sets, with its CSRF token; `/api/v1` refuses it.

`/oauth/authorize` and `/oauth/token` issue codes and tokens with the private key
(`PASSPORT_PRIVATE_KEY`, which holds the key itself, or `storage/oauth-private.key`) and `APP_KEY`, which
encrypts the codes and refresh tokens. After changing either, refresh a live token on `/oauth/token`
too: a wrong key only shows when an app connects or refreshes. `tests/oauth_server_parity.rs` replays
random requests against their recorded answers, and checks that the same payload is written as the
same bytes.

## MCP server

`src/mcp/` is the server AI assistants connect to: `/mcp` takes
a personal access token with `mcp:read` and `/mcp/oauth` an OAuth one. `message.rs` reads a JSON-RPC
message, `mod.rs` answers each method, `tool.rs` holds the gates every tool shares and `tools/` the
tools. The instructions the assistant reads are `resources/mcp/instructions.md`.

The `ui://whisper-money/widget-preview` resource is the page chat
clients draw a widget in after `create_widget`, `update_widget` and `get_widget`. What the widget tools
need:

- The preview is built into `public/build/widget-preview` under `APP_BASE_PATH` (`bun run build`).
  Without it the page says the preview is not available, and `render_widget` answers an error.
- `render_widget` runs `scripts/render-widget.mjs` in headless Chromium, as the cards do
  (`src/services/browser.rs`, `MONTHLY_SUMMARY_NODE_BINARY`): one render at a time per user, and
  `WIDGETS_RENDER_CONCURRENCY` in all.
- `get_widget_sdk` reads its lists from `resources/js/widgets/*.json` as it is compiled, and its prose
  from `resources/mcp/widget-sdk.json`. `resources/mcp/mcp-sdk.min.js` is a copy of the one
  laravel/mcp ships.

`tests/mcp_parity.rs` replays random recorded messages, whole and spoiled, of both protocol
generations. `tests/mcp_read_tools_parity.rs` does the same with the tools that work out a figure, over
whole random accounts. They share their services with the web screens and `/api/v1`, and only
`get_forecast` needs the user's `Forecast` flag.
`tests/mcp_write_tools_parity.rs` does it with the tools that write, and compares the rows each call
leaves too. They write through the functions of the `/api/v1` handlers. Its calls of the dashboard and
widget tools replay Bun's recorded answers and use a stand-in of the browser (it needs Node). A write
tool needs a token with `mcp:write`, or any OAuth one.

## Exchange rates

`src/services/exchange_rates.rs` converts money between currencies: a day's rates come from
`exchange_rates`, and a day the table doesn't hold yet is fetched from the free currency API
(`src/services/currency_api.rs`: jsDelivr, then the Cloudflare Pages mirror, walking back up to a week)
and stored there, as `{"eur": 0.92, …}`. `GET /api/exchange-rate` and `POST /api/converted-amounts` serve
the transaction modal and the transactions table. Amounts round half away from zero with
`support::money::round_half_away`, which differs from `f64::round` above 2^52; `tests/exchange_rates.rs`
checks a few hundred random recorded conversions (`tests/fixtures/conversions.json`).

## AI

`src/services/ai/client.rs` is a thin client over `laravel::http::client` that sends an agent's prompt
through the driver the feature's `*_PROVIDER` names (`src/services/ai/client/drivers.rs`):

- `gemini`, the default: `POST {GEMINI_URL}/interactions` with `x-goog-api-key: {GEMINI_API_KEY}`.
- `ollama`, for fully local models: `POST {OLLAMA_URL}/api/chat`, the schema both as `format` and
  spelled out in the system message, with `OLLAMA_API_KEY` as a bearer token when set.
- `openai-compatible` (LM Studio, vLLM, a gateway…): `POST {OPENAI_COMPATIBLE_URL}/chat/completions`
  with a `json_schema` response format, `OPENAI_COMPATIBLE_API_KEY` as a bearer token when set; no
  URL fails before anything is sent.

Each sends the agent's instructions, the user message and its JSON schema, encoded with non-ASCII
characters escaped, and `/` too except on `openai-compatible` (`src/support/json_encoding.rs`), the
agent's timeout (60 seconds by default), one more try after a `Retry-After` of ten seconds or less on a
429 or an overloaded answer, and a typed error (`AiError`, whose `is_transient()` says whether trying
later may work). Any other provider name (OpenAI's Responses API, Anthropic, …) fails without a request.

No test reaches a real provider. `tests/ai_client.rs` replays `tests/fixtures/ai-prompts.json`,
the agents' recorded prompts on each of the three providers, against faked answers: the bytes sent and
what is read from the answers must match.
The gates (`src/services/ai/gate.rs`) and the AI consent (`User::record_ai_consent` and friends,
`POST|DELETE /ai/consent`) decide who the AI works for. A user correcting a category the AI or one
of its rules gave is learned as a rule (`src/services/ai/override_handler.rs` and `rule_learner.rs`,
on `PATCH /transactions/{transaction}` and `PATCH /transactions/bulk`).
`tests/ai_rule_learning_parity.rs` replays random users' recorded labels, rule runs and corrections,
and compares the rules, transactions and corrections each step leaves. The categorization itself
(`src/services/ai/categorization.rs`, Gemini's agent or TypeSafe's Jev in `jev.rs` by
`AI_CATEGORIZATION_JEV_RATIO`, over the leaf categories `catalog.rs` lists) runs on a new
transaction, after an import, at the end of onboarding, in the consent backfill, on
`ai:categorize-backfill` and in the retry a transient failure schedules;
`tests/ai_categorization.rs` fakes both providers.
`tests/ai_categorization_parity.rs` replays random users' recorded steps, each request answered as
the same bytes were in the recording, and compares the outcomes, the retries, the requests and the
rows each step leaves.
Rule suggestions (`src/services/ai/rule_suggestions/`) fold a user's uncategorized transactions
into merchant and description groups, ask the model for a rule per group in batches, and keep the
suggestions whose token matches enough of those transactions without matching too many, in a
category of the right direction (`GenerateRuleSuggestionsJob`, `ai:suggest-rules`). The aggregator's
query is unordered, so the order of its groups and samples is MySQL's.
`tests/ai_rule_suggestions_parity.rs` replays the availability, the groups and the whole runs
recorded for random users, with every request answered as in the recording, and compares the runs and
suggestions they leave; a failed run keeps the AI client's error message.

The review (`/ai/rule-suggestions`: show, generate, preview, accept) groups a completed run's pending
suggestions into one card per target category, previews what a card's values would file, and turns the
accepted cards into one OR rule each, the narrower ones first, filing the matches right away while the
user is onboarding. An accept without a completed run (`404`), and a generate or accept without the AI
consent (`403`), answer with an empty message.
`tests/ai_rule_suggestion_review_parity.rs` makes random users' recorded requests again, malformed
ones included, and compares every response and the rules, categories, transactions and suggestions
they leave.

`stats:ai-cohort-report` posts the weekly cohorts of users eligible for the AI suggestions to the
admin Discord (`src/services/discord.rs`, which trims embed text to Discord's limits),
opened by a short summary the model writes from this run's figures and the previous run's
(`src/services/ai/report_summarizer.rs`). The previous figures are kept in the cache:
without them, as on the first run, the summary describes this run's alone. Any model failure leaves the
summary out, never the report. `tests/ai_cohort_report_parity.rs` runs the command over random recorded
signups and compares the prompt byte for byte, the Discord post as JSON and the baseline left behind.

`ai:categorization-eval` (`src/services/ai/evaluation.rs`) sends a sample of the transactions
consenting users categorized by hand to Gemini, Jev or both, never writing a prediction, and prints
each backend's accuracy, calibration, token counts, cost and latency, with a CSV of every row on
the local disk. The token counts come from each response's usage, metered per run by
`src/services/ai/usage.rs`. `tests/ai_categorization_eval_parity.rs` replays the evaluations
recorded over random ledgers and compares the requests, the CSV, the exit code and the printed figures.
The sample is drawn `ORDER BY RAND(seed)`, which numbers the rows in the order MySQL's plan reads
them, so a seed picks the same rows only while the plan holds: the fixture never
caps the sample, and the order is then moot.

## Queue and scheduler

The queue and the cache run on MySQL tables whose columns differ from the ones the framework's own
drivers expect, so the app has its own drivers:

- **The `database` queue connection** (`src/queue/database_queue.rs`) keeps jobs in `jobs`
  (`available_at`, `reserved_at`, `created_at` in Unix seconds, `attempts`). It reads
  `DB_QUEUE_CONNECTION`, `DB_QUEUE_TABLE`, `DB_QUEUE`, `DB_QUEUE_RETRY_AFTER` (900 seconds) and
  `DB_QUEUE_PREFIX` ([Running a part of it](../docker/rust/README.md#running-a-part-of-it)). A job that
  failed for good goes to `failed_jobs`: the payload's id as `uuid`, `connection`, `queue`, `payload`, the
  error as `exception`. A reservation lapses after `retry_after`, and the worker renews it while the job
  runs, so a long job is never handed to a second worker.
- **The `database` cache store** (`src/support/cache_store.rs`) keeps values in `cache` and locks in
  `cache_locks`, with `int` expirations. Every lock the queue and scheduler take lives there: overlap
  locks, unique-job locks, rate limits and `queue:restart` signals, shared by every process. Values are
  JSON, except those that go through `SerializedValues`, which are in PHP's `serialize()` format:
  - the Stripe price ids under `stripe_price_id:*` that checkout and `email:update` cache for an hour;
  - the `stripe_lookup_keys_by_price_id` map that tells which tier a subscriber pays, for a day;
  - the landing page's banks (`popular-banks`), for a day;
  - the recurring charges worked out for a user and space (`forecast:recurring-charges:v2:*`), for three
    days;
  - the two figures of the trial-ending banner (`upcoming-charge:*`, `trial-progress:*`);
  - the broken banks already alerted about (`banking-health-alert:*`);
  - the Stripe events already announced on Discord (`discord:stripe-event:*`) or answered with an email
    (`trial-ending:stripe-event:*`, `annual-renewal:stripe-event:*`, `subscription-cancelled:user:*`).
- **Job middleware** (`src/queue/middleware.rs`): `RateLimited` (`rate_limited_emails()` is the `emails`
  limiter, 10 a second), `WithoutOverlapping` (`laravel-queue-overlap:<class>:<key>`, `release_after`,
  `expire_after`) and `ShouldBeUnique` (`dispatch_unique` takes `laravel_unique_job:<class>:<uniqueId>`
  and skips the dispatch when it's held; `ReleaseUniqueLock` frees it after a successful run and
  `release_unique_lock` in the job's `failed` hook). `<class>` is the stored class name (`App\Jobs\…`).
  Keys carry `CACHE_PREFIX`, or a prefix made from `APP_NAME` when it's unset. A run cut short by its
  timeout leaves its overlap lock until `expire_after`, so give `expire_after` a little more than the
  job's timeout (as `RebuildCatchAllBudgetPeriods`' 600 seconds does). A
  middleware that may release the job (such as `RateLimited`) goes before `ReleaseUniqueLock` in the
  list, so it wraps it: the other way round, the lock of a job still queued would be freed.
- **Tries.** The worker has no `--tries` option, so a job declares `#[job(tries = …)]`, and a queued
  listener `#[listener(queued, tries = …)]`, with `queue::worker_tries` of its queue (`emails` 5, `cards`
  1, the others 3): a job that declares none gets one attempt. The default `timeout` is 60 seconds, with
  no backoff. `tests/queue.rs` checks that a worker of `docker/rust/supervisord.conf` reads each queue.
- **Mail** (`src/mail/`, `src/config/mail.rs`). The default mailer is `guarded`: it drops suppressed
  recipients (`DropSuppressedRecipients`) and the names too long for SES (`DropOverlongRecipientNames`),
  waits for the `emails` limiter (10 a second) and hands the message to `MAIL_MAILER` (`ses` by default;
  `smtp`, `resend`, `log`, `array`, `failover`). `src/mail/markdown.rs` and `inline_css.rs` render the
  Markdown mails, checked byte for byte against `tests/fixtures/mails.json`. The framework's queued-mail
  job has fixed tries (3, backing off 10 seconds then a minute), not the `emails` queue's 5.

### Running the workers and the scheduler

The binary runs the workers of `docker/rust/supervisord.conf` (in the image, [The production image](../docker/rust/README.md)), with `QUEUE_CONNECTION=database` and `CACHE_STORE=database`:

```sh
whisper-money queue:work database --queue=emails --sleep=1 --max-time=3600
whisper-money queue:work database --queue=budgets,default --sleep=3 --max-time=3600   # two of them
whisper-money queue:work database --queue=cards --sleep=5 --max-time=3600
whisper-money queue:work database --queue=ai --sleep=1 --max-time=3600                # two of them
whisper-money schedule:work
```

(`cargo run -- queue:work …` locally.) `queue:work` takes no `--tries` or `--timeout`: they're the
job's own (above). On `SIGTERM` a worker finishes the jobs it's running, so the supervisor's stop
timeout must outlast the longest job (`stopwaitsecs=3600` today). `schedule:work` starts a
`schedule:run` every minute; the schedule is in `src/console.rs`.

### Jobs queued by PHP

A row the PHP app queued holds a PHP-serialized job, which the worker can't run. It doesn't drop the
row: it moves it to `failed_jobs` with an `exception` starting with `Queued by the PHP app (<class>)`
and reports it.

So let the 0.x image empty the queue before upgrading from it. If a `failed_jobs` row says `Queued by the
PHP app`, run its work again with the command or action that queues it, never with `queue:retry`.

`queue:failed`, `queue:retry`, `queue:forget` and `queue:flush` (`src/console/failed_jobs.rs`) work on
every row of `failed_jobs`, except that `queue:retry` leaves a row the PHP app queued where it is, says
so and exits with 1. There is no `--range`: it picks numeric ids, and failed jobs go by their `uuid`.

There are no job batches: the app uses none, and its `job_batches` table differs from the one the
framework expects.

### The schedule

The entries are in `src/console.rs`: `in_timezone(command(schedule, "…"), "0 4 * * *", MADRID)` runs a
command at 04:00 in Madrid (the framework evaluates schedules in UTC only),
`without_overlapping_for(60.minutes())` skips a run while the last one is going, and `when` filters guard
one. They are:

`budgets:generate-periods`, `savings-goals:generate-periods` and `forecast:refresh` (hourly,
without overlapping for 60 minutes),
`achievements:sweep` (04:30 Madrid), `banking:health --email` (09:30 Madrid), `email:inactive-no-bank` (09:45 Madrid), `email:inactive-banked`
(09:47 Madrid), `email:connection-expiring` (09:50 Madrid), `email:bank-reconnect` (09:52 Madrid), `email:subscription-resuming` (09:55 Madrid), `email:paywall-follow-up` (10:00 Madrid),
`email:payment-failed-reminders` (10:05 Madrid),
`email:ai-consent-follow-up` (10:15 Madrid),
`stats:daily-report` (09:00 Madrid), `stats:ai-cohort-report` (1st of the month, 09:00 Madrid), `email:user-emails-report` (1st of the month, 09:05
Madrid), `banking:sync` (every six hours), `banks:check-logos` (weekly), `banking:cancel-free-enablebanking`
(last day of the month, 18:00), `email:monthly-summary` (hourly), `demo:reset --press` (04:00 Madrid),
`demo:reset --review` (04:10 Madrid, when `app.review.password` is set), `model:prune` (`Import` at
04:45 Madrid, `ApiRequest` at 04:50 Madrid), `real-estate:apply-revaluation` and
`loans:generate-balances` (1st of the month, 00:00), `newsletters:send-scheduled` (every minute,
without overlapping) and the two Black Friday `email:update` sends (27 November and 1 December 2026,
09:00 Madrid).

Every entry has `on_one_runner` (Laravel's `onOneServer`): a deploy keeps the old
worker running until the new one is healthy, so for a moment there are two schedulers. The first to reach
a due task claims that minute in `cache_locks`, and the other skips it; `cache:prune` (daily, 03:35 UTC)
deletes the old claims. It holds for two workers that both make claims, with the same
`CACHE_PREFIX` and the same command line and time for the task: an image from before the claims, or a
deploy that changes any of these, can still run it twice. A task cut off by the deploy isn't run again by
the other. Before running `real-estate:apply-revaluation` by hand, check what it did: it revalues again
the properties it had finished.

## Sentry and logs

With `APP_ENV=production` and a DSN (`SENTRY_LARAVEL_DSN`, or `SENTRY_DSN`), errors, log lines and
traces go to Sentry (`src/services/error_tracking.rs`): each failed attempt of a job,
the user's id and email, the request without its cookies, and the tags and context the bank
sync and import jobs set. It reads `SENTRY_RELEASE`, `SENTRY_ENVIRONMENT`,
`SENTRY_SAMPLE_RATE`, `SENTRY_TRACES_SAMPLE_RATE` and `SENTRY_ENABLE_LOGS`. What to know:

- an error's type is its Rust type, and it is always marked unhandled;
- the request's body is left out, as it holds whatever the user typed;
- a trace is named with its method and route (`GET /accounts/{account}`) and doesn't continue the one of an
  incoming `sentry-trace` header;
- breadcrumbs, feature flags and profiles are not sent, and `SENTRY_PROFILES_SAMPLE_RATE` and the
  `SENTRY_BREADCRUMBS_*` and `SENTRY_TRACE_*` switches do nothing;
- a trace carries its request and its job's tags, but not the user, and requests that match no route
  are traced too (the SDK decides before routing), so scanners count against the traces quota;
- `SENTRY_ENABLE_LOGS` alone turns the log lines on, from `LOG_LEVEL` up but never below `info`.

In place of profiles, each request's and job's trace carries the memory it took, in bytes
(`src/services/memory_usage.rs`): `memory.allocated_bytes`, all it allocated (a `Vec` that grows
counts each block it moved to, so this is churn, not what it held), and `memory.peak_bytes`, the
most it held at once over what it started with. Sort by them in the trace explorer
(`p95(memory.peak_bytes)` by `transaction`). They count what the request's or job's tasks allocate
and free, those spawned with its span included, but not child processes (Chromium), nor Tokio work
spawned without its span; memory one task allocates and another frees counts where it is freed.

`LOG_CHANNEL` has to be `stderr` (the image's) or `daily`: the framework refuses to start with
`stack`, which 0.x used, and doesn't read `LOG_STACK`.

## Tests and checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --features test-hooks -- -D warnings
cargo test
cargo test --features test-hooks
```

The `redis` session driver's tests (`tests/redis_sessions.rs`) need a Redis at `REDIS_HOST` and
`REDIS_PORT`, `127.0.0.1:6379` unless set.
Tests read the database settings from `rust/.env.testing`, `rust/.env` or the environment. They
never write to that database: each test borrows a copy of it (`whisper_money_1`, `whisper_money_2`,
…) built from the schema dump with the `mysql` client, so the database user needs permission
to create databases and the `mysql` client must be installed.

The files of `tests/` are modules of a few test binaries, the suites of `tests/suites/`, because each
binary links the whole app. A new file needs its `#[path]` and `mod` lines in one of them, or its tests
never run. Shared helpers are
`crate::support`. Test data is seeded from a test's full name, so moving a file to another suite
changes the random values its factories draw.

CI runs the same commands, split over `.github/workflows/ci.yml`: `static-analysis` lints the app
with and without the hooks and `rust-shipped-tests` tests it without them; `rust-build` compiles it
with the hooks once, and `rust-tests` runs those tests from its binaries, in 3 shards. `tests` is
green when both suites are. Compiled dependencies come from a cache that only
`.github/workflows/rust-cache.yml` saves, on pushes to `main` and `v1.x`.

Most JSON files of `tests/fixtures` are recorded answers the tests hold the app to, and nothing
generates them any more. When behaviour changes on purpose, edit the expected values of the cases the
failing test names by hand, in the same commit. Two hold Rust's own output: `wayfinder.json`, which its
test rewrites with `UPDATE_WAYFINDER_FIXTURE=1`, and `encrypted-by-rust.json` (see
`tests/encryption.rs`).

### Faster local builds

While you iterate, run the narrowest command that answers your question, and leave the full suite
and the build without the hooks to CI:

```sh
cargo check --features test-hooks --tests                # does it compile?
cargo test --features test-hooks --test banking wise::   # one file of tests/, in its suite
cargo test --features test-hooks --lib locale::          # unit tests of one module
```

Always pass the same `--features`: with and without the hooks are two separate builds of the app.
Without `--test` or `--lib`, cargo compiles the unit tests, one more copy of the whole app, and every
suite.

Optionally, [sccache](https://github.com/mozilla/sccache) shares compiled dependencies between
worktrees, which takes about 35 seconds off the first build of each. Turn it on in
`rust/.cargo/config.local.toml` (ignored by git, so a machine without it builds as before):

```toml
[build]
rustc-wrapper = "sccache"

[env]
SCCACHE_CACHE_SIZE = "10G"  # in ~/.cache/sccache
```

There is no need to set a linker: rustc already links with lld, and mold was no faster.

### Browser tests (Playwright)

`e2e/` holds the browser tests: Playwright, headless Chromium, against the real server. They need a
MySQL that can create databases, the `mysql` client, the built frontend and, once,
`bunx playwright install --only-shell chromium`:

```sh
cargo build --features test-hooks                # from rust/
mkdir -p resources/js/routes resources/js/actions # from here on, from the repository root
WAYFINDER_COMMAND="env APP_ENV=local APP_BASE_PATH=. LOG_CHANNEL=stderr rust/target/debug/whisper-money wayfinder:generate" bun run build

E2E_DB_PASSWORD=password bun run e2e                        # everything
E2E_DB_PASSWORD=password bun run e2e budget-crud            # one file of e2e/specs/
E2E_DB_PASSWORD=password bun run e2e --grep "archive" --trace=on
```

`bun run e2e` builds the server first, but never the frontend: build it again after changing
`resources/`. Each Playwright worker starts its own server, on a free port and a database of its own
(`whisper_money_e2e_<checkout>_0`, …), because a server holds one clock and one set of fakes. Nothing leaves
the machine: outbound HTTP only ever gets stubs, and mail goes to the server's log.

| Variable | Default | |
| --- | --- | --- |
| `E2E_DB_HOST`, `E2E_DB_PORT`, `E2E_DB_USERNAME`, `E2E_DB_PASSWORD` | `127.0.0.1`, `3306`, `root`, empty | Where the databases are created. |
| `E2E_WORKERS` | 4 (2 in CI) | Servers and browsers at once. |
| `E2E_SERVER_BINARY` | none | A server already built with the `test-hooks` feature, from the repository root, instead of building one. |
| `E2E_SCREENSHOTS` | none | `1` saves the screens the specs capture to `e2e/screenshots/`. |

A spec signs in, seeds and fakes through `e2e/support/`: `createUser()` and the other factories write
rows through [`POST /_test/sql`](#post-_testsql), `loginAs()`, `config()`, `travelTo()` and
`stubHttp()` call the other hooks. A failing test leaves its screenshot and trace in
`e2e/test-results/`, and its server's log in `e2e/.runtime/`. In CI the `e2e` job runs them in 3
shards, and `browser-tests` is the required check that needs all of them.

### Documentation screenshots and videos

`scripts/docs-screenshots.mjs` takes the screenshots the public documentation embeds, light and dark, and
`scripts/docs-videos.mjs` its recordings, into `public/docs/documentation`. They need what the browser
tests need, take the same `E2E_DB_*` variables and start the same kind of server, on a database of their
own seeded by `demo:reset`; the videos need `ffmpeg` too. They build the server but not the frontend:

```sh
E2E_DB_PASSWORD=password node scripts/docs-screenshots.mjs                # all of them
E2E_DB_PASSWORD=password node scripts/docs-screenshots.mjs saved-filters  # just these
E2E_DB_PASSWORD=password node scripts/docs-videos.mjs
```

Node has to run TypeScript on its own (22.18 or newer). Look at what changed before committing it: a
screenshot also moves with the date it is taken on. `SKIP_SEED=1` reuses the data of the last run, which has
to be the same script's.

## Performance: PHP vs Rust

| Page | Server PHP | Server Rust | Δ | HTML ready PHP | HTML ready Rust | Δ | Fully loaded PHP | Fully loaded Rust | Δ |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `/dashboard` | 193 ms | 130 ms | -33 % | 347 ms | 260 ms | -25 % | 792 ms | 656 ms | -17 % |
| `/cashflow` | 189 ms | 144 ms | -24 % | 357 ms | 281 ms | -21 % | 748 ms | 515 ms | -31 % |
| `/forecast` | 447 ms | 363 ms | -19 % | 600 ms | 521 ms | -13 % | 1149 ms | 940 ms | -18 % |
| `/transactions` | 210 ms | 143 ms | -32 % | 363 ms | 290 ms | -20 % | 734 ms | 602 ms | -18 % |
| `/accounts` | 164 ms | 122 ms | -26 % | 287 ms | 256 ms | -11 % | 586 ms | 519 ms | -11 % |
| `/accounts/{account}` | 211 ms | 117 ms | -45 % | 365 ms | 253 ms | -31 % | 862 ms | 498 ms | -42 % |
| `/budgets` | 212 ms | 145 ms | -32 % | 361 ms | 240 ms | -34 % | 534 ms | 229 ms | -57 % |
| `/budgets/{budget}` | 298 ms | 145 ms | -51 % | 464 ms | 256 ms | -45 % | 729 ms | 238 ms | -67 % |
| `/settings/connections` | 173 ms | 124 ms | -28 % | 286 ms | 216 ms | -24 % | 415 ms | 209 ms | -50 % |
| `/settings/account` | 158 ms | 124 ms | -22 % | 273 ms | 216 ms | -21 % | 479 ms | 397 ms | -17 % |

Totals: server 2255 → 1557 ms (-31 %), fully loaded 7028 → 4803 ms (-32 %).

Measured on 2026-12-24 against production: PHP at whisper.money and the Rust beta at beta.whisper.money, on the same server and production database, logged in as the same real user. Headless Chromium loaded each page 5 times per backend after one warm-up load, alternating the backends; the table shows the median.

- **Server**: from sending the request to the first byte of the HTML (`responseStart - requestStart` in the navigation timing).
- **HTML ready**: `DOMContentLoaded`.
- **Fully loaded**: until the network is idle, including Inertia's deferred props.

Server and HTML ready are the fair columns. Compare "Fully loaded" with care: the beta is built without PostHog and Sentry in the browser, so it makes fewer third-party requests. PHP was also serving all the live traffic during the test, while the beta was idle.

## The database schema

The schema is a baseline dump, `database/schema/mysql-schema.sql` (embedded in the binary by
`src/app.rs`), plus the migrations in `database/migrations` for what comes after it (none yet). The dump
is the PHP app's last one.

**The `migrations` table.** The dump creates the tables, then inserts the names of the PHP app's
migrations into `migrations`:

- On a database with no recorded migrations (a new one, `migrate:fresh`, each test database), `migrate`
  loads the dump, then runs the migrations. The names the dump inserted have no file here:
  `migrate:status` counts them as squashed into the dump, and nothing tries to run them.
- On a database the PHP app migrated (production, an install that upgrades from 0.x), `migrate` sees
  recorded migrations, so it never loads the dump; with none pending it does nothing. A migration added
  later runs there and is recorded next to the old names, in a new batch.
- The dump starts each table with `DROP TABLE IF EXISTS`, and `migrate:fresh` drops every table
  first: never run `migrate:fresh` (nor `db:wipe`) against a database with data you want to keep.
  `tests/schema.rs` checks that `migrate` on a database the PHP app migrated changes nothing.

**Changing it.** A schema change is a migration in `database/migrations`, made with `make:migration`: its
name starts with a UTC timestamp, so it sorts after the names of the dump. The dump stays as it is: it is
the baseline every migration runs on.

## Test hooks

The `test-hooks` Cargo feature mounts `/_test/*` routes so the browser tests in `e2e/` (and some
Rust tests) can drive the server over HTTP. They let anyone log in as any user, so they are fenced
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

Times in responses are ISO 8601 in UTC with microseconds
(`2030-01-02T03:04:05.000000+00:00`). Times in requests may be any RFC 3339
time.

One server holds one clock, one cache and one set of fakes, and serves one test at a time: run one
Rust process per parallel worker. Between tests, a driver starts a new cookie jar (a guest
session) and calls `/_test/reset`.

### `GET /_test/health`

Whether the server is up, the application's current time, and who the session is logged in as.

```json
{ "status": "ok", "now": "2026-12-08T21:10:22.977942+00:00", "user_id": null }
```

`user_id` is the logged-in user's UUID, or `null` for a guest.

### `POST /_test/login-as`

Logs an existing `users` row in through the session guard. The response sets the session cookie: keep it
for the next requests.

```json
{ "user_id": "01a20ddd-b106-71e3-b27d-9f3405983c71" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "user_id": "<uuid>" }` |
| `404` | `{ "message": "No user with ID <uuid>." }` — no such row |
| `422` | `{ "message": "…", "errors": { "user_id": ["…"] } }` — `user_id` missing or not a UUID |

### `POST /_test/clock`

Stops the application's clock (`laravel::now()`) at a time, or lets it run again. Any offset is accepted;
the clock keeps the instant, in UTC. The clock stays where it is until the next call, across requests.

```json
{ "now": "2030-01-02T03:04:05+00:00" }
```

`{ "now": null }` (or `{}`) lets the clock run again.

| Status | Body |
| --- | --- |
| `200` | `{ "now": "<the application's time after the change>", "frozen": true \| false }` |
| `422` | `{ "message": "…", "errors": { "now": ["…"] } }` — `now` isn't an RFC 3339 time |

### `POST /_test/sql`

Seeds and reads the server's own database, for a driver without a MySQL client: the browser tests
in `e2e/`. `execute` runs statements separated by semicolons on one connection; `select` then
answers a query's rows. Both are optional.

```json
{ "execute": "INSERT INTO banks (id, name) VALUES (UUID(), 'BBVA')", "select": "SELECT name FROM banks" }
```

```json
{ "rows": [{ "name": "BBVA" }] }
```

Numbers come back as numbers; dates and decimals as text.

### `POST /_test/reset`

Starts a test from a clean slate, in one call: the clock runs again, the cache (and so the rate
limiter, which counts in it) is flushed, and every config override, mounted page, fake and HTTP stub is dropped,
so mail, jobs and outbound HTTP are sent for real again. No body. `health_check` is the health
check's path. Its responses can't carry the `x-parity-route` header, which names the route that
answered and which every other response of an app route carries.

| Status | Body |
| --- | --- |
| `200` | `{ "now": "<the application's time>", "health_check": "/up" }` |

### `POST /_test/config`

Overrides config keys for the rest of the test, given flat, in dot notation. Only the keys the
code reads (`parity::CONFIG_KEYS`) apply; the others are ignored, listed in the response and
logged.

```json
{ "app.name": "Parity", "subscriptions.enabled": false }
```

| Status | Body |
| --- | --- |
| `200` | `{ "applied": ["app.name"], "ignored": ["subscriptions.enabled"] }` |

### `POST /_test/session`

Puts keys in the session of the request's cookie, each whole and in the order given; `null` takes a
key out. Flashed data stays for the test's next request, and no language is stored.

```json
{ "auth": { "password_confirmed_at": 1798069483 }, "locale": "es" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "keys": ["auth", "locale"] }` |

### `POST /_test/rate-limits`

Sets rate limiter counters as the limiter keeps them: the hits under the key, and when the window ends
under `<key>:timer`. A key with no hits, or a window that is over, is taken out.

```json
{ "limits": [{ "key": "5f0e…", "hits": 5, "available_at": 1798069543 }] }
```

| Status | Body |
| --- | --- |
| `200` | `{ "limits": 1 }` |

### `POST /_test/pages`

Mounts the Inertia component `testing/<name>` with these props at `GET /testing/<name>`, behind a
login, until the next reset. It is no route of the app, so its responses carry no `x-parity-route`
header. It is for a browser test of the frontend that brings a page of its own.

```json
{ "name": "user-widgets", "props": { "widgets": [] } }
```

| Status | Body |
| --- | --- |
| `200` | `{ "path": "/testing/user-widgets" }` |

### `POST /_test/fake`

Records what the application sends, of these kinds, instead of sending it: `mail`, `notifications`,
`jobs` (pushed and dispatched jobs) or `events` (their listeners don't run). Faking a kind that is
already recording starts it over.

```json
{ "kinds": ["mail", "jobs"] }
```

| Status | Body |
| --- | --- |
| `200` | `{ "kinds": ["mail", "jobs"] }` |
| `422` | `{ "message": "…", "errors": { "kinds": ["…"] } }` — a kind it doesn't know |

### `GET /_test/captured/{kind}`

What the fake of a kind recorded, oldest first, as `{ "records": [...], "unrecognized": 0 }`. Each
record's `class` is the stored class name of its type (`PortOf::STORED_CLASS`, such as
`App\Mail\BankOutageEmail`), and it carries the type's fields as `payload`. `unrecognized` counts what the
fake recorded of types not listed in `src/test_hooks/captured.rs`, which can't be named:

| Kind | Record |
| --- | --- |
| `mail` | `{ "class", "to": […], "cc": […], "bcc": […], "subject", "queue": null \| "<queue>", "payload" }` (`queue` is `null` for mail sent straight away) |
| `notifications` | `{ "class", "to": […], "channels": ["mail"], "queued", "payload" }`, one per notifiable; `to` holds the mail addresses it reached |
| `jobs` | `{ "class", "connection", "queue", "payload" }` |
| `events` | `{ "class", "payload" }` |

| Status | Body |
| --- | --- |
| `200` | `{ "records": [...], "unrecognized": <count> }` |
| `404` | Not a kind |
| `409` | `{ "message": "…" }` — the test didn't fake that kind |

### `POST /_test/http-stubs`

Answers the application's outbound HTTP (`laravel::http::client`) with these stubs, tried in order,
in place of earlier ones. A `url` pattern matches anywhere in the URL, `*` matching anything. Each
response has a `status` (`200`), a `body` (`""`) and `headers` (`{}`), or is
`{ "connection_failed": true }`. With `"sequence": true` the stub answers with its responses in
turn, then with `when_empty`, or fails the request without it. A request no stub matches gets an
empty `200`, or fails with `"prevent_stray_requests": true`: either way it never reaches the
network.

```json
{
  "stubs": [
    { "url": "api.example.com/*", "responses": [{ "status": 201, "body": "{\"ok\":true}", "headers": { "Content-Type": "application/json" } }] },
    { "url": "*", "responses": [{ "status": 500 }, { "body": "retried" }], "sequence": true, "when_empty": { "status": 404 } }
  ],
  "prevent_stray_requests": true
}
```

| Status | Body |
| --- | --- |
| `200` | `{ "stubs": <how many> }` |

### `GET /_test/http-requests`

The outbound requests the stubs answered since the test started, oldest first: `[{ "method",
"url", "headers": { "<name>": "<value>" }, "body" }]`.

### `POST /_test/probe`

Sends one of everything the hooks record, so the hooks' own tests can check them: an email to
`probe@example.com`, a job, an event, a notification to the logged-in user (if any), and a `GET` to `url`
when given. The types are in `src/test_hooks/probe.rs`.

```json
{ "url": "https://api.example.com/users" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "outbound": null \| { "status": 201, "body": "…" } }` |
