<p align="center">
  <img src="https://whisper.money/images/og_whisper_money.png?20260215075346" alt="Whisper Money" width="100%">
</p>
<p align="center">
<a href="https://zdoc.app/de/whisper-money/whisper-money">Deutsch</a> |
<a href="https://zdoc.app/es/whisper-money/whisper-money">Español</a> |
<a href="https://zdoc.app/fr/whisper-money/whisper-money">français</a> |
<a href="https://zdoc.app/ja/whisper-money/whisper-money">日本語</a> |
<a href="https://zdoc.app/ko/whisper-money/whisper-money">한국어</a> |
<a href="https://zdoc.app/pt/whisper-money/whisper-money">Português</a> |
<a href="https://zdoc.app/ru/whisper-money/whisper-money">Русский</a> |
<a href="https://zdoc.app/zh/whisper-money/whisper-money">中文</a>
</p>

# Whisper Money

<img src="https://github.com/whisper-money/whisper-money/actions/workflows/ci.yml/badge.svg" /> [![CC BY-NC 4.0][cc-by-nc-shield]][cc-by-nc]

**The most secure way to understand your finances.**

Whisper Money is a privacy-first personal finance application that helps you track, categorize, and understand your spending. We don't sell your data and we don't profile you for ads. The entire codebase is public, so you can check exactly where your data goes.

> 💬 **Join our Community:** Whether you're a user looking for help or a developer wanting to contribute, we'd love to have you in our [Discord server](https://discord.gg/m8hUhx6D9D)! Share feedback, ask questions, discuss new features, or just hang out with fellow privacy enthusiasts.

## Now in Rust

Since v1.0.0 the backend runs on [Laravel Rust](https://laravel.com/rust/docs/0.x), a 1:1 replacement of the Laravel (PHP) app it started as. Measured in production on the same server, database and account, the main pages answer 31 % faster and finish loading 32 % sooner: [the figures, page by page](rust/README.md#performance-php-vs-rust).

Already self-hosting a 0.x version? See [Upgrading from 0.x](#upgrading-from-0x) before you pull the new image.

## Features

- 🔐 **Privacy-first** — You own your data and we never sell it. Self-host it, point the AI at a [local model](#ai-provider) and [turn telemetry off](#telemetry) to keep it entirely on your own infrastructure
- 🏦 **Bank account management** — Track multiple accounts in one place, by hand, from an import, or synced straight from your bank with [open banking](#bank-connections-open-banking)
- 📊 **Transaction categorization** — Automatic and manual categorization
- 🤖 **Automation rules** — Set up rules to auto-categorize transactions
- 📈 **Financial insights** — Understand your spending patterns

## Tech Stack

- **Backend:** [Laravel Rust](https://laravel.com/rust/docs/0.x) (Axum and Tokio), in [`rust/`](rust/README.md)
- **Frontend:** React 19, Inertia.js v3, TypeScript
- **Styling:** Tailwind CSS v4
- **Database:** MySQL 8, which also holds the queue, the cache and, by default, the sessions
- **Redis:** optional, for the sessions
- **Testing:** `cargo test` and Vitest

## Design system

The interface follows a small design system built on shadcn/ui and Tailwind tokens:

- [`docs/design-system.md`](docs/design-system.md): the rules (tokens, components, amounts, charts, page patterns) and the catalog of known gaps.
- [whisper.money/design-system](https://whisper.money/design-system): live previews of the real components, with light/dark, privacy mode and chart-theme toggles.

## Running Locally

To try the app, [run the Docker image](#running-with-docker-production-image). To work on it you need [Rust](https://rustup.rs) (rustup installs the pinned toolchain), [Bun](https://bun.sh), Node.js with npm (an install script calls it), Docker for the database, and the `mysql` client, which loads the schema.

1. **Clone the repository and start MySQL:**

```bash
git clone https://github.com/whisper-money/whisper-money.git
cd whisper-money
docker run -d --name whisper-money-mysql -p 127.0.0.1:3306:3306 \
  -e MYSQL_ROOT_PASSWORD=secret -e MYSQL_DATABASE=whisper_money mysql:8.0
```

2. **Start the backend:**

```bash
cd rust
cp .env.example .env          # then set DB_PASSWORD=secret
cargo run -- key:generate
cargo run -- migrate
cargo run                     # http://localhost:8000
```

3. **Start Vite**, in another terminal at the root of the repository, for the frontend with hot reloading:

```bash
bun install
export WAYFINDER_COMMAND="env APP_BASE_PATH=. LOG_CHANNEL=stderr rust/target/debug/whisper-money wayfinder:generate"
bun run dev
```

The app is at **<http://localhost:8000>**. Mails, such as the one that verifies a new account, are written to the backend's output. [`rust/README.md`](rust/README.md) has the rest: tests, workers and scheduler, and the database schema.

## Running with Docker (Production Image)

`ghcr.io/whisper-money/whisper-money` has everything in one container: the web server, the queue workers and the scheduler. `latest` is the newest build; to stay on a version, use its tag (`1.0.0`, `1.0` or `1`).

1. **Get the repository**, for its Compose file, and copy the production environment file:

```bash
git clone https://github.com/whisper-money/whisper-money.git
cd whisper-money
cp .env.production.example .env
```

2. **Generate the encryption key** and set it as `APP_KEY` in `.env`. Keep it: bank credentials and two-factor secrets can't be read without it.

```bash
docker run --rm ghcr.io/whisper-money/whisper-money:latest whisper-money key:generate --show
```

3. **Set `DB_PASSWORD`** in `.env`, and `APP_URL` to the address you will open the app at. Any other, even `127.0.0.1` instead of `localhost`, shows a `400 Bad request`.

4. **Start the services:**

```bash
docker compose -f docker-compose.production.yml up -d
```

The application will be available at `http://localhost:8080`. Until you configure a mail provider, mails go to the container's log. That includes the link that verifies a new account:

```bash
docker compose -f docker-compose.production.yml logs app | grep verify-email
```

To use a different port, set it in `.env` as `APP_PORT` (`APP_PORT=3000`) and in `APP_URL`, and run `up -d` again.

To keep the sessions in Redis instead of MySQL, set `SESSION_DRIVER=redis` and `REDIS_HOST=redis` in `.env`, and start the optional service too:

```bash
docker compose -f docker-compose.production.yml --profile redis up -d
```

## Deploying to Coolify

Whisper Money can be easily deployed to [Coolify](https://coolify.io) using our Docker Compose template.

### Quick Deploy

1. In Coolify, create a new resource and select **Docker Compose**
2. Choose **Empty Compose File** as the source
3. Paste the contents from our template:
   👉 **[whisper-money.yaml](https://raw.githubusercontent.com/whisper-money/whisper-money/main/templates/coolify/whisper-money.yaml)**
4. Run `docker run --rm ghcr.io/whisper-money/whisper-money:latest whisper-money key:generate --show` on any machine with Docker, save what it prints as `APP_KEY` in Coolify's **Environment Variables**, and deploy!
5. Open the app and register. Until you set `MAIL_MAILER` and its credentials, no mail is sent: the link that verifies your account is in the logs of the `whisper-money` container (search for `verify-email`)

The template includes:

- Whisper Money application container
- MySQL 8.0 database with health checks
- Persistent volumes for data and storage
- Auto-generated database credentials

## Configuration

### Required Environment Variables

The Coolify template and `.env.production.example` already set the ones marked with ✓.

| Variable           | Value | |
| ------------------ | ----- | - |
| `APP_KEY`          | What `whisper-money key:generate --show` prints, run as in the steps above. Left empty, every start makes a new one, and what the last one encrypted is lost | |
| `APP_URL`          | The address the app is served at. Other hosts get a `400`, its subdomains aside | ✓ |
| `DB_HOST`, `DB_PORT`, `DB_DATABASE`, `DB_USERNAME`, `DB_PASSWORD` | The MySQL database | ✓ |
| `CACHE_STORE`      | `database`: the container doesn't start with another | ✓ |
| `QUEUE_CONNECTION` | `database`: the container doesn't start with another | ✓ |
| `MAIL_MAILER`      | `resend` (with `RESEND_API_KEY`), `smtp` (with `MAIL_HOST`, `MAIL_PORT`, `MAIL_USERNAME` and `MAIL_PASSWORD`), `ses` (with `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_DEFAULT_REGION`), or `log`, which only writes them to the container's log | ✓ |

### Optional Environment Variables

| Variable                | Default | Description                                        |
| ----------------------- | ------- | -------------------------------------------------- |
| `DRIP_EMAILS_ENABLED`   | `true`  | Enable drip emails (welcome, onboarding, feedback) |
| `REGISTRATION_ENABLED`  | `true`  | Set to `false` to close public sign-ups (the `/register` routes return a 403 and every registration CTA is hidden) while keeping `/login` open |
| `SUBSCRIPTIONS_ENABLED` | `false` | Enable Stripe subscriptions                        |
| `STRIPE_KEY`            | -       | Stripe publishable key                             |
| `STRIPE_SECRET`         | -       | Stripe secret key                                  |
| `STRIPE_WEBHOOK_SECRET` | -       | Stripe webhook signing secret                      |
| `AI_PROVIDER`           | `gemini`| AI provider for every AI feature (`gemini`, `ollama` or `openai-compatible`) |
| `ENABLEBANKING_APP_ID`  | -       | Enables [bank connections](#bank-connections-open-banking); blank leaves them off |
| `TELEMETRY_ENABLED`     | `true`  | Set to `false` to send no usage events to Whisper Money ([Telemetry](#telemetry)) |
| `EMAIL_VERIFICATION_ENABLED` | `true` | Set to `false` to let new users in without verifying their email |
| `SESSION_DRIVER`        | `database` | Where the sessions are: `database`, `redis`, `file` or `cookie` |
| `REDIS_HOST`, `REDIS_PORT`, `REDIS_USERNAME`, `REDIS_PASSWORD`, `REDIS_DB` | `127.0.0.1`, `6379`, -, -, `0` | The Redis of `SESSION_DRIVER=redis`; the image runs none. `REDIS_URL` replaces them all |
| `LOG_CHANNEL`           | `stderr` | `stderr` (`docker logs`) or `daily` (files in `storage/logs`) |
| `TRUSTED_PROXIES`       | all     | Comma-separated IPs or CIDRs of the proxies whose `X-Forwarded-*` headers are trusted. Set it on a public server |
| `RUN_MIGRATIONS`        | `true`  | Set to `false` to only check the schema at start, without migrating |
| `RUN_WORKERS`           | `true`  | Set to `false` to run no queue workers in this container |
| `RUN_SCHEDULER`         | `true`  | Set to `false` to run no scheduler in this container. Only one container may run it |
| `PASSPORT_PRIVATE_KEY` / `PASSPORT_PUBLIC_KEY` | - | OAuth signing keys. Blank: the container uses the pair in `storage/keys/oauth-*.key`, or else generates one in `storage/oauth-*.key`, and reuses it on every deploy. To rotate it, delete both, then restart |

[`docker/rust/README.md`](docker/rust/README.md) explains the image in more depth.

### Telemetry

Telemetry is on by default. The published image sends usage events (page views, clicks without the text clicked, and what is done in the app), tagged with your domain, to Whisper Money's PostHog, and links them to the email and name of whoever is signed in. To turn it off, set this and run `up -d` again (on Coolify, redeploy). PostHog is then never started. A browser that used the app before may open a stored page once more with it on, until its next request to the server:

```dotenv
TELEMETRY_ENABLED=false
```

### Upgrading from 0.x

These steps are for the Docker image and Coolify. An install made with `setup.sh` runs the PHP code of the repository, which 1.0.1 removed along with the script, and has no upgrade path yet: don't run `whispermoney upgrade` on it, which would pull the removal and stop half way. Pin it to the last 0.x release instead, which also stops it asking to upgrade (if you already pulled, the same command brings the code back; the database volume is untouched):

```bash
git checkout v0.2.16
```

The database, the storage volume and `APP_KEY` carry over: keep all three. New in this image: [telemetry](#telemetry), on unless you turn it off. The 0.x image ran PHP with a Redis inside, and the new one refuses to start with some of its settings:

1. Save your `APP_KEY`. If you never set one, 0.x printed the one in use in its log at start: copy it before you recreate the container, then set it.
2. Back up the database.
3. Start the last 0.x image, `ghcr.io/whisper-money/whisper-money:v0.2.16-production`, once, even if you already run 0.2.16: with Compose, set `WHISPER_IMAGE` to it in `.env` and run `up -d`; on Coolify, change the `image:` line and redeploy. It applies the last PHP migrations, which the new image can't: it refuses to start without them.
4. Leave it running until this count stops going down. The new image can't run what 0.x queued: it moves it to `failed_jobs`.

```bash
docker compose -f docker-compose.production.yml exec mysql \
  sh -c 'mysql -uroot -p"$MYSQL_ROOT_PASSWORD" "$MYSQL_DATABASE" -e "SELECT COUNT(*) FROM jobs"'
```

5. Change these variables in your `.env`. On Coolify, paste the template again, or edit these lines in your compose file:

| Variable                   | 0.x             | Now                                          |
| -------------------------- | --------------- | -------------------------------------------- |
| `LOG_CHANNEL`              | `stack`         | `stderr`, or remove it                       |
| `LOG_LEVEL`                | `error`         | `info`, if `MAIL_MAILER=log`, or the mails don't show |
| `CACHE_STORE`              | `redis`         | `database`                                   |
| `SESSION_DRIVER`           | `redis`         | `database`, or `redis` with a Redis of yours |
| `REDIS_HOST`, `REDIS_PORT` | `127.0.0.1`     | Remove them, unless you run a Redis          |
| `APP_URL`                  | Any value worked | The address you open the app at. Any other host gets a `400` |
| `APP_KEY`                  | Could be empty  | The one you saved                            |
| `AI_PROVIDER`              | Any `laravel/ai` provider | `gemini`, `ollama` or `openai-compatible` ([AI Provider](#ai-provider)) |

6. Set the image back to `ghcr.io/whisper-money/whisper-money:latest` (with Compose, remove `WHISPER_IMAGE`), pull it and start it. Users who didn't tick "remember me" sign in again once.

To stay on PHP, pin the last 0.x image: `ghcr.io/whisper-money/whisper-money:v0.2.16-production`.

## Bank Connections (Open Banking)

Connecting a bank — the flow that pulls a year of movements in and keeps them
current by itself — goes through [EnableBanking](https://enablebanking.com), a
licensed open-banking aggregator. It is **optional** and a paid third-party
service, so a self-hosted install ships with it switched off.

Without it the app runs perfectly well: accounts are created by hand or filled
from a CSV import, and the brokers and exchanges (Indexa Capital, Coinbase,
Binance, Bitpanda, Wise, Interactive Brokers) connect with their own API key
and never touch EnableBanking. The bank connection is simply not offered
anywhere in the UI.

To switch it on you need two things from EnableBanking: an **application id**,
and an **RSA key pair** whose public half is registered against that application
— every API call is a JWT signed with the private half (`RS256`, the
application id as `kid`). The application's redirect URL has to be
`<APP_URL>/open-banking/callback`, which is where the bank sends the user back.

| Variable                         | Default | Description                                                                                          |
| -------------------------------- | ------- | ---------------------------------------------------------------------------------------------------- |
| `ENABLEBANKING_APP_ID`           | -       | The application id                                                                                   |
| `ENABLEBANKING_PRIVATE_KEY_PATH` | -       | Path to the RSA private key, relative to `/app` in the container (e.g. `storage/keys/enablebanking.pem`)    |
| `ENABLEBANKING_REDIRECT_URL`     | -       | `${APP_URL}/open-banking/callback`                                                                   |

Put the key in the storage volume, where the app's user can read it:

```bash
docker compose -f docker-compose.production.yml exec app mkdir -p storage/keys
docker compose -f docker-compose.production.yml cp enablebanking.pem app:/app/storage/keys/
docker compose -f docker-compose.production.yml exec app chown www-data storage/keys/enablebanking.pem
```

All three are required together. With any of them missing, open banking stays
off and nothing else is affected.

## AI Provider

Whisper Money's AI features (transaction categorization, automation-rule
suggestions and summaries) default to Google **Gemini**. The provider is configurable
independently of the model:

- `gemini`, the default;
- `ollama`, a self-hosted **[Ollama](https://ollama.com)** server, which keeps AI processing fully
  local and private: data never leaves your infrastructure;
- `openai-compatible`, for [any endpoint speaking the OpenAI API](#any-openai-compatible-endpoint).

Any other name fails when the AI feature runs.

| Variable                     | Default              | Description                                                            |
| ---------------------------- | -------------------- | --------------------------------------------------------------------- |
| `AI_PROVIDER`                | `gemini`             | Provider for all AI features. Set once to switch everything.          |
| `AI_SUGGESTIONS_PROVIDER`    | `AI_PROVIDER`        | Override the provider for rule suggestions only.                      |
| `AI_CATEGORIZATION_PROVIDER` | `AI_PROVIDER`        | Override the provider for transaction categorization only.            |
| `AI_REPORTS_PROVIDER`        | `AI_PROVIDER`        | Override the provider for the stats-report summaries only.            |
| `AI_MONTHLY_SUMMARY_PROVIDER`| `AI_PROVIDER`        | Override the provider for the monthly summary only.                   |
| `AI_SUGGESTIONS_MODEL`       | `gemini-flash-latest`| Model used for rule suggestions.                                      |
| `AI_CATEGORIZATION_MODEL`    | `gemini-flash-latest`| Model used for transaction categorization.                            |
| `AI_REPORTS_MODEL`           | `gemini-flash-latest`| Model used for the stats-report summaries.                            |
| `AI_MONTHLY_SUMMARY_MODEL`   | `gemini-flash-latest`| Model used for the monthly summary.                                   |
| `AI_REPORTS_TIMEOUT`         | `30`                 | Seconds before a report is posted without its AI summary.             |
| `GEMINI_API_KEY`             | -                    | Required when the provider is `gemini`.                               |
| `OLLAMA_URL`                 | `http://localhost:11434` | Ollama server URL (used when the provider is `ollama`).           |
| `OLLAMA_API_KEY`             | -                    | Optional; only needed behind an authenticating proxy.                 |
| `OPENAI_COMPATIBLE_URL`      | -                    | Base URL of an OpenAI-compatible endpoint (required when the provider is `openai-compatible`). |
| `OPENAI_COMPATIBLE_API_KEY`  | -                    | Optional; sent as a bearer token when set.                            |

### Example: fully local AI with Ollama

```dotenv
AI_PROVIDER=ollama
OLLAMA_URL=http://ollama.example.local:11434
AI_SUGGESTIONS_MODEL=gemma3:12b
AI_CATEGORIZATION_MODEL=gemma3:12b
AI_REPORTS_MODEL=gemma3:12b
AI_MONTHLY_SUMMARY_MODEL=gemma3:12b
```

Make sure the model is pulled on the Ollama server first (`ollama pull gemma3:12b`).
Set every `*_MODEL` variable to a model that server has.

### Any OpenAI-compatible endpoint

Plenty of services and local servers speak the OpenAI Chat Completions API
without being OpenAI: router/gateway services such as
[OrcaRouter](https://www.orcarouter.ai/), local runtimes like LM Studio or
vLLM, hosted inference like Together or Fireworks, a LiteLLM instance, or your
own corporate proxy. Set `AI_PROVIDER=openai-compatible` and point the app at
one of them.

- `OPENAI_COMPATIBLE_URL` is **required** — it is the base URL the app appends
  `chat/completions` to, so give it the versioned root (e.g. `.../v1`). Leaving
  it empty fails when the AI feature runs.
- `OPENAI_COMPATIBLE_API_KEY` is **optional** — when set it is sent as
  `Authorization: Bearer <key>`. Leave it empty for a local server that does not
  authenticate.
- The `*_MODEL` vars must name a model **that endpoint serves**. There is no
  default, and the Gemini defaults are meaningless to it.
- There is a **single** `openai-compatible` slot, so only one such endpoint can
  be configured at a time. To reach two of them, put a router in front.

Example with OrcaRouter:

```dotenv
AI_PROVIDER=openai-compatible
OPENAI_COMPATIBLE_URL=https://api.orcarouter.ai/v1
OPENAI_COMPATIBLE_API_KEY=sk-orca-...
AI_SUGGESTIONS_MODEL=orcarouter/auto
AI_CATEGORIZATION_MODEL=orcarouter/auto
AI_REPORTS_MODEL=orcarouter/auto
AI_MONTHLY_SUMMARY_MODEL=orcarouter/auto
```

`orcarouter/auto` lets OrcaRouter pick the model; naming one directly
(`provider/model-name`) works too. Any other OpenAI-compatible endpoint follows
the same shape — only the URL and the model names change.

## License

This work is licensed under a
[Creative Commons Attribution-NonCommercial 4.0 International License][cc-by-nc].

[cc-by-nc]: https://creativecommons.org/licenses/by-nc/4.0/
[cc-by-nc-shield]: https://img.shields.io/badge/License-CC%20BY--NC%204.0-lightgrey.svg
