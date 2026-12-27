---
paths:
  - 'rust/src/services/banking/**'
  - 'rust/src/jobs/banking.rs'
---

# Banking

## Route a banking client's HTTP calls through transport.rs
A banking client must not let a transport failure escape raw. `SyncBankingConnectionJob` (`record_temporary_error()` in `rust/src/jobs/banking.rs`) charges `consecutive_sync_failures` for anything that is not a `BankingError::Transient` (or our own app's credentials failing), and running that budget out drops the connection out of every future scheduled sync, with no way back but the user reconnecting. A raw connection error therefore turns a provider blip into a dead connection, and gets the user "an unexpected error occurred" instead of "temporarily unavailable".

Use `rust/src/services/banking/transport.rs`: build the request with `transport::client()` (it sets the timeout) and send it with `transport::send()`. A timeout and a 5xx become `Transient`; 401, 403 and 429 stay `BankingError::Http` because the job acts on those. A client that can't go through `send()` translates with `transport::translated()` and `transport::failed()`, as `indexa_capital.rs` does.

Two traps:
- Retry a 429 **around** `transport::send()`, on the error it returns (`BitpandaClient::get()`), so each attempt is translated and a rate limit is still recognisable as one.
- Cover every path, public endpoints included: Binance's ticker prices need no signature and once bypassed the shared helper.

`wise.rs` and `enable_banking.rs` classify failures on their own. Do not add a third hand-rolled copy.
