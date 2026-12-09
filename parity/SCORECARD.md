<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **1.4 %** | 76 of 5,474 tests passing on PHP pass against Rust |
| Inventory | **0.3 %** | 1 done and 4 partial of 1,167 items |
| Schema | **0.0 %** | 0 of 86 tables identical (floor 0.0 %) |
| Coverage | 96.9 % | 28 inventory items no test covers |
| Baseline | 76 tests | 0 regressions, 0 waived |

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Feature | 5,262 | 76 | 1.4 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 188 | 0 | 0.0 % |

</details>

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| api-resource | 27 | 0 | 0 | 0.0 % |
| command | 74 | 0 | 0 | 0.0 % |
| config | 137 | 0 | 0 | 0.0 % |
| enum | 83 | 0 | 0 | 0.0 % |
| event | 3 | 0 | 0 | 0.0 % |
| feature | 3 | 0 | 0 | 0.0 % |
| form-request | 151 | 0 | 0 | 0.0 % |
| inertia | 59 | 0 | 2 | 1.7 % |
| job | 45 | 0 | 0 | 0.0 % |
| listener | 24 | 0 | 0 | 0.0 % |
| mailable | 38 | 0 | 0 | 0.0 % |
| mcp | 53 | 0 | 0 | 0.0 % |
| middleware | 24 | 0 | 0 | 0.0 % |
| notification | 6 | 0 | 0 | 0.0 % |
| observer | 5 | 0 | 0 | 0.0 % |
| policy | 21 | 0 | 0 | 0.0 % |
| route | 386 | 1 | 2 | 0.5 % |
| schedule | 28 | 0 | 0 | 0.0 % |

</details>

<details><summary>Inventory by domain</summary>

| Domain | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| Actions/Fortify | 3 | 0 | 0 | 0.0 % |
| Actions/Subscription | 2 | 0 | 0 | 0.0 % |
| Console/Commands | 97 | 0 | 0 | 0.0 % |
| Enums | 84 | 0 | 0 | 0.0 % |
| Events | 3 | 0 | 0 | 0.0 % |
| Features | 3 | 0 | 0 | 0.0 % |
| Http/Controllers | 156 | 0 | 0 | 0.0 % |
| Http/Controllers/Admin | 18 | 0 | 0 | 0.0 % |
| Http/Controllers/Ai | 10 | 0 | 0 | 0.0 % |
| Http/Controllers/Api | 90 | 0 | 0 | 0.0 % |
| Http/Controllers/Auth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/Dashboards | 9 | 0 | 0 | 0.0 % |
| Http/Controllers/Forecast | 12 | 0 | 0 | 0.0 % |
| Http/Controllers/OAuth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/OpenBanking | 27 | 0 | 0 | 0.0 % |
| Http/Controllers/Settings | 60 | 0 | 0 | 0.0 % |
| Http/Controllers/Sync | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/Widgets | 6 | 0 | 0 | 0.0 % |
| Http/Middleware | 8 | 0 | 0 | 0.0 % |
| Http/Requests | 42 | 0 | 0 | 0.0 % |
| Http/Requests/Ai | 2 | 0 | 0 | 0.0 % |
| Http/Requests/Api | 45 | 0 | 0 | 0.0 % |
| Http/Requests/Dashboards | 7 | 0 | 0 | 0.0 % |
| Http/Requests/Forecast | 13 | 0 | 0 | 0.0 % |
| Http/Requests/OpenBanking | 13 | 0 | 0 | 0.0 % |
| Http/Requests/Settings | 24 | 0 | 0 | 0.0 % |
| Http/Requests/Widgets | 5 | 0 | 0 | 0.0 % |
| Http/Resources/V1 | 27 | 0 | 0 | 0.0 % |
| Jobs | 26 | 0 | 0 | 0.0 % |
| Jobs/Drip | 20 | 0 | 0 | 0.0 % |
| Listeners | 20 | 0 | 0 | 0.0 % |
| Mail | 20 | 0 | 0 | 0.0 % |
| Mail/Drip | 22 | 0 | 0 | 0.0 % |
| Mcp/Resources | 1 | 0 | 0 | 0.0 % |
| Mcp/Tools | 52 | 0 | 0 | 0.0 % |
| Models | 13 | 0 | 0 | 0.0 % |
| Models/Concerns | 2 | 0 | 0 | 0.0 % |
| Notifications | 7 | 0 | 0 | 0.0 % |
| Policies | 21 | 0 | 0 | 0.0 % |
| Providers | 14 | 0 | 0 | 0.0 % |
| Services | 8 | 0 | 0 | 0.0 % |
| Services/Achievements | 5 | 0 | 0 | 0.0 % |
| Services/Ai | 33 | 0 | 0 | 0.0 % |
| Services/Banking | 1 | 0 | 0 | 0.0 % |
| Services/Browser | 1 | 0 | 0 | 0.0 % |
| Services/Forecast | 1 | 0 | 0 | 0.0 % |
| Services/MonthlySummary | 6 | 0 | 0 | 0.0 % |
| Services/Newsletter | 1 | 0 | 0 | 0.0 % |
| Services/Subscriptions | 6 | 0 | 0 | 0.0 % |
| Services/Widgets | 5 | 0 | 0 | 0.0 % |
| Support | 1 | 0 | 0 | 0.0 % |
| Support/Documentation | 1 | 0 | 0 | 0.0 % |
| bootstrap | 12 | 0 | 0 | 0.0 % |
| routes | 44 | 0 | 4 | 4.5 % |
| vendor/inertiajs/inertia-laravel | 1 | 0 | 0 | 0.0 % |
| vendor/laravel/cashier | 2 | 0 | 0 | 0.0 % |
| vendor/laravel/fortify | 24 | 0 | 0 | 0.0 % |
| vendor/laravel/framework | 12 | 1 | 0 | 8.3 % |
| vendor/laravel/mcp | 11 | 0 | 0 | 0.0 % |
| vendor/laravel/passport | 5 | 0 | 0 | 0.0 % |

</details>

<details><summary>Gaps: inventory items no test covers</summary>

See `parity/gaps.json` for the items.

| Kind | Items |
| --- | --- |
| command | 3 |
| inertia | 1 |
| mailable | 3 |
| middleware | 1 |
| policy | 1 |
| route | 19 |

</details>

<details><summary>In-process tests without a Rust port (3,085)</summary>

They don't run against Rust: port them to `cargo test` and set `rust_port` in `parity/tests.json`. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Feature/Mcp/McpWriteToolsTest.php` | 85 |
| `tests/Feature/OpenBanking/SyncBankingConnectionJobTest.php` | 55 |
| `tests/Feature/Mcp/McpDashboardToolsTest.php` | 52 |
| `tests/Feature/OpenBanking/AuthorizationControllerTest.php` | 44 |
| `tests/Feature/BudgetTransactionServiceTest.php` | 40 |
| `tests/Feature/SubscriptionPauseTest.php` | 40 |
| `tests/Feature/SubscriptionCancellationFlowTest.php` | 39 |
| `tests/Feature/OpenBanking/SyncRetryAndLoggingTest.php` | 36 |
| `tests/Feature/CreditCardStatementTest.php` | 34 |
| `tests/Feature/MonthlySummary/MonthlySummaryEmailTest.php` | 33 |
| `tests/Feature/BalanceLookupTest.php` | 31 |
| `tests/Feature/Console/BankHealthCommandTest.php` | 30 |
| `tests/Feature/OpenBanking/TransactionSyncServiceTest.php` | 29 |
| `tests/Feature/Parity/RemoteDriverTest.php` | 28 |
| `tests/Feature/Parity/RemoteHooksTest.php` | 28 |
| `tests/Feature/Mcp/McpToolsTest.php` | 25 |
| `tests/Feature/Dunning/SyncFailedInvoicesFromStripeTest.php` | 24 |
| `tests/Feature/Console/SendInactiveBankedEmailsCommandTest.php` | 22 |
| `tests/Feature/Console/SendUpdateEmailCommandTest.php` | 22 |
| `tests/Feature/Forecast/ForecastReviewTest.php` | 22 |

…and 388 more.

</details>

