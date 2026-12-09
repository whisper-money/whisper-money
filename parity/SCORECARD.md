<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **0.1 %** | 5 of 5,805 tests passing on PHP pass against Rust |
| Inventory | **0.3 %** | 1 done and 4 partial of 1,167 items |
| Schema | **100.0 %** | 86 of 86 tables identical (floor 100.0 %) |
| Coverage | 96.9 % | 28 inventory items no test covers |
| Baseline | 5 tests | 0 regressions, 0 waived |
| Vacuous | 89 tests | pass against Rust without reaching a Rust route: not counted |

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Browser | 300 | 2 | 0.7 % |
| Feature | 5,289 | 3 | 0.1 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 192 | 0 | 0.0 % |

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

<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (89)</summary>

Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don't count as passing nor join the baseline. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Browser/RenderWidgetTest.php` | 10 |
| `tests/Feature/Parity/RustHooksTest.php` | 5 |
| `tests/Feature/Forecast/ForecastReviewTest.php` | 4 |
| `tests/Feature/Achievements/AchievementCardTest.php` | 3 |
| `tests/Feature/Api/V1/BalancesTest.php` | 3 |
| `tests/Feature/Api/V1/TransactionsTest.php` | 3 |
| `tests/Feature/CreditCardStatementTest.php` | 3 |
| `tests/Feature/RealEstateTest.php` | 3 |
| `tests/Feature/Widgets/WidgetRoutesTest.php` | 3 |
| `tests/Feature/AdminIntegrationRequestTest.php` | 2 |
| `tests/Feature/AdminTest.php` | 2 |
| `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php` | 2 |
| `tests/Feature/ArchivedLabelsTest.php` | 2 |
| `tests/Feature/Forecast/ForecastEditingTest.php` | 2 |
| `tests/Feature/Forecast/ForecastPageTest.php` | 2 |
| `tests/Feature/Forecast/RecurringChargeDetailTest.php` | 2 |
| `tests/Feature/Onboarding/OnboardingImportLinkTest.php` | 2 |
| `tests/Feature/ReEvaluateTransactionRulesTest.php` | 2 |
| `tests/Browser/Parity/RustBrowserSessionTest.php` | 1 |
| `tests/Feature/AccountBalanceControllerTest.php` | 1 |

…and 32 more.

</details>

<details><summary>Vacuous tests: 89</summary>

- `tests/Browser/Parity/RustBrowserSessionTest.php::it browses as a guest without actingAs()`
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
- `tests/Feature/AccountBalanceControllerTest.php::it returns 404 when deleting balance from wrong account`
- `tests/Feature/Achievements/AchievementCardTest.php::it refuses a shape the medal card is not designed for`
- `tests/Feature/Achievements/AchievementCardTest.php::it will not hand out a medal the reader has not earned`
- `tests/Feature/Achievements/AchievementCardTest.php::it will not hand out somebody else's medal`
- `tests/Feature/Admin/AdminUsersPageTest.php::a signed-in user who is not the admin gets a 404`
- `tests/Feature/AdminIntegrationRequestTest.php::a non-admin cannot change a request status`
- `tests/Feature/AdminIntegrationRequestTest.php::a non-admin cannot open the integration requests page`
- `tests/Feature/AdminTest.php::a signed-in user who is not the admin gets a 404, not a 403`
- `tests/Feature/AdminTest.php::the commands page is a 404 for anyone but the admin`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it does not leak another user's categorization progress`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it returns 404 from the status endpoint for an unknown job`
- `tests/Feature/Api/TransactionDuplicateCheckTest.php::it does not leak another users account`
- `tests/Feature/Api/V1/AccountsTest.php::update > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/BalancesTest.php::list > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/BalancesTest.php::list > it answers 404 for the balances of another member's account of a shared space`
- `tests/Feature/Api/V1/BalancesTest.php::record > it answers 404 for an account of another user`
- `tests/Feature/Api/V1/CategoriesTest.php::ownership > it answers 404 for another member's category of a shared space, on read and write`
- `tests/Feature/Api/V1/LabelsTest.php::ownership > it answers 404 for another member's label of a shared space, on read and write`
- `tests/Feature/Api/V1/OpenApiSpecTest.php::it does not register the Scramble UI or its own spec route`
- `tests/Feature/Api/V1/TransactionsTest.php::delete > it answers 404 for a transaction of another user`
- `tests/Feature/Api/V1/TransactionsTest.php::labels > it answers 404 for a transaction of another user`
- `tests/Feature/Api/V1/TransactionsTest.php::update > it answers 404 for a transaction of another user`
- `tests/Feature/ArchivedLabelsTest.php::archiving a label > it keeps the label on the transactions that carry it`
- `tests/Feature/ArchivedLabelsTest.php::archiving a label > it keeps the original date when an archived label is archived again`
- `tests/Feature/Auth/AuthenticationTest.php::users can not authenticate with invalid password`
- `tests/Feature/BudgetTest.php::budget show returns 404 when period does not belong to budget`
- `tests/Feature/ComparisonPageTest.php::a slug from one language does not resolve under the other`
- `tests/Feature/CreditCardStatementTest.php::it accepts a due date exactly 45 days after closing`
- `tests/Feature/CreditCardStatementTest.php::it keeps the stored statement frequency when it is not sent`
- `tests/Feature/CreditCardStatementTest.php::it only takes statement dates on a credit card`
- `tests/Feature/Dashboards/CustomDashboardsLifecycleTest.php::off the paid plan > it still answers 404 for a widget that is not the user's`
- `tests/Feature/Dashboards/DashboardManagementTest.php::ownership > it does not reach a widget through another dashboard`
- `tests/Feature/Dashboards/DashboardSetupChecklistTest.php::it keeps the demo account from hiding the card for everybody`
- `tests/Feature/DemoAccountRestrictionsTest.php::regular user is not restricted`
- `tests/Feature/DocumentationTest.php::it returns not found for unknown pages, in html and in markdown`
- `tests/Feature/Forecast/ForecastAccountsByTypeTest.php::with the Forecast flag off > it has no forecast page and its settings route is not reached`
- `tests/Feature/Forecast/ForecastAllAccountsTest.php::with the Forecast flag off > it does not have the view`
- `tests/Feature/Forecast/ForecastBalanceTrendTest.php::it leaves everything as it was with the Forecast flag off`
- `tests/Feature/Forecast/ForecastEditingTest.php::changing a line > it never reaches another user's line, or one in another space`
- …and 39 more (see `parity/scorecard.json`).

</details>

<details><summary>In-process tests without a Rust port (3,100)</summary>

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
| `tests/Feature/Parity/RemoteDriverTest.php` | 33 |
| `tests/Feature/BalanceLookupTest.php` | 31 |
| `tests/Feature/Console/BankHealthCommandTest.php` | 30 |
| `tests/Feature/OpenBanking/TransactionSyncServiceTest.php` | 29 |
| `tests/Feature/Parity/RemoteHooksTest.php` | 28 |
| `tests/Feature/Parity/Score/ParityScoreCommandTest.php` | 26 |
| `tests/Feature/Mcp/McpToolsTest.php` | 25 |
| `tests/Feature/Dunning/SyncFailedInvoicesFromStripeTest.php` | 24 |
| `tests/Feature/Console/SendInactiveBankedEmailsCommandTest.php` | 22 |
| `tests/Feature/Console/SendUpdateEmailCommandTest.php` | 22 |

…and 388 more.

</details>

