<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **46.2 %** | 2,740 of 5,935 tests passing on PHP pass against Rust |
| Inventory | **44.7 %** | 494 done and 57 partial of 1,168 items |
| Schema | **100.0 %** | 86 of 86 tables identical (floor 100.0 %) |
| Coverage | 99.9 % | 1 inventory items no test covers |
| Baseline | 2,740 tests | 0 regressions, 0 waived |
| Vacuous | 53 tests | pass against Rust without reaching a Rust route: not counted |

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Browser | 300 | 191 | 63.7 % |
| Feature | 5,414 | 2,465 | 45.5 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 197 | 84 | 42.6 % |

</details>

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| api-resource | 27 | 0 | 0 | 0.0 % |
| command | 75 | 9 | 2 | 13.3 % |
| config | 137 | 36 | 0 | 26.3 % |
| enum | 83 | 72 | 1 | 87.3 % |
| event | 3 | 3 | 0 | 100.0 % |
| feature | 3 | 3 | 0 | 100.0 % |
| form-request | 151 | 72 | 14 | 52.3 % |
| inertia | 59 | 34 | 2 | 59.3 % |
| job | 45 | 12 | 3 | 30.0 % |
| listener | 24 | 10 | 1 | 43.8 % |
| mailable | 38 | 5 | 1 | 14.5 % |
| mcp | 53 | 0 | 0 | 0.0 % |
| middleware | 24 | 9 | 3 | 43.8 % |
| notification | 6 | 5 | 0 | 83.3 % |
| observer | 5 | 2 | 1 | 50.0 % |
| policy | 21 | 21 | 0 | 100.0 % |
| route | 386 | 197 | 29 | 54.8 % |
| schedule | 28 | 4 | 0 | 14.3 % |

</details>

<details><summary>Inventory by domain</summary>

| Domain | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| Actions/Fortify | 3 | 0 | 0 | 0.0 % |
| Actions/Subscription | 2 | 0 | 0 | 0.0 % |
| Console/Commands | 98 | 19 | 2 | 20.4 % |
| Enums | 84 | 72 | 1 | 86.3 % |
| Events | 3 | 3 | 0 | 100.0 % |
| Features | 3 | 3 | 0 | 100.0 % |
| Http/Controllers | 156 | 77 | 9 | 52.2 % |
| Http/Controllers/Admin | 18 | 0 | 0 | 0.0 % |
| Http/Controllers/Ai | 10 | 4 | 0 | 40.0 % |
| Http/Controllers/Api | 90 | 42 | 16 | 55.6 % |
| Http/Controllers/Auth | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Dashboards | 9 | 0 | 0 | 0.0 % |
| Http/Controllers/Forecast | 12 | 12 | 0 | 100.0 % |
| Http/Controllers/OAuth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/OpenBanking | 27 | 0 | 0 | 0.0 % |
| Http/Controllers/Settings | 60 | 57 | 3 | 97.5 % |
| Http/Controllers/Sync | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Widgets | 6 | 0 | 0 | 0.0 % |
| Http/Middleware | 8 | 0 | 0 | 0.0 % |
| Http/Requests | 42 | 22 | 6 | 59.5 % |
| Http/Requests/Ai | 2 | 0 | 0 | 0.0 % |
| Http/Requests/Api | 45 | 17 | 6 | 44.4 % |
| Http/Requests/Dashboards | 7 | 0 | 0 | 0.0 % |
| Http/Requests/Forecast | 13 | 13 | 0 | 100.0 % |
| Http/Requests/OpenBanking | 13 | 0 | 0 | 0.0 % |
| Http/Requests/Settings | 24 | 20 | 2 | 87.5 % |
| Http/Requests/Widgets | 5 | 0 | 0 | 0.0 % |
| Http/Resources/V1 | 27 | 0 | 0 | 0.0 % |
| Jobs | 26 | 11 | 2 | 46.2 % |
| Jobs/Drip | 20 | 2 | 1 | 12.5 % |
| Listeners | 20 | 7 | 1 | 37.5 % |
| Mail | 20 | 6 | 1 | 32.5 % |
| Mail/Drip | 22 | 3 | 0 | 13.6 % |
| Mcp/Resources | 1 | 0 | 0 | 0.0 % |
| Mcp/Tools | 52 | 0 | 0 | 0.0 % |
| Models | 13 | 5 | 0 | 38.5 % |
| Models/Concerns | 2 | 1 | 1 | 75.0 % |
| Notifications | 7 | 5 | 0 | 71.4 % |
| Policies | 21 | 21 | 0 | 100.0 % |
| Providers | 14 | 8 | 0 | 57.1 % |
| Services | 8 | 2 | 0 | 25.0 % |
| Services/Achievements | 5 | 5 | 0 | 100.0 % |
| Services/Ai | 33 | 9 | 0 | 27.3 % |
| Services/Banking | 1 | 0 | 0 | 0.0 % |
| Services/Browser | 1 | 1 | 0 | 100.0 % |
| Services/Forecast | 1 | 0 | 0 | 0.0 % |
| Services/MonthlySummary | 6 | 1 | 0 | 16.7 % |
| Services/Newsletter | 1 | 0 | 0 | 0.0 % |
| Services/Subscriptions | 6 | 0 | 0 | 0.0 % |
| Services/Widgets | 5 | 0 | 0 | 0.0 % |
| Support | 1 | 0 | 0 | 0.0 % |
| Support/Documentation | 1 | 0 | 0 | 0.0 % |
| bootstrap | 12 | 5 | 2 | 50.0 % |
| routes | 44 | 13 | 0 | 29.5 % |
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

<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (53)</summary>

Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don't count as passing nor join the baseline. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Browser/RenderWidgetTest.php` | 10 |
| `tests/Feature/Parity/RustHooksTest.php` | 6 |
| `tests/Feature/Api/V1/TransactionsTest.php` | 5 |
| `tests/Feature/AdminTest.php` | 3 |
| `tests/Feature/Api/V1/CrossCuttingTest.php` | 3 |
| `tests/Feature/IntegrationRequestTest.php` | 3 |
| `tests/Feature/Widgets/WidgetRoutesTest.php` | 3 |
| `tests/Browser/Parity/RustBrowserSessionTest.php` | 2 |
| `tests/Feature/AdminIntegrationRequestTest.php` | 2 |
| `tests/Feature/ComparisonPageTest.php` | 2 |
| `tests/Feature/Admin/AdminUsersPageTest.php` | 1 |
| `tests/Feature/Api/V1/AutomationRulesTest.php` | 1 |
| `tests/Feature/Api/V1/BudgetsTest.php` | 1 |
| `tests/Feature/Api/V1/OpenApiSpecTest.php` | 1 |
| `tests/Feature/Dashboards/CustomDashboardsLifecycleTest.php` | 1 |
| `tests/Feature/Dashboards/DashboardManagementTest.php` | 1 |
| `tests/Feature/DocumentationTest.php` | 1 |
| `tests/Feature/Newsletters/AdminNewsletterPagesTest.php` | 1 |
| `tests/Feature/OpenAiAppsChallengeTest.php` | 1 |
| `tests/Feature/OpenBanking/ConnectionAccountTest.php` | 1 |

…and 4 more.

</details>

<details><summary>Vacuous tests: 53</summary>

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
- `tests/Feature/Api/V1/AutomationRulesTest.php::ownership > it answers 404 for another member's rule of a shared space, on read, write, preview and apply`
- `tests/Feature/Api/V1/BudgetsTest.php::show > it 404s on someone else's budget and on an id that is not one`
- `tests/Feature/Api/V1/CrossCuttingTest.php::CORS > it answers a preflight from any origin on the public API, without credentials`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers a wrong method with the JSON error shape`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers an unknown endpoint with the JSON error shape, even without an Accept header`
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
- `tests/Feature/IntegrationRequestTest.php::a user cannot vote on a pending request they do not own`
- `tests/Feature/IntegrationRequestTest.php::a vote on a request later closed cannot be removed`
- `tests/Feature/IntegrationRequestTest.php::nobody can vote on a closed request, not even its owner`
- `tests/Feature/Newsletters/AdminNewsletterPagesTest.php::a non-admin gets a 404 on every newsletter route`
- `tests/Feature/OpenAiAppsChallengeTest.php::it 404s when no verification token is configured`
- `tests/Feature/OpenBanking/ConnectionAccountTest.php::unlink rejects an account that does not belong to the connection`
- `tests/Feature/OpenBanking/UnconfiguredOpenBankingTest.php::the routes only EnableBanking can serve are gone`
- `tests/Feature/Parity/RustHooksTest.php::it answers Rust outbound HTTP with the test stubs`
- `tests/Feature/Parity/RustHooksTest.php::it asserts the fakes on what Rust sent`
- `tests/Feature/Parity/RustHooksTest.php::it refuses stray outbound HTTP as the suite does in PHP`
- `tests/Feature/Parity/RustHooksTest.php::it starts the next test with the clock running`
- `tests/Feature/Parity/RustHooksTest.php::it starts the next test with the fakes off`
- `tests/Feature/Parity/RustHooksTest.php::it stops the Rust clock where the test travelled to`
- `tests/Feature/RoadmapTest.php::the roadmap page is gone`
- `tests/Feature/Widgets/LazyWidgetDataTest.php::loading a lazy call > it does not exist for another user`
- `tests/Feature/Widgets/WidgetRoutesTest.php::placing and reverting from the web > it does not let a user revert another user's widget`
- …and 3 more (see `parity/scorecard.json`).

</details>

<details><summary>In-process tests without a Rust port (2,354)</summary>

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
| `tests/Feature/Console/BankHealthCommandTest.php` | 30 |
| `tests/Feature/OpenBanking/TransactionSyncServiceTest.php` | 29 |
| `tests/Feature/Parity/RemoteHooksTest.php` | 28 |
| `tests/Feature/Parity/Score/ParityScoreCommandTest.php` | 26 |
| `tests/Feature/Mcp/McpToolsTest.php` | 25 |
| `tests/Feature/Dunning/SyncFailedInvoicesFromStripeTest.php` | 24 |
| `tests/Feature/Console/SendUpdateEmailCommandTest.php` | 22 |
| `tests/Feature/Console/SendInactiveBankedEmailsCommandTest.php` | 21 |
| `tests/Feature/Listeners/SendTrialEndingEmailTest.php` | 21 |
| `tests/Feature/OpenBanking/EnableBankingProviderTest.php` | 21 |
| `tests/Feature/Widgets/Gateway/ManifestValidatorTest.php` | 21 |
| `tests/Feature/Ai/CategorizeTransactionsTest.php` | 20 |

…and 302 more.

</details>

