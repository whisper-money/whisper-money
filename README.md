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

## Rust migration progress (v1.x)

The `v1.x` branch is moving the backend from Laravel (PHP) to [Laravel Rust](https://laravel.com/rust/docs/0.x), in `rust/`, as a 1:1 replacement: see [`rust/README.md`](rust/README.md). The figures below are refreshed now and then, so they can lag behind the branch.

<!-- parity-progress:start -->
<!-- Written by `php artisan parity:progress` from parity/tests.json, parity/inventory.json, parity/baseline.json and parity/out-of-scope.json: don't edit it by hand. -->

**`▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓` 100.0 % complete**: the weighted average of behaviour parity (50 %), inventory (40 %) and schema (10 %).

| Measure | Progress | What it counts |
| --- | --- | --- |
| Behaviour parity | `▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓` 100.0 % | 5,753 of the 5,753 tests in scope (`parity/tests.json`) are in the baseline: 2,804 pass against Rust, 2,042 are ported to `cargo test`, 907 are covered by a cross-check or another test |
| Inventory | `▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓` 100.0 % | 1,172 done, 0 partial and 0 missing of the 1,172 items in scope (`parity/inventory.json`; partial counts half) |
| Schema | `▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓` 100.0 % | tables identical to PHP's, the floor in `parity/baseline.json` |
| Out of scope | not counted | 376 tests and 20 inventory items that go away with PHP or run once before the cutover, listed with a reason in `parity/out-of-scope.json` |

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | Missing | % |
| --- | --- | --- | --- | --- | --- |
| api-resource | 27 | 27 | 0 | 0 | 100.0 % |
| command | 65 | 65 | 0 | 0 | 100.0 % |
| config | 138 | 138 | 0 | 0 | 100.0 % |
| enum | 85 | 85 | 0 | 0 | 100.0 % |
| event | 3 | 3 | 0 | 0 | 100.0 % |
| feature | 3 | 3 | 0 | 0 | 100.0 % |
| form-request | 150 | 150 | 0 | 0 | 100.0 % |
| inertia | 59 | 59 | 0 | 0 | 100.0 % |
| job | 46 | 46 | 0 | 0 | 100.0 % |
| listener | 26 | 26 | 0 | 0 | 100.0 % |
| mailable | 38 | 38 | 0 | 0 | 100.0 % |
| mcp | 53 | 53 | 0 | 0 | 100.0 % |
| middleware | 17 | 17 | 0 | 0 | 100.0 % |
| notification | 6 | 6 | 0 | 0 | 100.0 % |
| observer | 9 | 9 | 0 | 0 | 100.0 % |
| policy | 21 | 21 | 0 | 0 | 100.0 % |
| route | 397 | 397 | 0 | 0 | 100.0 % |
| schedule | 29 | 29 | 0 | 0 | 100.0 % |

</details>
<!-- parity-progress:end -->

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

## Features

- 🔐 **Privacy-first** — You own your data and we never sell it. Self-host it and point the AI at a [local model](#ai-provider) to keep it entirely on your own infrastructure
- 🏦 **Bank account management** — Track multiple accounts in one place, by hand, from an import, or synced straight from your bank with [open banking](#bank-connections-open-banking)
- 📊 **Transaction categorization** — Automatic and manual categorization
- 🤖 **Automation rules** — Set up rules to auto-categorize transactions
- 📈 **Financial insights** — Understand your spending patterns

## Tech Stack

- **Backend:** Laravel 13, PHP 8.5
- **Frontend:** React 19, Inertia.js v3, TypeScript
- **Styling:** Tailwind CSS v4
- **Database:** MySQL
- **Cache/Queue:** Redis
- **Testing:** Pest v4

## Design system

The interface follows a small design system built on shadcn/ui and Tailwind tokens:

- [`docs/design-system.md`](docs/design-system.md): the rules (tokens, components, amounts, charts, page patterns) and the catalog of known gaps.
- [whisper.money/design-system](https://whisper.money/design-system): live previews of the real components, with light/dark, privacy mode and chart-theme toggles.

## Running Locally

### Quick Start (Recommended)

The easiest way to get started is using our automated setup script:

```bash
bash <(curl -fsSL https://whisper.money/setup.sh)
```

After installation, just visit **<https://whisper.money.localhost>** in your browser.

### Manual Setup

If you prefer to set up manually:

1. **Clone the repository:**

```bash
git clone https://github.com/whisper-money/whisper-money.git
cd whisper-money
```

1. **Run the setup script:**

```bash
whispermoney install
```

### Available Commands

> **Important:** You must run `whispermoney install` before using any other command. If you skip the install step, commands like `start` will not work.

Once installed, you can use the `whispermoney` command for common tasks:

```bash
# Start all services
whispermoney start

# Stop all services
whispermoney stop

# Upgrade to latest version
whispermoney upgrade

# Interactive menu
whispermoney
```

### Development Server

For active development with hot reloading:

```bash
composer run dev
```

This will concurrently start:

- PHP development server (via [Portless](https://portless.sh) HTTPS proxy)
- Queue worker
- Log viewer (Pail)
- Vite dev server

The application will be available at **<https://dev.whisper.money.localhost>**. In git worktrees, the branch name is automatically prepended (e.g. `https://fix-ui.dev.whisper.money.localhost`).

## Running with Docker (Production Image)

For testing the production Docker image locally:

1. **Copy the production environment file:**

```bash
cp .env.production.example .env
```

1. **Start the services:**

```bash
docker compose -f docker-compose.production.yml up -d
```

The application will be available at `http://localhost:8080`.

To use a different port, set `APP_PORT`:

```bash
APP_PORT=3000 docker compose -f docker-compose.production.yml up -d
```

## Deploying to Coolify

Whisper Money can be easily deployed to [Coolify](https://coolify.io) using our Docker Compose template.

### Quick Deploy

1. In Coolify, create a new resource and select **Docker Compose**
2. Choose **Empty Compose File** as the source
3. Paste the contents from our template:
   👉 **[whisper-money.yaml](https://raw.githubusercontent.com/whisper-money/whisper-money/main/templates/coolify/whisper-money.yaml)**
4. Deploy!

The template includes:

- Whisper Money application container
- MySQL 8.0 database with health checks
- Persistent volumes for data and storage
- Auto-generated database credentials

### Required Environment Variables

| Variable         | Description                                                |
| ---------------- | ---------------------------------------------------------- |
| `RESEND_API_KEY` | Email service API key (for password resets, notifications) |

> **Note**: `APP_KEY` and `APP_URL` are auto-configured. The container generates an `APP_KEY` on first startup if not provided.

### Optional Environment Variables

| Variable                | Default | Description                                        |
| ----------------------- | ------- | -------------------------------------------------- |
| `DRIP_EMAILS_ENABLED`   | `true`  | Enable drip emails (welcome, onboarding, feedback) |
| `REGISTRATION_ENABLED`  | `true`  | Set to `false` to close public sign-ups (the `/register` routes return a 403 and every registration CTA is hidden) while keeping `/login` open |
| `SUBSCRIPTIONS_ENABLED` | `false` | Enable Stripe subscriptions                        |
| `STRIPE_KEY`            | -       | Stripe publishable key                             |
| `STRIPE_SECRET`         | -       | Stripe secret key                                  |
| `STRIPE_WEBHOOK_SECRET` | -       | Stripe webhook signing secret                      |
| `AI_PROVIDER`           | `gemini`| AI provider for every AI feature (`gemini`, `ollama`, `openai`, ...) |
| `ENABLEBANKING_APP_ID`  | -       | Enables [bank connections](#bank-connections-open-banking); blank leaves them off |
| `RUN_SCHEDULER`         | `true`  | Set to `false` to keep the scheduler stopped in this container (the queue workers still run). `true` or `false` only |
| `PASSPORT_PRIVATE_KEY` / `PASSPORT_PUBLIC_KEY` | - | OAuth signing keys. Blank: the container keeps a generated pair in `storage/keys/oauth-*.key` and reuses it on every deploy. To rotate it, delete `storage/keys/oauth-*.key` and `storage/oauth-*.key`, then restart |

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
| `ENABLEBANKING_PRIVATE_KEY_PATH` | -       | Path to the RSA private key, relative to the project root (e.g. `storage/keys/enablebanking.pem`)    |
| `ENABLEBANKING_REDIRECT_URL`     | -       | `${APP_URL}/open-banking/callback`                                                                   |

All three are required together. With any of them missing, open banking stays
off and nothing else is affected.

## AI Provider

Whisper Money's AI features (transaction categorization and automation-rule
suggestions) run on [`laravel/ai`](https://github.com/laravel/ai) and default to
Google **Gemini**. The provider is configurable independently of the model, so
you can point the app at **any text provider `laravel/ai` supports** — `gemini`,
`openai`, `anthropic`, `azure`, `groq`, `xai`, `deepseek`, `mistral`, a
self-hosted **[Ollama](https://ollama.com)** server, or `openai-compatible` for
any endpoint speaking the OpenAI API. Ollama is the headline case because it
keeps AI processing fully local and private — data never leaves your
infrastructure — but the switch is generic.

Each provider needs its own credentials configured for `laravel/ai` (e.g.
`GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or `OLLAMA_URL`). An
unknown or non-text provider fails fast when the AI feature runs.

| Variable                     | Default              | Description                                                            |
| ---------------------------- | -------------------- | --------------------------------------------------------------------- |
| `AI_PROVIDER`                | `gemini`             | Provider for all AI features. Set once to switch everything.          |
| `AI_SUGGESTIONS_PROVIDER`    | `AI_PROVIDER`        | Override the provider for rule suggestions only.                      |
| `AI_CATEGORIZATION_PROVIDER` | `AI_PROVIDER`        | Override the provider for transaction categorization only.            |
| `AI_REPORTS_PROVIDER`        | `AI_PROVIDER`        | Override the provider for the stats-report summaries only.            |
| `AI_SUGGESTIONS_MODEL`       | `gemini-flash-latest`| Model used for rule suggestions.                                      |
| `AI_CATEGORIZATION_MODEL`    | `gemini-flash-latest`| Model used for transaction categorization.                            |
| `AI_REPORTS_MODEL`           | `gemini-flash-latest`| Model used for the stats-report summaries.                            |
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
```

Make sure the model is pulled on the Ollama server first (`ollama pull gemma3:12b`).
Any other provider follows the same pattern: set `AI_PROVIDER`, that provider's
credentials, and the `*_MODEL` vars to one of its models. Gemini remains the
default, so existing deployments are unaffected.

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
```

`orcarouter/auto` lets OrcaRouter pick the model; naming one directly
(`provider/model-name`) works too. Any other OpenAI-compatible endpoint follows
the same shape — only the URL and the model names change.

## License

This work is licensed under a
[Creative Commons Attribution-NonCommercial 4.0 International License][cc-by-nc].

[cc-by-nc]: https://creativecommons.org/licenses/by-nc/4.0/
[cc-by-nc-shield]: https://img.shields.io/badge/License-CC%20BY--NC%204.0-lightgrey.svg
