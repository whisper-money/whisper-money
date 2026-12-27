# Whisper Money — Laravel for Rust

The backend of Whisper Money since `v1.0.0`, built with [Laravel for Rust](https://laravel.com/rust/docs/0.x)
(0.x, beta). It replaced the PHP app, which is still at the repository root until it's removed: same
MySQL database, same React frontend.

It implements everything the PHP app does but a few one-off and development commands; how production
moved to it is in [Cutover](#cutover).
What it implements is tracked with [parity markers](#parity-markers).

## How it fits in the repository

| What | Where |
| --- | --- |
| Cargo package (the workspace root) | `rust/` |
| Rust toolchain (pinned) | `rust/rust-toolchain.toml` |
| Inertia root view | `rust/resources/views/app.html` |
| React pages, Vite config, `public/` | The PHP app's, at the repository root (`APP_BASE_PATH=..`) |
| Database schema | `rust/database/schema/mysql-schema.sql`, Rust's own copy of the PHP app's dump ([The database schema](#the-database-schema)) |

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
`DB_USERNAME` and `DB_PASSWORD`, and `DB_CONNECTION`, which can only be `mysql` (or unset): Rust
refuses to start on another, where PHP would switch to it. `DATABASE_URL` (such as `mysql://root:secret@127.0.0.1/whisper_money`)
replaces them when set. `.env.example` keeps sessions in the `cookie` driver, the cache in memory
and the queue `sync`; production runs the queue and cache on the PHP app's tables
(`QUEUE_CONNECTION=database`, `CACHE_STORE=database`: [Queue and scheduler](#queue-and-scheduler)).

### Building the frontend without PHP

The pages import their URLs from `resources/js/{actions,routes,wayfinder}`, which Vite has
`wayfinder:generate` write before each build. That is the PHP app's command unless
`WAYFINDER_COMMAND` names Rust's, which needs no PHP and no database:

```sh
cargo build    # in rust/
cd ..
export WAYFINDER_COMMAND="env APP_BASE_PATH=. LOG_CHANNEL=stderr rust/target/debug/whisper-money wayfinder:generate"
bun run build
```

`LOG_CHANNEL` is there for the PHP app's `.env`, which the command reads at the root when there is
one: Rust refuses its `stack`.

It writes the files PHP writes for the app's routes, byte for byte but for the `@see` comments. The
pages know each route by the name and controller PHP gives it, which Rust's routes don't have, so
`resources/wayfinder/routes.txt` lists them. After changing the PHP app's routes, the models bound to
them or the Wayfinder package, run `php rust/scripts/wayfinder-routes.php`, which rewrites the list and
the hashes `tests/wayfinder.rs` checks; the `parity-schema` job fails when they are out of date. The list
is compiled in: rebuild after changing it.

The command fails when Rust lacks a route of the list, unless `NOT_IN_THE_TABLE`
(`src/services/wayfinder/routes.rs`) excuses it.

## Signing in

`src/http/handlers/auth` ports the Fortify routes the PHP app uses for signing in, out and up
(`/login`, `/logout`, `/register`), with the PHP app's `authenticateUsing`, `CreateNewUser`,
login and register responses, and the `auth`, `guest` and `throttle:login` middleware
(`src/http/middleware/auth.rs`). A user with confirmed two-factor authentication isn't signed
in: `login.id` and `login.remember` go in the session and the login redirects to
`/two-factor-challenge`, as Fortify does ([Two-factor authentication](#two-factor-authentication)).

What carries over from PHP and what doesn't, for the cutover:

- **Passwords** carry over: signing in verifies PHP's `$2y$` bcrypt hashes
  (`tests/hashing.rs`).
- **Sessions don't.** PHP keeps them PHP-serialized under `login_web_<sha1>`; Laravel for Rust keeps
  its own JSON session (`_auth.web`), in a cookie of another name (`whisper_money_session`, where
  PHP's is `whisper-money-session`). Neither reads the other's.
  Rust keeps them where `SESSION_DRIVER` says, `database` unless set:
  - **`database`** shares PHP's `sessions` table as it is, `last_activity` in Unix seconds included
    (`src/support/php_sessions.rs`), so there is no migration. Its payloads start with `rust:`, and it
    takes a row without that for no session at all. Either app's cleanup deletes the expired rows of
    both, by its own `SESSION_LIFETIME`: keep it the same in the two.
  - **`redis`** keeps each session at `<REDIS_PREFIX>rust-session:<id>`, beside PHP's
    `<REDIS_PREFIX><CACHE_PREFIX><id>`, in the connection `SESSION_CONNECTION` names (the default one,
    database `REDIS_DB`), and Redis expires it after `SESSION_LIFETIME` idle minutes
    (`src/support/redis_sessions.rs`). It reads PHP's `REDIS_*` variables (`src/config/redis.rs`).
    Production runs it, as PHP does: the nightly `mysqldump` locks the tables for minutes, and every
    request saves its session at the end. It needs a Redis the Rust container reaches: the PHP
    image runs its own on `127.0.0.1`, which isn't Rust's. The image checks it before serving
    (`session:check`). Other requests still write MySQL (rate limits in the `cache` table, `users`),
    so back up with `mysqldump --single-transaction` too.

  Either way, leave `SESSION_COOKIE` unset, which would give both cookies one name.
- **Remember-me cookies** carry over. PHP's is `remember_web_<sha1>` holding `id|token|password hash`;
  Laravel for Rust's is `remember_web` holding JSON. A guest who brings PHP's is checked as PHP's
  `SessionGuard` does, signed in and given Rust's in its place
  (`src/http/middleware/php_remember_cookie.rs`), which needs PHP's `APP_KEY` as PHP has it,
  `base64:` included. The trade is one way: going back to PHP signs them out.

So at the cutover only those who didn't tick "remember me" sign in again, once. Remove the
middleware 400 days after it, when the last of PHP's cookies has expired.

As in PHP, changing the password leaves the other devices' sessions signed in and ends their
remember cookies (`src/http/session_users.rs`).

### Two-factor authentication

Fortify's two-factor routes are ported as the PHP app configures them (`confirm` and
`confirmPassword` on): the challenge that finishes a login (`/two-factor-challenge`, behind
`guest` and `throttle:two-factor`, five attempts a minute per `login.id`), the `/user/two-factor-*`
endpoints the settings page calls and the `settings/two-factor` page, all behind `auth` and
`password.confirm`. The handlers are in `src/http/handlers/auth` and `src/http/handlers/settings`,
the actions in `src/actions/two_factor.rs`, and the TOTP and QR code in `src/totp.rs`.

Two-factor carries over in both directions, so nobody sets it up again at the cutover:

- **The columns are Fortify's.** `two_factor_secret` holds the base32 secret and
  `two_factor_recovery_codes` the JSON list of eight codes (`Str::random(10).'-'.Str::random(10)`),
  each encrypted with PHP's `encrypt()`, which serializes the value first
  (`support::crypt::{encrypt,decrypt}_serialized`). `two_factor_confirmed_at` marks it on.
- **The codes are Google2FA's**: RFC 6238 with HMAC-SHA1, 6 digits, 30-second steps, accepted one
  step either side, 16-character secrets. `tests/two_factor_challenge.rs` checks Rust's codes
  against the ones PHP's Google2FA computes for a PHP-encrypted secret.
- **A code is accepted once**, as Fortify's provider does it: the step it was accepted at is kept
  in the cache for a minute under `fortify.2fa_codes.<md5 of the code>`. That cache is Rust's own,
  so a code used on PHP just before the cutover could be used again on Rust within that minute.
- **The QR code** encodes the same `otpauth://` URL as Fortify's; its SVG markup differs from
  BaconQrCode's (one path, same size and colours).

### OAuth access tokens

Apps that sign in with OAuth (Claude, ChatGPT, API clients) keep their tokens across the cutover:
Rust reads Passport's tables (`oauth_access_tokens`, `oauth_clients`) and verifies its tokens, RS256
JWTs, with the same key: `PASSPORT_PUBLIC_KEY` or `storage/oauth-public.key` under `APP_BASE_PATH`.
Both backends must have the same key pair, or every token is refused. The key is read when a token
arrives, not at boot, and one that can't be read is a `500` for OAuth clients only: before the
cutover, check that the Rust process can read it (`docker/entrypoint.sh` leaves the file with mode
`600`) by calling `/api/v1` with a live OAuth token. `src/services/oauth/` holds the
code, and `tests/oauth_access_tokens_parity.rs` checks it against tokens Passport minted.

A token with `api:use` alone opens `/api/v1`, and one with `mcp:use` opens `/mcp/oauth` (see "MCP
server"). The discovery documents
(`/.well-known/oauth-*`) are served, and apps register themselves at `/oauth/register`, whose allowlist
of redirect hosts is in `src/services/oauth/registration.rs`: a host added to `mcp.redirect_domains`
in `config/mcp.php` before the cutover has to be added there too.
Without a bearer token, `/mcp/oauth` also takes the `laravel_token` cookie `/oauth/token/refresh`
sets, with its CSRF token; `/api/v1` refuses it, as PHP's does.

`/oauth/authorize` and `/oauth/token` issue codes and tokens in Passport's own format, so a code or
a refresh token from one backend works on the other. That takes the same private key
(`PASSPORT_PRIVATE_KEY`, which holds the key itself, or `storage/oauth-private.key`) and the same
`APP_KEY`, which encrypts both. Before the cutover, check them too, by refreshing on Rust's
`/oauth/token` a token PHP issued: a wrong key only shows when an app connects or refreshes.
A consent screen left open across the cutover has to be opened again: the pending request lives in
the session, which each backend writes its own way. `tests/oauth_server_parity.rs` replays what PHP
answered to random requests (`tests/fixtures/oauth-server-by-php.php` writes them), and checks that
Rust writes the same bytes as PHP for the same payload.

## MCP server

`src/mcp/` is the server AI assistants connect to, ported from laravel/mcp and `app/Mcp`: `/mcp` takes
a personal access token with `mcp:read` and `/mcp/oauth` an OAuth one. `message.rs` reads a JSON-RPC
message, `mod.rs` answers each method, `tool.rs` holds the gates every tool shares and `tools/` the
tools. The instructions the assistant reads are `resources/mcp/instructions.md`, a copy of the
`#[Instructions]` of `WhisperMoneyServer`: change both until the cutover.

Every tool is ported, and so is the `ui://whisper-money/widget-preview` resource, the page chat
clients draw a widget in after `create_widget`, `update_widget` and `get_widget`. The MCP traffic still
goes to PHP, and moves with the domain at the [cutover](#5-full-switch). What the widget tools need:

- The preview is PHP's build, `public/build/widget-preview` under `APP_BASE_PATH` (`bun run build`).
  Without it the page says the preview is not available, and `render_widget` answers an error of ours.
- `render_widget` runs `scripts/render-widget.mjs` in headless Chromium, as the cards do
  (`src/services/browser.rs`, `MONTHLY_SUMMARY_NODE_BINARY`): one render at a time per user, and
  `WIDGETS_RENDER_CONCURRENCY` in all.
- `get_widget_sdk` reads its lists from `resources/js/widgets/*.json` as it is compiled, and its prose
  from `resources/mcp/widget-sdk.json`, a copy of the one in `WidgetSdkReference`: change both until the
  cutover. `resources/mcp/mcp-sdk.min.js` is a copy of laravel/mcp's.

`tests/mcp_parity.rs` replays the random messages PHP answered (`tests/fixtures/mcp-by-php.php`
writes them), whole and spoiled, of both protocol generations.
`tests/mcp_read_tools_parity.rs` does the same with the tools that work out a figure, over whole
random accounts (`tests/fixtures/mcp-read-tools-by-php.php`). They share their services with the web
screens and `/api/v1`, and only `get_forecast` needs the user's `Forecast` flag.
`tests/mcp_write_tools_parity.rs` does it with the tools that write, and compares the rows each call
leaves too (`tests/fixtures/mcp-write-tools-by-php.php`). They write through the functions of the
`/api/v1` handlers. `tests/fixtures/mcp-dashboard-tools-by-php.php` writes the calls of the dashboard and
widget tools, with Bun answering as it answered PHP and a stand-in of the browser (it needs Node). A write tool
needs a token with `mcp:write`, or any OAuth one.

## Exchange rates

`src/services/exchange_rates.rs` converts money between currencies as `ExchangeRateService`
does: a day's rates come from `exchange_rates`, and a day the table doesn't hold yet is fetched
from the free currency API (`src/services/currency_api.rs`, `CurrencyConversionService`: jsDelivr,
then the Cloudflare Pages mirror, walking back up to a week) and stored there, in the same
`{"eur": 0.92, …}` shape. `GET /api/exchange-rate` and `POST /api/converted-amounts` serve the
transaction modal and the transactions table. Amounts round as PHP 8.4's `round()` does, which
differs from Rust's `f64::round` above 2^52; `tests/exchange_rates.rs` checks a few hundred random
conversions against the ones PHP computes (`tests/fixtures/conversions-by-php.php` generates them).

For the cutover: the rows of `exchange_rates` carry over, the API answers cached under
`currency-rates:*` don't (each app has its own cache), so the first lookups of a day missing from
the table fetch it again.

## AI

laravel/ai has no Rust equivalent, so `src/services/ai/client.rs` is a thin client over
`laravel::http::client` that sends what an agent's `prompt()` sends through the laravel/ai driver
the feature's `*_PROVIDER` names (`src/services/ai/client/drivers.rs`):

- `gemini`, the default: `POST {GEMINI_URL}/interactions` with `x-goog-api-key: {GEMINI_API_KEY}`.
- `ollama`, for fully local models: `POST {OLLAMA_URL}/api/chat`, the schema both as `format` and
  spelled out in the system message, with `OLLAMA_API_KEY` as a bearer token when set.
- `openai-compatible` (LM Studio, vLLM, a gateway…): `POST {OPENAI_COMPATIBLE_URL}/chat/completions`
  with a `json_schema` response format, `OPENAI_COMPATIBLE_API_KEY` as a bearer token when set; no
  URL fails before anything is sent.

Each sends the agent's instructions, the user message and its JSON schema, encoded byte for byte as
PHP's `json_encode` writes them (`src/support/php_json.rs`), the agent's timeout (60 seconds by
default), one more try after a `Retry-After` of ten seconds or less on a 429 or an overloaded answer,
and laravel/ai's error classes (`AiError`, whose `is_transient()` is its `FailoverableException`).
laravel/ai's other drivers (OpenAI's Responses API, Anthropic, …) fail without a request.

No test reaches a real provider. `tests/ai_client.rs` replays `tests/fixtures/ai-prompts-by-php.json`,
which `tests/fixtures/ai-prompts-by-php.php` generates by prompting the agents through PHP, on each of
the three providers, against `Http::fake()` answers: the bytes each side sends and what each reads
from the answers must match.
The gates (`src/services/ai/gate.rs`) and the AI consent (`User::record_ai_consent` and friends,
`POST|DELETE /ai/consent`) decide who the AI works for. A user correcting a category the AI or one
of its rules gave is learned as a rule (`src/services/ai/override_handler.rs` and `rule_learner.rs`,
on `PATCH /transactions/{transaction}` and `PATCH /transactions/bulk`).
`tests/ai_rule_learning_parity.rs` replays the random users' labels, rule runs and corrections
`tests/fixtures/ai-rule-learning-by-php.php` put through PHP, and compares the rules, transactions
and corrections each step leaves. The categorization itself (`src/services/ai/categorization.rs`,
Gemini's agent or TypeSafe's Jev in `jev.rs` by `AI_CATEGORIZATION_JEV_RATIO`, over the leaf
categories `catalog.rs` lists) runs on a new transaction, after an import, at the end of
onboarding, in the consent backfill, on `ai:categorize-backfill` and in the retry a transient
failure schedules; `tests/ai_categorization.rs` fakes both providers.
`tests/ai_categorization_parity.rs` replays what `tests/fixtures/ai-categorization-by-php.php` put
random users through in PHP, each request answered as PHP's fake answered the same bytes, and
compares the outcomes, the retries, the requests and the rows each step leaves.
Rule suggestions (`src/services/ai/rule_suggestions/`) fold a user's uncategorized transactions
into merchant and description groups, ask the model for a rule per group in batches, and keep the
suggestions whose token matches enough of those transactions without matching too many, in a
category of the right direction (`GenerateRuleSuggestionsJob`, `ai:suggest-rules`). The aggregator
reads PHP's unordered query, so the order of its groups and samples is MySQL's.
`tests/ai_rule_suggestions_parity.rs` replays the availability, the groups and the whole runs
`tests/fixtures/ai-rule-suggestions-by-php.php` put random users through, with every request
answered as PHP's fake answered it, and compares the runs and suggestions they leave; a failed run
keeps laravel/ai's message word for word.

The review (`/ai/rule-suggestions`: show, generate, preview, accept) groups a completed run's
pending suggestions into one card per target category, previews what a card's values would file,
and turns the accepted cards into one OR rule each, the narrower ones first, filing the matches
right away while the user is onboarding. Its two form requests keep Laravel's messages, rule order
and quirks (`exists` skipped once `string` failed, a scalar `suggestions` checked as a list of one),
and an `abort()` answers with an empty message, as PHP's does.
`tests/ai_rule_suggestion_review_parity.rs` makes the requests
`tests/fixtures/ai-rule-suggestion-review-by-php.php` made of random users, malformed ones
included, and compares every response and the rules, categories, transactions and suggestions they
leave. Import mapping and summaries come in the following D5 parts.

`stats:ai-cohort-report` posts the weekly cohorts of users eligible for the AI suggestions to the
admin Discord (`src/services/discord.rs`, which trims embed text to Discord's limits as PHP does),
opened by a short summary the model writes from this run's figures and the previous run's
(`src/services/ai/report_summarizer.rs`). The previous figures are kept in the cache, which PHP and
Rust don't share, so the first Rust run after the switch has no baseline and the
summary describes the figures alone. Any model failure leaves the summary out, never the report.
`tests/ai_cohort_report_parity.rs` runs the command over the random signups
`tests/fixtures/ai-cohort-report-by-php.php` made and compares the prompt byte for byte, the Discord
post as JSON and the baseline left behind.

`ai:categorization-eval` (`src/services/ai/evaluation.rs`) sends a sample of the transactions
consenting users categorized by hand to Gemini, Jev or both, never writing a prediction, and prints
each backend's accuracy, calibration, token counts, cost and latency, with a CSV of every row on
the local disk. The token counts come from each response's usage, metered per run by
`src/services/ai/usage.rs`. `tests/ai_categorization_eval_parity.rs` replays the ledgers
`tests/fixtures/ai-categorization-eval-by-php.php` evaluated in PHP and compares the requests, the
CSV, the exit code and the printed figures. The sample is drawn `ORDER BY RAND(seed)`, which numbers
the rows in the order MySQL's plan reads them, so a seed picks the same rows only while the plan
holds, in either backend: the fixture never caps the sample, and the order is then moot.

## Queue and scheduler

The queue and the cache run on the PHP app's tables, so production can switch from one backend to
the other without a migration:

- **The `database` queue connection** (`src/queue/php_database.rs`) keeps jobs in `jobs` as
  `DatabaseQueue` does (`available_at`, `reserved_at`, `created_at` in Unix seconds, `attempts`), reads
  `DB_QUEUE_CONNECTION`, `DB_QUEUE_TABLE`, `DB_QUEUE` and `DB_QUEUE_RETRY_AFTER` (900 seconds), and
  Rust's own `DB_QUEUE_PREFIX` ([Beside PHP](../docker/rust/README.md#beside-php-on-its-database)), and
  records a job that failed for good in `failed_jobs` with PHP's columns: the payload's id as `uuid`,
  `connection`, `queue`, `payload`, the error as `exception`. The framework's own `database` driver
  and failed-jobs store expect other columns, so they're replaced (`src/config/queue.rs`). A
  reservation lapses after `retry_after`, as in PHP; Rust's worker also renews it while the job runs,
  so a long job is never handed to a second worker.
- **The `database` cache store** (`src/support/php_cache.rs`) keeps values in `cache` and locks in
  `cache_locks` with PHP's `int` expirations. Every lock the queue and scheduler take lives there:
  overlap locks, unique-job locks, rate limits and `queue:restart` signals, shared by every process.
  Values don't carry over between the backends (PHP `serialize()`s them, Rust writes JSON); locks do,
  with the same `CACHE_PREFIX`, which [production](#cutover) doesn't use.
  A value both backends share goes through `PhpValues`, which keeps PHP's serialization: the
  Stripe price ids under `stripe_price_id:*` that checkout and `email:update` cache for an hour, the
  `stripe_lookup_keys_by_price_id` map that tells which tier a subscriber pays, cached for a day,
  the landing page's banks (`popular-banks`), also for a day, the recurring charges worked out for a
  user and space (`forecast:recurring-charges:v2:*`), for three days, the two figures of the
  trial-ending banner (`upcoming-charge:*`, `trial-progress:*`), and the Stripe events already announced on
  Discord (`discord:stripe-event:*`) or answered with an email (`trial-ending:stripe-event:*`,
  `annual-renewal:stripe-event:*`, `subscription-cancelled:user:*`).
  They are shared only while PHP's `CACHE_STORE` is `database` too and both have the same
  `CACHE_PREFIX`. In production they don't ([Cutover](#cutover)), because any other key both use
  breaks the one that reads it. So PHP's `stripe:sync-prices` doesn't clear Rust's map, which can miss
  a new price for up to a day.
- **Job middleware** (`src/queue/middleware.rs`), with PHP's lock keys: `RateLimited`
  (`rate_limited_emails()` is the `emails` limiter, 10 a second, `releaseAfter(1)`),
  `WithoutOverlapping` (`laravel-queue-overlap:<class>:<key>`, `release_after`, `expire_after`) and
  `ShouldBeUnique` (`dispatch_unique` takes `laravel_unique_job:<class>:<uniqueId>` for `$uniqueFor`
  and skips the dispatch when it's held; `ReleaseUniqueLock` frees it after a successful run and
  `release_unique_lock` in the job's `failed` hook). The app's jobs use no other middleware. Keys
  carry PHP's prefix (`CACHE_PREFIX`, or `Str::slug(APP_NAME)` and `-cache-`), so a lock one backend
  holds blocks the other while both have the same prefix. As in PHP, a run cut short by its timeout leaves its overlap lock until
  `expire_after`, so give `expire_after` a little more than the job's timeout (as
  `RebuildCatchAllBudgetPeriods`' 600 seconds does); `ReleaseUniqueLock` must wrap any middleware
  that may release the job (such as `RateLimited`), or it would free the lock of a job still queued.
- **Tries.** PHP's workers pass `--tries` to jobs that don't declare `$tries`; Rust's worker has no
  such option, so a ported job declares `#[job(tries = …)]`, and a queued listener
  `#[listener(queued, tries = …)]`, with `queue::worker_tries` of its queue
  (`emails` 5, `cards` 1, the others 3): a job that declares none gets one attempt. The default
  `timeout` (60 seconds) and backoff (none) are PHP's worker defaults too. `tests/queue.rs` checks both against `docker/supervisor/supervisord.conf`.
- **Mail** (`src/mail/`, `src/config/mail.rs`). The default mailer is `guarded`: it drops suppressed
  recipients (`DropSuppressedRecipients`) and the names too long for SES
  (`DropOverlongRecipientNames`), waits for the `emails` limiter (10 a second) and hands the message to
  `MAIL_MAILER` (`ses` by default; `smtp`, `resend`, `log`, `array`, `failover`).
  Markdown mails render PHP's layout and theme byte for byte (`src/mail/markdown.rs`,
  `inline_css.rs`, checked against `tests/fixtures/mails-by-php.json`). The framework's queued-mail
  job has fixed tries (3, backing off 10 seconds then a minute), not the `emails` queue's 5.

### Running the workers and the scheduler

The binary runs the same workers as `docker/supervisor/supervisord.conf` (`docker/rust/supervisord.conf`
in the image, [The production image](../docker/rust/README.md)), with `QUEUE_CONNECTION=database` and `CACHE_STORE=database`:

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

### Queue cutover

A row PHP queued holds a PHP-serialized job, which the Rust worker can't run, and a row Rust queued
holds JSON, which PHP's worker can't. The Rust worker doesn't drop a PHP row: it moves it to
`failed_jobs` with an `exception` starting with `Queued by the PHP app (<class>)` and reports it.

So each app runs its own rows until none are left: [Cutover](#cutover) has the steps. If a
`failed_jobs` row says `Queued by the PHP app`, run its work again from Rust (the command or action that
queues it), never with `queue:retry`.

Rust's `queue:failed`, `queue:retry`, `queue:forget` and `queue:flush` (`src/console/failed_jobs.rs`)
work over PHP's `failed_jobs` columns and answer as PHP's do, for the rows of both backends, except
that `queue:retry` leaves a row PHP queued where it is, says so and exits with 1, as no Rust worker
can run it. PHP's `queue:retry` has no such guard: don't give it a Rust row. `--range` isn't ported: it
picks numeric ids, and failed jobs go by their `uuid`.

Job batches (`job_batches`) aren't used by the PHP app, and the framework's batch tables differ from
PHP's, so there are none in Rust either.

### The schedule

`routes/console.php` has 29 entries. An entry is ported with the command it runs, in the task that
ports the command, as `src/console.rs` shows: `in_timezone(command(schedule, "…"), "0 4 * * *",
MADRID)` for `->dailyAt('04:00')->timezone('Europe/Madrid')` (the framework evaluates schedules in UTC
only), `without_overlapping_for(60.minutes())` for `->withoutOverlapping(60)`, and the PHP `->when()`
guards as `when` filters. `budgets:generate-periods`, `savings-goals:generate-periods` and `forecast:refresh` (hourly,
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
09:00 Madrid) are ported: every entry is.

PHP's `lastDayOfMonth('18:00')` writes the current month's last day into the expression each time
`schedule:run` reads the schedule (`0 18 31 * *` in December); Rust's `last_day_of_month("18:00")`
is due on the same days.

Every entry has `on_one_runner` (Laravel's `onOneServer`), which PHP's don't: a deploy keeps the old
worker running until the new one is healthy, so for a moment there are two schedulers. The first to reach
a due task claims that minute in `cache_locks`, and the other skips it; `cache:prune` (daily, 03:35 UTC,
Rust's only) deletes the old claims. It holds for two workers that both make claims, with the same
`CACHE_PREFIX` and the same command line and time for the task: an image from before the claims, or a
deploy that changes any of these, can still run it twice. A task cut off by the deploy isn't run again by
the other. Before running `real-estate:apply-revaluation` by hand, check what it did: it revalues again
the properties it had finished.

## Sentry and logs

With `APP_ENV=production` and a DSN (`SENTRY_LARAVEL_DSN`, or `SENTRY_DSN`), errors, log lines and
traces go to Sentry (`src/services/error_tracking.rs`), as from PHP: each failed attempt of a job,
the user's id and email, the request without its cookies, and the tags and context the bank
sync and import jobs set. It reads PHP's `SENTRY_RELEASE`, `SENTRY_ENVIRONMENT`,
`SENTRY_SAMPLE_RATE`, `SENTRY_TRACES_SAMPLE_RATE` and `SENTRY_ENABLE_LOGS`. What differs:

- issues start afresh: an error's type and stack are Rust's, and it is always marked unhandled;
- the request's body is left out: PHP sends it (up to 10 kB), with whatever the user typed in it;
- a trace is named with its method too (`GET /accounts/{account}`) and doesn't continue the one of an
  incoming `sentry-trace` header;
- breadcrumbs, feature flags and profiles are not sent, and `SENTRY_PROFILES_SAMPLE_RATE` and the
  `SENTRY_BREADCRUMBS_*` and `SENTRY_TRACE_*` switches do nothing;
- a trace carries its request and its job's tags, but not the user, and requests that match no route
  are traced too (the SDK decides before routing), so scanners count against the traces quota;
- `SENTRY_ENABLE_LOGS` alone turns the log lines on, from `LOG_LEVEL` up but never below `info`;
  PHP also needs `sentry_logs` in `LOG_STACK`.

In place of profiles, each request's and job's trace carries the memory it took, in bytes
(`src/services/memory_usage.rs`): `memory.allocated_bytes`, all it allocated (a `Vec` that grows
counts each block it moved to, so this is churn, not what it held), and `memory.peak_bytes`, the
most it held at once over what it started with. Sort by them in the trace explorer
(`p95(memory.peak_bytes)` by `transaction`). They count what the request's or job's tasks allocate
and free, those spawned with its span included, but not child processes (Chromium), nor Tokio work
spawned without its span; memory one task allocates and another frees counts where it is freed.

`LOG_CHANNEL` has to be `stderr` (the image's) or `daily`: the framework refuses to start with PHP's
`stack`, and doesn't read `LOG_STACK`.

## Cutover

How production went from the PHP image to the Rust one (F4), on 2026-12-27. The steps go in order, and each one can
be undone. The commands say `<php>` and `<rust>` for the containers; what the image needs is in
[The production image](../docker/rust/README.md).

Both apps run at once, on the same database and storage volume, during the beta and again for a few
days after the switch. That is safe only with these two variables on **every** Rust container, from
the beta on:

```sh
DB_QUEUE_PREFIX=rust-
CACHE_PREFIX=rust-cache-
```

- Without the first, each app's workers take the other's jobs and fail them.
- Without the second, when PHP's `CACHE_STORE` is `database` too, each app finds the other's cached
  values under its own keys and can't read them: PHP answers `500`, and so does Rust in places (the
  currency rates). The price is that locks, rate limits and "already sent" marks aren't shared either.

Neither is temporary: keep both after the switch. Changing the queue's strands the jobs that have it.

Stop every container of either app with `docker stop -t 3600`, or as long in the platform's settings:
its workers finish their job first. Docker's ten seconds cut the job off, and it may run twice.

### 1. Rehearse on a copy of production

`rust/scripts/f4-local-rehearsal.sh` ([Rehearsing](../docker/rust/README.md#rehearsing-on-a-copy-of-a-database)).
Go on once it passes and the main screens show the right figures for a few real accounts.

### 2. Beta host

A Rust container beside PHP, on a host of its own, for the people testing it. PHP keeps the domain, the
schedule, the migrations and Stripe's webhooks.

1. `git log origin/v1.x..origin/main` is empty: everything PHP has in production is in `v1.x`.
2. Take the image CI published for that commit (`.github/workflows/rust-image.yml`):
   `ghcr.io/whisper-money/whisper-money:rust-<first 7 characters of the commit>`, for `linux/amd64`.
   Pin that tag: `rust` moves with every push to `v1.x`, and `latest` and `production` with every
   push to `main`.
   A commit pushed over before its build ended has none: use the newer one.
3. Start it with PHP's storage volume at `/app/storage` and PHP's variables, `APP_KEY` and
   `PASSPORT_*` included, except:

   | Variable | Value | Why |
   | --- | --- | --- |
   | `DB_QUEUE_PREFIX`, `CACHE_PREFIX` | As above | |
   | `LOG_CHANNEL`, `CACHE_STORE` | Unset, or [Rust's](../docker/rust/README.md#settings) | It doesn't start with PHP's. |
   | `SESSION_DRIVER` | `redis` | Out of MySQL, where a backup's locks would hold up every request ([Signing in](#signing-in)). Needs `REDIS_HOST` (or `REDIS_URL`) and `REDIS_PASSWORD` of a Redis this container reaches, not the PHP image's own. `database`, PHP's table, works too. `SESSION_LIFETIME` stays PHP's. |
   | `RUN_MIGRATIONS`, `RUN_SCHEDULER` | `false` | They're PHP's until the switch. |
   | `APP_URL` | `https://<beta host>` | Any host but this one and its subdomains gets a `400`. The links in mails sent from the beta go to the beta. |
   | `SESSION_DOMAIN` | Unset | With a domain both hosts share, each app overwrites the other's `XSRF-TOKEN` cookie. If PHP's covers the beta host, use another domain. |
   | `REGISTRATION_ENABLED` | `false` | New users stay on PHP. |
   | `SENTRY_ENVIRONMENT` | `beta` | Tells its errors apart. |

   Leave `ENABLEBANKING_REDIRECT_URL` as it is: the bank sends the user back to PHP, which finds the
   connection by its state token and finishes it.
4. The app has no list of who may use the beta: any user can sign in there. To limit it, do it in the
   proxy.
5. Check it:
   - `docker exec <rust> supervisorctl status`: `server`, `inertia-ssr` and the six workers `RUNNING`,
     `scheduler` `STOPPED`;
   - sign in with a password and with two-factor, and compare the dashboard, accounts and
     transactions with PHP's;
   - call `/api/v1` with a live OAuth token, and refresh on `/oauth/token` one that PHP issued
     ([OAuth access tokens](#oauth-access-tokens)): this proves the keys and `APP_KEY`;
   - do something that queues a job (a budget with history), and see it finish.

Watch Sentry, and `docker exec <rust> whisper-money queue:failed`.

**To go back**: remove the host from the proxy. Once
`SELECT COUNT(*) FROM jobs WHERE queue LIKE 'rust-%'` is 0, stop the container. PHP reads everything
the beta wrote.

### 3. Jobs of the beta's users

What a user does on the beta queues its jobs on Rust: imports, budgets, categorization, mails. That
needs nothing more.

**Scheduled work can't be moved user by user.** PHP's scheduler goes over every user, and nothing in
either app leaves some of them to the other. To try Rust's on one user, run by hand the commands that
take `--user`:

```sh
docker exec -u www-data <rust> whisper-money banking:sync --user=<email>
docker exec -u www-data <rust> whisper-money achievements:sweep --user=<email>
```

PHP still runs its own for that user, and the two don't share locks: keep away from PHP's `banking:sync`
(every six hours, at 00, 06, 12 and 18 UTC), or both may sync a connection at once. Don't run by hand
the commands that mail every user: PHP sends those too.

The whole schedule, and Stripe's and SES's webhooks, can move to `wm-rust-worker` before the domain does,
and back: [Where background work runs](../docker/rust/README.md#where-background-work-runs) has the steps.

### 4. One-off backfills to run in PHP before the cutover

Three PHP commands bring old rows in line with a change that shipped. Both backends write new rows
that way, so Rust doesn't have them (`parity/out-of-scope.json`): run each in PHP against
production before the switch. Run it with `--dry-run -v` first, then without, then dry-run again.

- `php artisan banking:backfill-ibans` fills `accounts.iban` for Enable Banking accounts that lack
  it, with one Enable Banking request per account (the dry run makes them too). It's done when the
  last line says `updated for 0 account(s)` and `Failed: 0`. Any `Failed`, a 429 or a timeout for
  instance, exits 1: run it again. Accounts whose bank sends no IBAN, or whose session expired, are
  skipped and still show as missing; connecting or reconnecting a bank fills the IBAN in both
  backends.
- `php artisan banking:backfill-descriptions` strips the ISO 20022 remittance tag from imported
  descriptions (the transaction keeps `original_description`) and rewrites the automation rules
  that match on it, without keeping the old rule: back up `automation_rules` first. The bank sync
  formats new descriptions in both (`TransactionDescriptionFormatter`,
  `src/services/banking/transaction_description.rs`).
- `php artisan pricing:backfill-latam-price-arm` puts the existing non-paying users in Latin
  America on the `latam` price, once, when that price is switched on: skip it if it already ran at
  that launch, since a second run also moves the users whose trial or subscription ended since then.
  It refuses to write unless `SUBSCRIPTION_LATAM_PRICING` is on, and with it on, sign-up sets the
  price for new users in both (`CreateNewUser::priceArm()`, `src/actions/create_new_user.rs`). If
  the price is switched on only after the cutover, port this command first.

### 5. Full switch

The domain moves to Rust, with no maintenance window. PHP stays behind with no traffic, running only
the jobs it had queued: Rust can't run them, and some wait for days (the onboarding emails, up to five;
a batched `email:update`, longer).

**Before the day:**

- Repeat steps 2.1 and 2.2, and run the beta on that same image.
- Both apps have the same schedule: compare the commands of `whisper-money schedule:list` and
  `php artisan schedule:list` (not the times: Rust checks Madrid's hour apart, so its list doesn't show
  it). Work missing from Rust's would silently stop.
- The [backfills](#4-one-off-backfills-to-run-in-php-before-the-cutover) are done.
- `config/mcp.php`'s `redirect_domains` are in `src/services/oauth/registration.rs` too.
- Write down the PHP image's tag and variables: the rollback needs both.
- Tell users that those who didn't tick "remember me" will have to sign in again once
  ([Signing in](#signing-in)).

**The day**, between 11:05 and 11:55 in Madrid, when nothing but `newsletters:send-scheduled` is due:

1. Back up the database.
2. Stop PHP's scheduler:

   ```sh
   docker exec <php> supervisorctl -c /etc/supervisor/conf.d/supervisord.conf stop scheduler
   ```

   It comes back if the container restarts: don't deploy or restart PHP until step 5.
3. Stop the beta's container: it reads the same queues, and would mail production's users links to the
   beta. Then start the Rust container for the domain: the beta's settings, with production's `APP_URL`,
   `SESSION_DOMAIN`, `REGISTRATION_ENABLED` and `SENTRY_ENVIRONMENT`, and without `RUN_MIGRATIONS` and
   `RUN_SCHEDULER`, so it migrates (which changes nothing) and runs the schedule.
4. Point the domain at it in the proxy. Check `/up`, a sign-in, `/api/v1` and `/mcp/oauth` with a live
   token, and in Stripe's dashboard that the next webhooks get a `200`.
5. Replace the PHP container with three that only run what it left queued. They have the same image,
   variables and volume, except `CACHE_STORE=database` (the image's Redis doesn't run in them) and no
   health check (they serve no web). They restart on their own, and each runs, as `www-data`, one of
   these commands instead of the image's:

   ```sh
   php artisan queue:work database --queue=emails --sleep=1 --tries=5 --max-time=3600
   php artisan queue:work database --queue=budgets,default,ai --sleep=3 --tries=3 --max-time=3600
   php artisan queue:work database --queue=cards --sleep=5 --tries=1 --max-time=3600
   ```

   Never put PHP in maintenance (`artisan down`) for this: its workers stop taking jobs.
6. When this is empty, remove them:

   ```sql
   SELECT queue, COUNT(*), FROM_UNIXTIME(MAX(available_at)) FROM jobs
   WHERE queue NOT LIKE 'rust-%' GROUP BY queue;
   ```

   First look at PHP's `queue:failed`, and retry what should still run with `queue:retry <uuid>`. Never
   `queue:retry all`: the table has Rust's rows too.

For the first day, watch Sentry, `queue:failed`, and that the hourly and morning commands ran.

### Rolling back

Rust writes what PHP reads, so there is no data to restore: the backup is for a disaster. That holds
while Rust has no migrations of its own, so **add none until rolling back is ruled out**.

Unless it's urgent, do it in the same hour as the switch. Otherwise, run by hand what was due while
neither scheduler was running.

1. Stop Rust's scheduler, `docker exec <rust> supervisorctl stop scheduler`, so the two never run at
   once. It comes back if the container restarts: set `RUN_SCHEDULER=false` too if it has to.
2. Start the PHP image with the tag and variables written down; its workers and scheduler start with
   it. Remove the three containers of step 5, if they're still there.
3. `docker exec -u www-data <php> php artisan cache:clear`: what PHP had cached is from before the
   switch, and some of it (the recurring charges) lasts three days.
4. Point the domain back at PHP, and check it as in step 4.
5. Leave the Rust container up, without traffic or scheduler, until
   `SELECT COUNT(*) FROM jobs WHERE queue LIKE 'rust-%'` is 0 (up to five days, for new sign-ups).
   PHP can't run those rows.

Users sign in again. OAuth tokens, two-factor and passwords go on working.

### After it

Once the PHP containers are gone and rolling back is ruled out, let Rust own the schema
([The database schema](#the-database-schema)).

## Parity markers

`parity/inventory.json` (generated by `php artisan parity:inventory` at the repository root) lists
everything the PHP app does that Rust must do too, one item per route, Inertia page, job, command…
Its `rust_status` and `rust_ref` come from `// @parity` line comments in `rust/src`: every run
recomputes them from the markers, so never edit them in the JSON.

Put one marker per item directly above the code that implements it:

```rust
// @parity route:GET /accounts/{account}
// @parity inertia:accounts/show partial
pub async fn show(/* … */) -> Page {
```

- `// @parity <id>` claims the item is **done**; `// @parity <id> partial` that it is only in part.
  Say what is missing in a comment above a `partial` marker. The status is lowercase.
  (`///` and `//!` comments work too, but a plain `//` keeps the marker out of the docs.)
- `<id>` is the item's `id` in `parity/inventory.json`, copied as is (`route:GET /up`,
  `job:App\Jobs\SyncBankingConnectionJob`, `mcp:tool:list_labels`, `command:achievements:sweep`).
- Only comments may separate a marker from its code (more markers, doc comments): a blank line or a
  closing brace after a marker is an error. `rust_ref` is the file of that code, without a line, so
  two branches that touch one file don't leave each other's inventory out of date: search the file for
  the id. Markers only count in `rust/src`, never on test code.
- Items with no marker are `missing`. When several markers claim one item, `done` wins over
  `partial`, and an item marked `done` that has any other marker is reported as a warning: once
  the work is done, remove the stale markers. Several `partial` markers are fine.
- `parity:inventory` fails, writing nothing, when a marker is malformed or names an id the
  inventory doesn't have (a typo, or a PHP item that was renamed), or when the markers' directory
  (`rust/src`, or `--rust=<dir>`) doesn't exist. `--check` also fails while the committed
  `parity/inventory.json` doesn't match the markers.

After adding or changing markers, run `php artisan parity:inventory` and commit
`parity/inventory.json`. It prints how much of each kind Rust implements (done counts 1, partial 0.5).

## Tests and checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --features test-hooks -- -D warnings
cargo test
cargo test --features test-hooks
```

The `redis` session driver's tests (`tests/redis_sessions.rs`) need a Redis at `REDIS_HOST` and
`REDIS_PORT`, `127.0.0.1:6379` unless set (the repository's `compose.yaml` publishes one on 6380).
Tests read the database settings from `rust/.env.testing`, `rust/.env` or the environment. They
never write to that database: each test borrows a copy of it (`whisper_money_1`, `whisper_money_2`,
…) built from Rust's schema dump with the `mysql` client, so the database user needs permission
to create databases and the `mysql` client must be installed.

The files of `tests/` are modules of a few test binaries, the suites of `tests/suites/`, because each
binary links the whole app. A new file needs its `#[path]` and `mod` lines in one of them, or its tests
never run: `tests/Unit/Parity/RustTestModulesTest.php` fails until it has them. Shared helpers are
`crate::support`. Test data is seeded from a test's full name, so moving a file to another suite
changes the random values its factories draw.

CI runs the same commands, split over `.github/workflows/ci.yml`: when `rust/**` or the workflow
changes, the `rust` job lints the app with and without the hooks and `rust-shipped-tests` tests it
without them; `rust-build` compiles it with the hooks once, and `rust-tests` runs those tests from its
binaries, in 3 shards. Compiled dependencies come from a cache
that only `.github/workflows/rust-cache.yml` saves, on pushes to `v1.x`.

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

`e2e/` holds the browser tests: Playwright, headless Chromium, against the real server. They need no
PHP. They need a MySQL that can create databases, the `mysql` client, the built frontend and, once,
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

## Comparing its speed with PHP's

`rust/scripts/compare-performance/run.sh` runs both production images on one MySQL with the same seeded
account, and prints a Markdown report: queries per page, and p50 and p95 under a short load. Its header
has the commands that build the images. It takes about three minutes, in a Docker network with no way
out. Run it with nothing else compiling: the p95 is the first figure a busy machine spoils.

## The database schema

Rust owns its schema the way a Laravel app does after `schema:dump`: a baseline dump,
`database/schema/mysql-schema.sql` (embedded in the binary by `src/app.rs`), plus Rust migrations
in `database/migrations` for what comes after it (none yet). It is a copy of the PHP app's dump,
`../database/schema/mysql-schema.sql`, which stays the reference until the cutover.

**The `migrations` table.** The dump creates the tables, then inserts the PHP app's migration
names into `migrations`, as the PHP dump does. Rust shares that table with PHP:

- On a database with no recorded migrations (a new one, `migrate:fresh`, each test database),
  `migrate` loads the dump, then runs the Rust migrations. The PHP rows it inserted have no Rust
  file: `migrate:status` counts them as squashed into the dump, and nothing tries to run them.
- On a database the PHP app migrated (production at the cutover, local development), `migrate`
  sees recorded migrations, so it never loads the dump; with no Rust migration pending it does
  nothing. A Rust migration added later runs there and is recorded next to the PHP rows, in a new
  batch. Name Rust migrations like PHP's (`make:migration` does: a UTC timestamp first), so they
  sort after the last PHP one.
- The dump starts each table with `DROP TABLE IF EXISTS`, and `migrate:fresh` drops every table
  first: never run `migrate:fresh` (nor `db:wipe`) against a database with data you want to keep.
  `tests/schema.rs` checks that `migrate` on a database the PHP migrations built changes nothing.

**Keeping it in step with PHP.** Until the cutover, a schema change lands as a PHP migration
first (also one merged from `main` into `v1.x`), the PHP dump is refreshed, and the Rust dump is
copied from it:

```sh
cp database/schema/mysql-schema.sql rust/database/schema/mysql-schema.sql
```

`tests/Unit/Database/MysqlSchemaDumpTest.php` fails while the two files differ (and while the PHP
dump misses a migration file, with the command that refreshes it), and `parity:schema` measures
the schemas both apps build from scratch (`php artisan parity:schema`: PHP's dump and migrations
against Rust's `migrate:fresh`), which the `parity` check holds at its floor.

## Running Pest against Rust

The PHP app's Pest suite is the reference for what the Rust app must do. With
`PARITY_TARGET=rust` it runs against the Rust server: factories and database assertions still use
the shared MySQL database, but every HTTP request a test makes (`get`, `post`, `json`, …) goes to
the Rust server over the network, and its response comes back as the same `TestResponse`. Without
the variable (`PARITY_TARGET=php`, the default) nothing changes.

```sh
composer test:rust                                        # Feature and Performance suites
composer test:rust -- tests/Feature/PublicPagesTest.php   # one file
composer test:rust -- --parallel                          # one Rust server per worker
```

Each test process builds the server once (`cargo build --features test-hooks`, here in `rust/`),
starts `target/debug/whisper-money` on a free port against its own test database, waits for
`/_test/health` and stops it when the process exits. To use a server you started yourself instead,
set `PARITY_RUST_URL` (such as `PARITY_RUST_URL=http://127.0.0.1:8000`). That server must read the
database the tests write, so run the tests with `TESTCONTAINERS=false` against the database in
`.env`, without `--parallel` (the driver refuses both together), and give the server the PHP app's
`APP_KEY`. A server the driver starts logs to `parity-rust-server-<port>.log` in the system's
temporary directory, and stops when its test process exits or dies.

What the driver (`tests/Support/Parity/`) does in rust mode:

- **Which tests run.** Only tests `parity/tests.json` classifies as portable. The others are
  skipped with the reason, so the run reports pass or fail for portable tests only. A portable
  test's reasons say what it relies on: `needs-hook:*` is something the driver carries over to Rust
  (below), `no-hook:*` something it can't (`Storage`, `Process`, `Exceptions` and `Sleep` fakes),
  so such a test only passes when Rust never reaches it. Regenerate the classification with
  `php artisan parity:classify` after adding tests.
- **Database.** The Rust server is another process and can't see a test's transaction, so
  `RefreshDatabase` gives way to `DatabaseTruncation`: before each test, the tables the previous
  one filled are truncated.
- **Requests.** Sent with the test's headers, cookies and body (JSON, form fields or multipart
  uploads), plus `Sec-Fetch-Site: same-origin` in place of a CSRF token. Redirects aren't
  followed unless the test asks for it, and the Rust server's URL is rewritten to the PHP app's
  `APP_URL` in a redirect and in the body, so a URL built with `route()` compares like with like.
- **Sessions.** Each test starts with an empty cookie jar and a reset server (`/_test/reset`).
  `actingAs()` and `be()` call `/_test/login-as` and keep the session cookie it
  sets; only the session guard is supported. `Passport::actingAs()` is too: the driver issues the
  access token it stands for (its row and a signed JWT) and sends it as the bearer. The server runs with the PHP app's `APP_KEY`, so the
  driver opens the session cookie after each response and copies it into the PHP session store:
  `assertSessionHas()` and `assertSessionHasErrors()` read what Rust stored. What a test puts in
  the PHP session itself (`withSession()`, `session([...])`, `session()->forget()`) goes to Rust's
  before its next HTTP request (`/_test/session`; not before a browser's), and Rust's replaces it
  after. `actingAs()` also logs in in process, so the test's own
  `auth()->user()` keeps working, and after each response the PHP guard follows the user Rust's
  session holds (`_auth.web`): `assertAuthenticated()` and `assertGuest()` see a login, a sign-up
  or a logout Rust did.
- **Inertia.** `assertInertia()` reads the page from the HTML of a full visit or from the JSON of
  a visit sent with `X-Inertia: true`.
- **Which passes count.** A test passing against Rust proves parity only when Rust's own code
  answered it: a test expecting a `404` passes just the same when Rust lacks the route and its
  fallback answers. So a server built with `test-hooks` names the route that answered each
  response in an `x-parity-route` header (`GET /privacy`); the fallback, a request no route
  matches and the `/_test/*` hooks get none. The health check (`/up`, which `/_test/reset` names)
  answers before any middleware, so the driver counts a `GET` or `HEAD` of it instead. At the end
  of each test, the driver appends `{"id": "<test ID>", "routes": [...]}` to its process's
  sidecar, `build/parity/rust-exercised-<process>.jsonl` (`PARITY_RUST_EXERCISED_DIR` moves it),
  browser tests included. `parity:score` reads the sidecars: a pass with no route there is
  **vacuous**, reported apart and never counted as passing nor added to the baseline. A test with
  a dataset writes a line per row and counts only when every row reached a route, as it passes
  only when every row does. A browser request still in flight when the test ends isn't recorded.
  Lines append, and a feature run's sidecars must survive the browser run that follows, so the
  driver never clears them: delete `build/parity/rust-exercised-*.jsonl` before a new run, or old
  lines vouch for tests that no longer reach Rust.

Before each request, the driver carries over to Rust what the test changed since the previous one
(`RustTestState`), however it changed it:

- **Clock** (`needs-hook:clock`). `travelTo()`, `travel()`, `freezeTime()`, `Carbon::setTestNow()`:
  while PHP's time is stopped, Rust's clock stops at the same instant (`/_test/clock`), and runs
  again after `travelBack()`.
- **Config** (`needs-hook:config`). The keys `config([...])` or `Config::set()` changed go to
  `/_test/config`. Rust applies those its code reads (`parity::CONFIG_KEYS`) and ignores the
  others; the driver keeps the ignored ones (`$this->rustTestState()->ignoredConfigKeys()`), and
  the server logs them.
- **Fakes** (`needs-hook:Mail::fake`, `Notification`, `Queue`, `Bus`, `Event`). After the facade's
  `fake()`, Rust records what it would send instead of sending it (`/_test/fake`), and the facade's
  assertions read Rust's records (`/_test/captured/*`) by PHP class name: `Mail::assertSent()`,
  `assertSentTimes()`, `assertNotSent()`, `assertNothingSent()`, `assertQueued()`… for mail;
  `assertSentTo()`, `assertSentToTimes()`, `assertNotSentTo()`, `assertNothingSent()`,
  `assertCount()`… for notifications; `assertPushed()`, `assertPushedOn()`, `assertNotPushed()`,
  `assertNothingPushed()`, `assertCount()` for the queue; `assertDispatched()`,
  `assertDispatchedTimes()`, `assertNotDispatched()`, `assertNothingDispatched()` for the bus and
  events. Their callbacks get a `CapturedRecord`, not the PHP object: the Rust type's fields as
  properties (`$mail->number`), the record's (`to`, `subject`, `queue`) and `hasTo()`, `hasCc()`,
  `hasBcc()`, `hasSubject()`. A callback with a typed parameter, or one that calls a method of the
  PHP class, fails. The driver fails rather than risk a false pass in these cases too: an
  assertion the remote fakes don't implement (chains, batches, `assertListening()`, on-demand
  notifications) or a method reading the PHP fake's records (`Mail::sent()`, `Queue::pushed()`…);
  a class Rust can't record (an interface or abstract class: Rust records the concrete class it
  ports); a notifiable without a mail address, since a notifiable is recognised by it; and any
  assertion while Rust recorded something of a type no PHP class maps to. Calling `fake()` again
  starts Rust's records over, as in PHP. `Event::fake([...])` fakes every event in Rust, so no Rust
  listener runs. Only the facade reaches the remote fake: a fake kept in a variable
  (`$fake = Bus::fake()`) is still PHP's. PHP code that sends keeps sending to PHP's fake, which
  the assertions don't read once the test made a request.
- **Outbound HTTP** (`needs-hook:Http::fake`). The stubs `Http::fake([...])` registered, and
  `Http::preventStrayRequests()`, program Rust's HTTP client (`/_test/http-stubs`). A status, a
  body, an array, `Http::response()`, `Http::sequence()` and `Http::failedConnection()` translate;
  a closure that builds the response from the request can't run in Rust and is left out
  (`Http::getFacadeRoot()->unsupportedStubs()` lists them). PHP's own fake stays on, and
  `Http::assertSent()`, `assertNotSent()`, `assertSentCount()`, `assertSentInOrder()` and
  `assertNothingSent()` read the requests both sides sent (`/_test/http-requests`); Rust's have no
  response to give a callback.

For the Rust side of this: read a config key a PHP test may change with `parity::config()` and list
it in `parity::CONFIG_KEYS`; give every mailable, notification, job and event that ports a PHP class
`impl PortOf` with that class's name, and list it in `src/test_hooks/captured.rs`; send outbound
HTTP through `laravel::http::client`, never an SDK's own client, so the stubs answer it.

`tests/Feature/Parity/RustHooksTest.php` checks all of it end to end against the Rust server.

### Browser tests

The browser suite (`tests/Browser`, Pest's browser plugin driving a headless Chromium through
Playwright) runs against Rust the same way:

```sh
composer test:rust:browser                                       # the whole Browser suite
composer test:rust:browser -- tests/Browser/PublicPagesTest.php  # one file
composer test:rust:browser -- --shard=2/5                        # one CI shard
```

Build the frontend first (`bun run build`): the Rust server serves the PHP app's Vite build from
`public/build` (it runs with `APP_BASE_PATH=..`), so a stale or missing build shows as broken pages.

In php mode the plugin serves the app from an HTTP server inside the test process. In rust mode
`tests/Pest.php` swaps that server for `Tests\Support\Parity\Browser\RustHttpServer`
(`pest()->browser()->httpServer(...)`), a proxy on a free port in the test process that forwards
every browser request to the test's Rust server, started as for the other suites (or
`PARITY_RUST_URL`). The browser still navigates the proxy's origin, so `visit('/…')`, `route()` and
`url()` all lead to Rust:

- **Which tests run.** The same `parity/tests.json` rule: in-process browser tests are skipped.
- **Login.** `actingAs()` logs in through `/_test/login-as` as for HTTP tests, and the proxy adds
  the session cookie it set to the browser's requests. Once the browser holds a session of its own
  (Rust hands it a new cookie on each response) the browser's wins, unless `actingAs()` logged in
  again since. Each `visit()` opens a fresh browser context, which starts from the test's session:
  the one `actingAs()` started, or the last Rust handed a page (a login through the form), as in
  process, where every context shares one session store and guard. A test that logs out in process
  (`Auth::logout()`) takes the session from the open page too.
- **URLs.** Redirects and text bodies (HTML, JSON, scripts, styles) that name the Rust server or
  the PHP app's `APP_URL` are rewritten to the proxy's origin; `Origin` and `Referer` go the other
  way. A signed URL keeps the proxy's host, which its signature covers.
- **Test state.** Before each request the browser sends (files of `public/` excepted), Rust catches
  up with what the test changed (clock, config, fakes…), as for HTTP tests. The proxy sets the
  PHP side's `app.url` to its own origin, as the plugin's server does, so Rust gets it too.
- **Errors.** A Rust error page is what the run measures: it shows in the browser and fails the
  test's assertions. Only a Rust server that can't be reached (or takes over 14 s) is reported
  with the failure.
- **Limits.** Responses are buffered, so streaming (SSE) and WebSockets don't go through the
  proxy.

CI's `browser-tests-matrix` job runs a shard as `./vendor/bin/pest --testsuite=Browser --ci
--shard=N/5`; the same command with `PARITY_TARGET=rust` set (or
`composer test:rust:browser -- --ci --shard=N/5`) runs that shard against Rust. Shards are balanced
by the timings in `tests/.pest/shards.json`, measured in php mode: with in-process tests skipped,
rust-mode shards are less even. `--parallel` starts one proxy and one Rust server per worker; it
can't be combined with `PARITY_RUST_URL`, as for the other suites.

`tests/Browser/Parity/RustBrowserSessionTest.php` checks the login against `/_test/health`; it is
skipped in php mode.

## The parity check in CI

Every PR to `v1.x` runs the parity ratchet, the `parity` job of `.github/workflows/ci.yml`, which
branch protection makes a required check on `v1.x`. PRs to `main`, and PRs stacked on another
branch, don't run it: the ratchet checks a stacked PR once it targets `v1.x`.

- The `tests-shard`, `performance-tests` and `browser-tests-matrix` jobs write a JUnit report of their
  PHP run (`build/parity/php-junit*.xml`), the reference.
- `rust-build` builds the server and the test binaries once (`--features test-hooks`) and hands
  them on; `rust-tests` runs the tests in 3 shards, into `build/parity/cargo-test-{1..3}.txt`.
- `parity-rust` runs the Feature and Performance suites (in 2 runs, split by test file), and the
  five browser shards, against that server (`PARITY_TARGET=rust`, with `PARITY_RUST_BINARY` pointing at the binary so no worker
  builds its own) into `build/parity/rust-junit-*.xml`. The sidecars of the tests that reached a Rust route
  (`build/parity/rust-exercised-*.jsonl`) travel with each report. Tests failing against Rust are expected
  and don't fail it; a run that leaves no report does.
- `parity` gathers the reports and `parity-schema`'s `parity/schema-diff.json`, runs
  `php artisan parity:score --check`, uploads `parity/SCORECARD.md` and `parity/scorecard.json`
  as the `parity-scorecard` artifact, and writes the scorecard to the job summary, shown
  on the run's page (Checks tab of the PR, then the CI run's Summary). It fails when a test of `parity/baseline.json` no longer passes
  against Rust and has no waiver, when the schema % falls below the baseline's floor, when
  `parity/inventory.json` is stale (`parity:score --check` runs `parity:inventory --check`:
  regenerate it after adding `// @parity` markers), when `parity/tests.json` is stale
  (`parity:classify --check`: run `php artisan parity:classify` after any change to tests, test
  helpers or `parity/classification-overrides.json`, rebased on `v1.x`, since CI checks the merge
  result; it also sorts the overrides by test ID, which the check requires), or when the PR removes a test from the baseline without waiving it. When a job before
  it broke and left a report missing, it fails without scoring, and the summary says so.

To reproduce it locally, produce the same reports and run the check (`--help` lists every input):

```sh
mkdir -p build/parity
rm -f build/parity/rust-exercised-*.jsonl
./vendor/bin/pest --parallel --exclude-testsuite=Browser --log-junit=build/parity/php-junit.xml
composer test:rust -- --parallel --max-batch-size=1 --log-junit=build/parity/rust-junit.xml
(cd rust && cargo test --features test-hooks --no-fail-fast) > build/parity/cargo-test.txt 2>&1
php artisan parity:schema     # or download the `parity-schema-diff` artifact into parity/
php artisan parity:score --check
```

The inventory check reads the routes as the app registers them: with `STRIPE_WEBHOOK_SECRET` empty,
Cashier leaves its signature middleware off the webhook route and `parity/inventory.json` looks
stale. Set it to any value, as CI does.

`--max-batch-size=1` runs each test file in a fresh worker: Pest's JUnit logger stops recording
tests once a `beforeEach` assertion has failed in its process, so without it a report misses
tests, depending on which files a worker ran before them. CI's browser shards run a whole shard
in one process and don't hit it yet; they would if a browser test's `beforeEach` started to fail.

Browser runs add `--log-junit=build/parity/php-junit-browser.xml` and
`build/parity/rust-junit-browser.xml`; leave them out and browser tests count as not passing on
either side, which only matters for baseline tests from that suite.

**Raising the baseline.** When a PR makes more tests pass against Rust, lock them in: produce the
reports as above, run `php artisan parity:score --update-baseline`, and commit
`parity/baseline.json`. It only adds tests that pass on both PHP and Rust, and raises the schema
floor to the schema % now; it never removes a test. The scorecard in the job summary lists the newly passing
tests CI saw, so a PR can also add exactly those by hand.

**In-process tests.** A test `parity/tests.json` classes as in-process never runs against Rust: it
counts once a `cargo test` port of it passes. Name the port in `parity/classification-overrides.json`,
`{"<test ID>": {"class": "in-process", "reason": "ported to cargo test", "rust_port": "<Rust test>"}}`,
with the Rust test's name as `cargo test` prints it (`locale::tests::it_detects_x` for a unit test,
without the file's module for one in `rust/tests/`: `it_lists`, not `accounts::it_lists`), then run `php artisan parity:classify`.

**Behaviour already proven by another test.** An in-process test needs no port of its own when a
randomized PHP-vs-Rust cross-check, a Rust test or a portable PHP test already exercises the same
behaviour. Name that test in `covered_by` instead of `rust_port`, and say in `reason` what in it
covers the PHP test:
`{"<test ID>": {"class": "in-process", "reason": "<the case it covers>", "covered_by": "<test>"}}`.
The name is a Rust test's, as for `rust_port`, or a portable test's ID. It counts only while that
test exists and passes in the run being scored, so deleting or breaking it fails the check for every
baseline test it covers. The scorecard and the README count these apart from the ported ones. Use it
only when every assertion of the PHP test would fail there if Rust got it wrong; when in doubt, port.
A portable test can't have one: it has to pass against Rust itself. Names missing from the run or not
passing in it are listed in the scorecard.

**Out of scope.** `parity/out-of-scope.json` lists what Rust will never do, each entry with a reason
reviewed in the PR that adds it: PHP dev tooling that goes away at the cutover (the `parity:*`
commands and their tests, `crap`, the e2e fixture), the
[one-off backfills](#4-one-off-backfills-to-run-in-php-before-the-cutover) to run in PHP before it,
operator tools production doesn't depend on, and code nothing calls. Its `tests` are test files or single test IDs and its `inventory` item ids, always
spelled out: there are no patterns, and an entry matching nothing is an error. They leave the
denominators and show on a line of their own. A baseline test put there is a regression until it is
waived. A new test file for the parity tooling needs its own entry; a product test never belongs
there.

**The progress in the README.** The root README had a "Rust migration progress" block until `v1.0.0`,
which `php artisan parity:progress` wrote from the files above. Without its markers the command fails:
pass `--readme` with a file that has them.

**Fixing the measurement.** When the scoring itself changes so that tests already in the baseline
turn out never to have passed for real (as when vacuous tests started being told apart),
`php artisan parity:score --update-baseline --prune-vacuous` also removes from the baseline the
tests vacuous in the run, and waives each with `vacuous: never exercised Rust`, which the CI check on
baseline removals needs. Use it for such fixes only, never to drop a test that stopped passing.
Those waivers then show as no longer needed: delete them in a later PR.

**Waivers.** A baseline test that stops passing on purpose (a test renamed or deleted, a behaviour
the Rust side deliberately drops, a test that can't pass in CI's environment) needs an entry in
`parity/waivers.json`, `{"<test ID>": "<reason>"}`, reviewed with the PR. A waived test doesn't fail
the check and shows as waived in the scorecard. Delete the waiver once the test passes again, or
replace the baseline entry of a renamed test with its new ID.

## Test hooks

The `test-hooks` Cargo feature mounts `/_test/*` routes so the PHP test suite (the Pest remote driver)
and the browser tests in `e2e/` can drive the Rust server over HTTP. They let anyone log in as any user, so they are fenced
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
check's path: its responses can't carry the `x-parity-route` header every other response of an app
route carries (see "Which passes count" above).

| Status | Body |
| --- | --- |
| `200` | `{ "now": "<the application's time>", "health_check": "/up" }` |

### `POST /_test/config`

Overrides PHP config keys for the rest of the test, given flat, in dot notation. Only the keys the
Rust code reads (`parity::CONFIG_KEYS`) apply; the others are ignored, listed in the response and
logged.

```json
{ "app.name": "Parity", "subscriptions.enabled": false }
```

| Status | Body |
| --- | --- |
| `200` | `{ "applied": ["app.name"], "ignored": ["subscriptions.enabled"] }` |

### `POST /_test/session`

Puts keys in the session of the request's cookie, each whole and in the order given, as the driver
collects them from what the test changed in the PHP session (`withSession()`, `session([...])`)
since Rust's last answer; `null` takes a key out. Laravel's own keys (`_token`, `_flash`…) and values
JSON can't carry stay in PHP. Flashed data stays for the test's next request, and no language is
stored.

```json
{ "auth": { "password_confirmed_at": 1798069483 }, "locale": "es" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "keys": ["auth", "locale"] }` |

### `POST /_test/rate-limits`

Sets rate limiter counters as PHP's `RateLimiter` keeps them: the hits under the key, and when the
window ends under `<key>:timer`; a key with no hits, or a window that is over, is taken out. Before
each request the driver sends the counters of the keys the test counted or cleared in PHP's limiter
(`RateLimiter::hit()`, `increment()`, `clear()`…) since the last one. PHP never sees the hits Rust
counts, so counting a key in PHP again sets Rust's to PHP's total.

```json
{ "limits": [{ "key": "5f0e…", "hits": 5, "available_at": 1798069543 }] }
```

| Status | Body |
| --- | --- |
| `200` | `{ "limits": 1 }` |

### `POST /_test/pages`

Mounts the Inertia component `testing/<name>` with these props at `GET /testing/<name>`, behind a
login, until the next reset. It is no route of the app, so reaching it doesn't count as exercising
Rust. For a browser test of the frontend that brings a page of its own
(`mountTestingPage()`), as it registers a route in PHP.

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
record names the PHP class its Rust type ports (`PortOf::PHP_CLASS`) and carries the Rust type's
fields as `payload`. `unrecognized` counts what the fake recorded of types not listed in
`src/test_hooks/captured.rs`, which can't be named:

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

Sends one of everything the hooks record, so the driver's own tests can check them before the
application ports anything of the kind: an email to `probe@example.com`, a job, an event, a
notification to the logged-in user (if any), and a `GET` to `url` when given. The types port
`Tests\Support\Parity\Probe\ProbeMail`, `ProbeNotification`, `ProbeJob` and `ProbeEvent`, which
exist only as names.

```json
{ "url": "https://api.example.com/users" }
```

| Status | Body |
| --- | --- |
| `200` | `{ "outbound": null \| { "status": 201, "body": "…" } }` |
