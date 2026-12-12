<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **35.3 %** | 2,097 of 5,935 tests passing on PHP pass against Rust |
| Inventory | **35.1 %** | 385 done and 51 partial of 1,168 items |
| Schema | **100.0 %** | 86 of 86 tables identical (floor 100.0 %) |
| Coverage | 99.9 % | 1 inventory items no test covers |
| Baseline | 2,097 tests | 0 regressions, 0 waived |
| Vacuous | 88 tests | pass against Rust without reaching a Rust route: not counted |

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Browser | 300 | 190 | 63.3 % |
| Feature | 5,414 | 1,866 | 34.5 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 197 | 41 | 20.8 % |

</details>

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| api-resource | 27 | 0 | 0 | 0.0 % |
| command | 75 | 5 | 1 | 7.3 % |
| config | 137 | 15 | 0 | 10.9 % |
| enum | 83 | 70 | 1 | 84.9 % |
| event | 3 | 3 | 0 | 100.0 % |
| feature | 3 | 3 | 0 | 100.0 % |
| form-request | 151 | 52 | 11 | 38.1 % |
| inertia | 59 | 30 | 3 | 53.4 % |
| job | 45 | 8 | 1 | 18.9 % |
| listener | 24 | 8 | 3 | 39.6 % |
| mailable | 38 | 2 | 0 | 5.3 % |
| mcp | 53 | 0 | 0 | 0.0 % |
| middleware | 24 | 9 | 3 | 43.8 % |
| notification | 6 | 3 | 0 | 50.0 % |
| observer | 5 | 2 | 1 | 50.0 % |
| policy | 21 | 21 | 0 | 100.0 % |
| route | 386 | 153 | 27 | 43.1 % |
| schedule | 28 | 1 | 0 | 3.6 % |

</details>

<details><summary>Inventory by domain</summary>

| Domain | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| Actions/Fortify | 3 | 0 | 0 | 0.0 % |
| Actions/Subscription | 2 | 0 | 0 | 0.0 % |
| Console/Commands | 98 | 6 | 1 | 6.6 % |
| Enums | 84 | 70 | 1 | 83.9 % |
| Events | 3 | 3 | 0 | 100.0 % |
| Features | 3 | 3 | 0 | 100.0 % |
| Http/Controllers | 156 | 70 | 11 | 48.4 % |
| Http/Controllers/Admin | 18 | 0 | 0 | 0.0 % |
| Http/Controllers/Ai | 10 | 0 | 0 | 0.0 % |
| Http/Controllers/Api | 90 | 29 | 13 | 39.4 % |
| Http/Controllers/Auth | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Dashboards | 9 | 0 | 0 | 0.0 % |
| Http/Controllers/Forecast | 12 | 0 | 0 | 0.0 % |
| Http/Controllers/OAuth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/OpenBanking | 27 | 0 | 0 | 0.0 % |
| Http/Controllers/Settings | 60 | 45 | 3 | 77.5 % |
| Http/Controllers/Sync | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Widgets | 6 | 0 | 0 | 0.0 % |
| Http/Middleware | 8 | 0 | 0 | 0.0 % |
| Http/Requests | 42 | 22 | 6 | 59.5 % |
| Http/Requests/Ai | 2 | 0 | 0 | 0.0 % |
| Http/Requests/Api | 45 | 11 | 3 | 27.8 % |
| Http/Requests/Dashboards | 7 | 0 | 0 | 0.0 % |
| Http/Requests/Forecast | 13 | 0 | 0 | 0.0 % |
| Http/Requests/OpenBanking | 13 | 0 | 0 | 0.0 % |
| Http/Requests/Settings | 24 | 19 | 2 | 83.3 % |
| Http/Requests/Widgets | 5 | 0 | 0 | 0.0 % |
| Http/Resources/V1 | 27 | 0 | 0 | 0.0 % |
| Jobs | 26 | 8 | 1 | 32.7 % |
| Jobs/Drip | 20 | 0 | 0 | 0.0 % |
| Listeners | 20 | 5 | 3 | 32.5 % |
| Mail | 20 | 4 | 0 | 20.0 % |
| Mail/Drip | 22 | 0 | 0 | 0.0 % |
| Mcp/Resources | 1 | 0 | 0 | 0.0 % |
| Mcp/Tools | 52 | 0 | 0 | 0.0 % |
| Models | 13 | 4 | 0 | 30.8 % |
| Models/Concerns | 2 | 1 | 1 | 75.0 % |
| Notifications | 7 | 3 | 0 | 42.9 % |
| Policies | 21 | 21 | 0 | 100.0 % |
| Providers | 14 | 8 | 0 | 57.1 % |
| Services | 8 | 2 | 0 | 25.0 % |
| Services/Achievements | 5 | 5 | 0 | 100.0 % |
| Services/Ai | 33 | 2 | 0 | 6.1 % |
| Services/Banking | 1 | 0 | 0 | 0.0 % |
| Services/Browser | 1 | 1 | 0 | 100.0 % |
| Services/Forecast | 1 | 0 | 0 | 0.0 % |
| Services/MonthlySummary | 6 | 0 | 0 | 0.0 % |
| Services/Newsletter | 1 | 0 | 0 | 0.0 % |
| Services/Subscriptions | 6 | 0 | 0 | 0.0 % |
| Services/Widgets | 5 | 0 | 0 | 0.0 % |
| Support | 1 | 0 | 0 | 0.0 % |
| Support/Documentation | 1 | 0 | 0 | 0.0 % |
| bootstrap | 12 | 5 | 2 | 50.0 % |
| routes | 44 | 10 | 0 | 22.7 % |
| vendor/inertiajs/inertia-laravel | 1 | 0 | 0 | 0.0 % |
| vendor/laravel/cashier | 2 | 0 | 0 | 0.0 % |
| vendor/laravel/fortify | 24 | 21 | 3 | 93.8 % |
| vendor/laravel/framework | 12 | 5 | 1 | 45.8 % |
| vendor/laravel/mcp | 11 | 0 | 0 | 0.0 % |
| vendor/laravel/passport | 5 | 0 | 0 | 0.0 % |

</details>

<details><summary>Gaps: inventory items no test covers</summary>

See `parity/gaps.json` for the items.

| Kind | Items |
| --- | --- |
| route | 1 |

</details>

<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (88)</summary>

Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don't count as passing nor join the baseline. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Browser/RenderWidgetTest.php` | 10 |
| `tests/Feature/Parity/RustHooksTest.php` | 6 |
| `tests/Feature/Api/V1/TransactionsTest.php` | 5 |
| `tests/Feature/Api/V1/AccountsTest.php` | 4 |
| `tests/Feature/Forecast/ForecastReviewTest.php` | 4 |
| `tests/Feature/AdminTest.php` | 3 |
| `tests/Feature/Api/V1/BalancesTest.php` | 3 |
| `tests/Feature/Api/V1/CrossCuttingTest.php` | 3 |
| `tests/Feature/Forecast/ForecastEditingTest.php` | 3 |
| `tests/Feature/Forecast/ForecastPageTest.php` | 3 |
| `tests/Feature/IntegrationRequestTest.php` | 3 |
| `tests/Feature/Widgets/WidgetRoutesTest.php` | 3 |
| `tests/Browser/Parity/RustBrowserSessionTest.php` | 2 |
| `tests/Feature/AdminIntegrationRequestTest.php` | 2 |
| `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php` | 2 |
| `tests/Feature/ComparisonPageTest.php` | 2 |
| `tests/Feature/Forecast/RecurringChargeDetailTest.php` | 2 |
| `tests/Feature/Forecast/RecurringChargesInTransactionsTest.php` | 2 |
| `tests/Feature/Settings/ApiTokenTest.php` | 2 |
| `tests/Feature/Admin/AdminUsersPageTest.php` | 1 |

…and 23 more.

</details>

<details><summary>Vacuous tests: 88</summary>

- `tests/Browser/Parity/RustBrowserSessionTest.php::it browses as a guest without actingAs()`
- `tests/Browser/Parity/RustBrowserSessionTest.php::it logs the browser in as the user actingAs() names`
- `tests/Browser/RenderWidgetTest.php::it answers with the error a widget throws while rendering`
- `tests/Browser/RenderWidgetTest.php::it draws a chart widget with the user's data in its desktop cell and on a phone`
- `tests/Browser/RenderWidgetTest.php::it draws a responsive widget clean on both, compact only on the phone`
- `tests/Browser/RenderWidgetTest.php::it draws every dialog open at its real size with open_dialogs, its lazy data loaded, the cell unchanged`
- `tests/Browser/RenderWidgetTest.php::it draws the cell alone by default, its dialogs closed`
- `tests/Browser/RenderWidgetTest.php::it refuses every request but the page itself, local files included`
- `tests/Browser/RenderWidgetTest.php::it reports text cut short and content the cell clips`
- `tests/Browser/RenderWidgetTest.php::it says when a chart draws no series`
- `tests/Browser/RenderWidgetTest.php::it says when a chart has no height to draw in`
- `tests/Browser/RenderWidgetTest.php::it says when a widget that fits the desktop is too wide for the phone`
- `tests/Feature/Admin/AdminUsersPageTest.php::a signed-in user who is not the admin gets a 404`
- `tests/Feature/AdminIntegrationRequestTest.php::a non-admin cannot change a request status`
- `tests/Feature/AdminIntegrationRequestTest.php::a non-admin cannot open the integration requests page`
- `tests/Feature/AdminTest.php::a signed-in user who is not the admin gets a 404, not a 403`
- `tests/Feature/AdminTest.php::nobody is an admin while ADMIN_EMAIL is unset`
- `tests/Feature/AdminTest.php::the commands page is a 404 for anyone but the admin`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it does not leak another user's categorization progress`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it returns 404 from the status endpoint for an unknown job`
- `tests/Feature/Api/V1/AccountsTest.php::list > it answers 404 for another member's account of a shared space`
- `tests/Feature/Api/V1/AccountsTest.php::show > it answers 404 for an id that is not a uuid`
- `tests/Feature/Api/V1/AccountsTest.php::update > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/AccountsTest.php::update > it answers 404 for an account owned by another member of the space`
- `tests/Feature/Api/V1/AutomationRulesTest.php::ownership > it answers 404 for another member's rule of a shared space, on read, write, preview and apply`
- `tests/Feature/Api/V1/BalancesTest.php::list > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/BalancesTest.php::list > it answers 404 for the balances of another member's account of a shared space`
- `tests/Feature/Api/V1/BalancesTest.php::record > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/BudgetsTest.php::show > it 404s on someone else's budget and on an id that is not one`
- `tests/Feature/Api/V1/CategoriesTest.php::ownership > it answers 404 for another member's category of a shared space, on read and write`
- `tests/Feature/Api/V1/CrossCuttingTest.php::CORS > it answers a preflight from any origin on the public API, without credentials`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers a wrong method with the JSON error shape`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers an unknown endpoint with the JSON error shape, even without an Accept header`
- `tests/Feature/Api/V1/LabelsTest.php::ownership > it answers 404 for another member's label of a shared space, on read and write`
- `tests/Feature/Api/V1/OpenApiSpecTest.php::it does not register the Scramble UI or its own spec route`
- `tests/Feature/Api/V1/TransactionsTest.php::delete > it answers 404 for a transaction of another user`
- `tests/Feature/Api/V1/TransactionsTest.php::labels > it answers 404 for a transaction of another user`
- `tests/Feature/Api/V1/TransactionsTest.php::ownership > it answers 404 for another member's transaction of a shared space, on read and write`
- `tests/Feature/Api/V1/TransactionsTest.php::show > it answers 404 for a transaction of another user, another space or no transaction at all`
- `tests/Feature/Api/V1/TransactionsTest.php::update > it answers 404 for a transaction of another user`
- `tests/Feature/ComparisonPageTest.php::a slug from one language does not resolve under the other`
- `tests/Feature/ComparisonPageTest.php::an unknown comparison slug is not found in either language`
- `tests/Feature/Dashboards/CustomDashboardsLifecycleTest.php::off the paid plan > it still answers 404 for a widget that is not the user's`
- `tests/Feature/Dashboards/DashboardManagementTest.php::ownership > it does not reach a widget through another dashboard`
- `tests/Feature/DocumentationTest.php::it returns not found for unknown pages, in html and in markdown`
- `tests/Feature/Forecast/ForecastAccountsByTypeTest.php::with the Forecast flag off > it has no forecast page and its settings route is not reached`
- `tests/Feature/Forecast/ForecastAllAccountsTest.php::with the Forecast flag off > it does not have the view`
- `tests/Feature/Forecast/ForecastBalanceTrendTest.php::it leaves everything as it was with the Forecast flag off`
- `tests/Feature/Forecast/ForecastEditingTest.php::changing a line > it never reaches another user's line, or one in another space`
- `tests/Feature/Forecast/ForecastEditingTest.php::the account settings > it never reaches another user's account`
- …and 38 more (see `parity/scorecard.json`).

</details>

<details><summary>In-process tests without a Rust port (2,688)</summary>

They don't run against Rust: port them to `cargo test` and set `rust_port` in `parity/tests.json`. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Feature/Mcp/McpWriteToolsTest.php` | 85 |
| `tests/Feature/OpenBanking/SyncBankingConnectionJobTest.php` | 55 |
| `tests/Feature/Mcp/McpDashboardToolsTest.php` | 52 |
| `tests/Feature/OpenBanking/AuthorizationControllerTest.php` | 44 |
| `tests/Feature/Parity/RemoteDriverTest.php` | 41 |
| `tests/Feature/SubscriptionCancellationFlowTest.php` | 39 |
| `tests/Feature/SubscriptionPauseTest.php` | 39 |
| `tests/Feature/OpenBanking/SyncRetryAndLoggingTest.php` | 36 |
| `tests/Feature/MonthlySummary/MonthlySummaryEmailTest.php` | 33 |
| `tests/Feature/Console/BankHealthCommandTest.php` | 30 |
| `tests/Feature/OpenBanking/TransactionSyncServiceTest.php` | 29 |
| `tests/Feature/Parity/RemoteHooksTest.php` | 28 |
| `tests/Feature/Parity/Score/ParityScoreCommandTest.php` | 26 |
| `tests/Feature/Mcp/McpToolsTest.php` | 25 |
| `tests/Feature/Dunning/SyncFailedInvoicesFromStripeTest.php` | 24 |
| `tests/Feature/Console/SendUpdateEmailCommandTest.php` | 22 |
| `tests/Feature/Forecast/ForecastReviewTest.php` | 22 |
| `tests/Feature/Console/SendInactiveBankedEmailsCommandTest.php` | 21 |
| `tests/Feature/Listeners/SendTrialEndingEmailTest.php` | 21 |
| `tests/Feature/OpenBanking/EnableBankingProviderTest.php` | 21 |

…and 343 more.

</details>

