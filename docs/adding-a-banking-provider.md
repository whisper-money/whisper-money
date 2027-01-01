# Adding a banking provider

Only for a provider with its own API: a bank reachable through Enable Banking is already in the connect flow.

Add the variant to `BankingProvider` (`rust/src/enums/banking.rs`) and run `cargo check --features test-hooks --tests` in `rust/`: the compiler lists the `match`es that need it (label, credentials, sync, credential update, factory). Copy `bitpanda.rs` for a provider that only gives balances. For one with transactions, follow the shape of `wise.rs` but not its error handling, which predates `transport`.

The compiler doesn't ask for these:

- `BankingProvider::ALL`, and the methods with a default: `default_account_type()` answers `Investment`, `plan_feature()` `DirectIntegrations`, `uses_api_key()` `true` and `transaction_source()` `None`, which is wrong for a provider that brings transactions: the app would never show the new ones after a sync.
- The client in `rust/src/services/banking/`, on `transport::client` and `transport::send` for every request (a test only checks that the file uses them). They turn an outage into a transient failure; a raw one spends the connection's retries until it never syncs again. To wait out a 429, take the pauses from `transport::retry_pauses()`: there are none in the sync that opening the app starts, which a rate limit has to end at once.
- In its `sync()`: skip an account without an `external_account_id`, store amounts with `money::to_minor()`, and backfill history only when `is_first_sync`.
- The connect handler (`rust/src/http/handlers/open_banking/`), its route, and the route's line in `rust/resources/wayfinder/routes.txt`.
- The entry in `CONNECT_PROVIDERS` (`resources/js/lib/connect-providers.tsx`), which draws the form and sends it: each field's `key` must be the input `credential_fields()` validates. A handler that uses `validated_exchange_credentials()` needs `sendsCountry`, and a provider that brings transactions, `sendsTransactions`.
- `api_providers` in `rust/resources/marketing/content.json` and the integrations visits of `rust/tests/fixtures/public-pages.json` (tests fail without them; `public_pages_parity` answers 409 while `public/build` exists: move it away).
- Tests of the sync, like `rust/tests/bitpanda.rs`, in the `banking` suite, and the provider in the lists of `rust/tests/api_key_clients.rs`, which check how every client reports a failure.
