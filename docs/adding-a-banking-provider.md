# Adding a banking sync provider

This guide explains how to add a banking or financial provider with its own API
to the sync pipeline. The example is called `Acme`; follow it top to bottom.

It is written so that **a human or an AI agent** can complete the integration
without prior context. **Part 1** makes the scheduled sync work. **Part 2** lets
a user connect an account from the app.

A bank reachable through Enable Banking needs none of this: it is already in the
connect flow's list.

---

## Architecture in one minute

| Piece | Responsibility | Lives in |
| --- | --- | --- |
| `SyncBankingConnectionJob` | **Orchestration**: deleted user, expiry and rate-limit checks, error handling, retries, the sync log, the connection's status. | `rust/src/jobs/banking.rs` |
| `<provider>::sync()` | **Provider work**: call the provider's API and write balances and transactions for each account. | `rust/src/services/banking/<provider>.rs` |
| `BankingProvider` | **What each provider is**: its stored name, credentials, default account type. | `rust/src/enums/banking.rs` |

The job's only provider-specific code is a `match` on `connection.provider` that
calls each provider's `sync()`. You add an arm there and leave the rest alone.

You do not decide how the user is told about a broken connection. Every path
that gives up on one (an expired consent, a 401 or 403, a sync that spent its
retries) goes through `require_user_action()`
(`rust/src/actions/open_banking.rs`), which sends one email per break and leaves
the state that the banner, the reminders and the connections page read. An
API-key provider's user is asked for new credentials; Enable Banking's, to
reconnect. API-key connections never expire.

Read `.ai/rules/banking.md` before writing the client: it says how a failure has
to be reported so a provider's bad afternoon doesn't kill the connection.

---

## Part 1: the sync

### Step 1: the enum

Add the case to `BankingProvider` and to its `ALL` (whose size goes up by one).
The value stored in `banking_connections.provider` is the name in lower case
(`acme`); the column is a string, so there is no migration.

`cargo check` then points at every `match` that needs an arm:

- `label()`: the name people read.
- `credential_fields()`: which inputs the provider asks for, the encrypted
  column each is stored in (`api_token` or `api_secret`) and its validation.
- the job, the credentials check and the factory, below.

It does **not** point at the methods with a default. Check that the default is
right: `default_account_type()` answers `Investment`, `plan_feature()` answers
`DirectIntegrations` and `uses_api_key()` answers `true`.

### Step 2: the client and the sync

Create `rust/src/services/banking/acme.rs` and declare it in `mod.rs` beside it.
Start from the closest provider:

- **Balances only** (an exchange or a broker): `bitpanda.rs`.
- **Balances and transactions**: `wise.rs` for the shape, but not for its error
  handling, which predates the shared transport.

The client wraps the HTTP calls. Build each request with `transport::client()`
and send it with `transport::send()`:

```rust
const BASE_URL: &str = "https://api.acme.com";
const PROVIDER: BankingProvider = BankingProvider::Acme;

pub struct AcmeClient {
    api_token: String,
}

impl AcmeClient {
    #[must_use]
    pub fn new(api_token: impl Into<String>) -> Self {
        Self {
            api_token: api_token.into(),
        }
    }

    pub async fn balances(&self) -> Result<Value, BankingError> {
        let request = transport::client(BASE_URL)
            .token(&self.api_token)
            .accept_json()
            .get("/v1/balances");
        let response = transport::send(PROVIDER, request, Some(log_failure)).await?;

        response
            .json()
            .map_err(|_| BankingError::Malformed("Acme's balances are not JSON".to_owned()))
    }
}

fn log_failure(response: &Response) {
    transport::log_failure("Acme", response);
}
```

`transport::send()` turns a timeout or a 5xx into `BankingError::Transient`,
which the job retries without holding it against the connection, and leaves 401,
403 and 429 for the job to act on. Retry a 429 around it, as
`BitpandaClient::get()` does.

The sync is a function the job calls:

```rust
pub async fn sync(connection: &BankingConnection, _is_first_sync: bool) -> laravel::Result<Value> {
    let client = AcmeClient::new(
        connection
            .api_token
            .as_ref()
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default(),
    );
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    for account in &accounts {
        sync_account(account, &client).await?;
    }

    Ok(json!([]))
}
```

- **The return value** is stored as the sync log's metadata: `json!([])` when
  there is nothing to tell, or something like Wise's count of transactions.
- **`is_first_sync`** is true on the connection's first sync and on a forced full
  one. Use it to backfill history once (`binance.rs`, `coinbase.rs`).
- **Skip an account without an `external_account_id`**: it isn't the provider's.
- **Amounts** are stored in the currency's minor units: `money::to_minor()`.

### Step 3: the job

Import the module in `rust/src/jobs/banking.rs` and add the arm:

```rust
BankingProvider::Acme => acme::sync(&self.connection, is_first_sync).await,
```

### Step 4: the factory

Add the provider's arm to `api_key_credentials()` in
`rust/src/models/banking_connection.rs`. Tests then build a connection with
`BankingConnection::factory().api_key_provider(BankingProvider::Acme)`.

### Step 5: the tests

- **`rust/tests/acme.rs`**, modelled on `bitpanda.rs`: what a sync writes, the
  job over a connection, and the client's retries. Fake the provider's HTTP; no
  test reaches it. Declare the file in `rust/tests/suites/banking.rs`, or it
  never runs.
- **`rust/tests/api_key_clients.rs`**: add the provider to its lists. They check
  what every API-key client owes the job: a timeout and a 500 are transient, a
  401, 403 or 429 is not, and an account without an external id is skipped.

```bash
cd rust
cargo test --features test-hooks --test banking acme::
cargo test --features test-hooks --test banking api_key_clients::
```

---

## Part 2: connecting from the app

1. **The handler**: `rust/src/http/handlers/open_banking/acme.rs`, declared in
   its `mod.rs`. `connect::connect()` does the shared work (plan gate, checking
   the credentials, creating the connection and its pending accounts); the
   handler gives it the provider, a call that proves the credentials and how to
   list the accounts. `bitpanda.rs` is the one to copy for an exchange, which is
   one portfolio account (`connect::crypto_portfolio()`); `indexa_capital.rs`,
   for one with several accounts.

2. **The route**: `POST /open-banking/acme/connect` in `rust/src/routes/web.rs`,
   next to the others, and its line in `rust/resources/wayfinder/routes.txt`.
   Then, in `rust/`:

   ```bash
   UPDATE_WAYFINDER_FIXTURE=1 cargo test --features test-hooks --test console wayfinder::
   ```

3. **New credentials for a connection that has them**: an arm in
   `provider_accepts()` (`rust/src/http/handlers/open_banking/connections.rs`)
   with a cheap authenticated call.

4. **The frontend**: one entry in `CONNECT_PROVIDERS`
   (`resources/js/lib/connect-providers.tsx`). It drives the connect dialog, the
   inline flow and the update-credentials dialog: don't touch those. Each field's
   `key` is the name of the input the backend validates, so it must match
   `credential_fields()`. Some of its options:

   - `onlyCountry`: offered only when connecting from that country (Indexa: `'ES'`).
   - `sendsCountry`: also sends the chosen `country`. Needed when the handler
     uses `validated_exchange_credentials()`.
   - `sendsTransactions`: whether it brings movements or only balances, which
     decides what the screen promises.
   - `betaUntil`: the date the beta badge goes away. A test fails once it has
     passed.

   Its copy is plain English translated when it renders, so add the Spanish to
   `lang/es.json`; `connect-providers.test.ts` fails if it's missing.

5. **The integrations page**: add the provider, with the same name and logo, to
   `api_providers` in `rust/resources/marketing/content.json`. A test in
   `rust/tests/shared_files.rs` compares it with `CONNECT_PROVIDERS`. Add it too to the `/integrations` and
   `/integraciones` visits of `rust/tests/fixtures/public-pages-by-php.json`, or
   `public_pages_parity` fails.

The mapping of the provider's accounts onto the user's needs nothing: it uses
`default_account_type()`.

---

## Checklist

Sync (Part 1):

- [ ] `BankingProvider::Acme`, in `ALL` too, and its arms and defaults
- [ ] `services/banking/acme.rs`, over `transport`
- [ ] the job's arm
- [ ] the factory's arm
- [ ] `tests/acme.rs`, declared in its suite, and `tests/api_key_clients.rs`

Connecting (Part 2):

- [ ] handler, route and `routes.txt`
- [ ] `provider_accepts()` arm
- [ ] `CONNECT_PROVIDERS` entry and its Spanish
- [ ] `api_providers` in the marketing content, and the public pages' fixture

Before finalizing:

```bash
cd rust
cargo fmt
cargo clippy --all-targets --features test-hooks -- -D warnings
cargo test --features test-hooks --test banking
cargo test --features test-hooks --test web -- shared_files:: public_pages_parity:: # answers 409 with a built public/build: move it away
cd .. && bun run format && bun run lint && bun run test
```
