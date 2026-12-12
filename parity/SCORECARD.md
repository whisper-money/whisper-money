<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **47.8 %** | 2,834 of 5,935 tests passing on PHP pass against Rust |
| Inventory | **47.6 %** | 529 done and 55 partial of 1,168 items |
| Schema | **100.0 %** | 86 of 86 tables identical (floor 100.0 %) |
| Coverage | 99.9 % | 1 inventory items no test covers |
| Baseline | 2,869 tests | 35 regressions, 0 waived |
| Vacuous | 47 tests | pass against Rust without reaching a Rust route: not counted |

### :x: Regressions (35)

These baseline tests no longer pass against Rust. Fix them, or waive them with a reason in `parity/waivers.json`. A *vacuous* one passed, but none of its requests reached a Rust route (or the run recorded none for it).

- `tests/Feature/Ai/CategorizeBackfillCommandTest.php::it categorizes a user's uncategorized transactions and learns rules`
- `tests/Feature/Ai/CategorizeBackfillCommandTest.php::it refuses to backfill an ineligible user`
- `tests/Feature/Ai/CategorizeBackfillCommandTest.php::it reports when there is nothing to backfill`
- `tests/Feature/Ai/CategorizeOnboardingTransactionsJobTest.php::it categorizes the remaining uncategorized transactions when onboarding completes`
- `tests/Feature/Ai/CategorizeOnboardingTransactionsJobTest.php::it does nothing for a user who is not eligible`
- `tests/Feature/Ai/CategorizeOnboardingTransactionsJobTest.php::it leaves transactions already categorized by rules untouched`
- `tests/Feature/Ai/CategorizeTransactionWithAiListenerTest.php::it does not queue an AI categorization job when the transaction is already categorized`
- `tests/Feature/Ai/CategorizeTransactionWithAiListenerTest.php::it does not queue an AI categorization job when the user has no AI consent`
- `tests/Feature/Ai/CategorizeTransactionWithAiListenerTest.php::it queues an AI categorization job for an eligible, uncategorized transaction`
- `tests/Feature/Ai/CategorizeTransactionWithAiTest.php::it categorizes an eligible uncategorized transaction on creation`
- `tests/Feature/Ai/CategorizeTransactionWithAiTest.php::it does not categorize a transaction that already has a category`
- `tests/Feature/Ai/CategorizeTransactionWithAiTest.php::it does not categorize transactions created while onboarding`
- `tests/Feature/Ai/CategorizeTransactionWithAiTest.php::it does nothing when the user is not eligible`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it applies the chosen category and records jev as the model`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it falls back to gemini when the ratio is set but no key is`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it keeps the answered transactions and schedules a retry on a transient failure`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it leaves the transaction untouched when jev picks none`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it reports a rejected request without scheduling a retry`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it retries a rate-limited request in place before deferring it`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it sends one request per transaction with criteria limited to its direction`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it splits a batch between jev and gemini at random by the ratio`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it stays on gemini when the ratio is zero`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::Jev backend > it treats a merchant score below the threshold as ambiguous`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it auto-applies the category when confidence clears the label bar`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it drops the chunk, skips reporting and schedules a retry on a transient provider failure`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it learns no rule from an out-of-scale confidence even when the merchant is unambiguous`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it leaves the transaction blank but records the suggestion when confidence is below the label bar`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it reports unexpected failures and does not schedule a retry so real bugs are not swallowed`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it returns nothing when the user has no leaf categories`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it scores a confidence outside 0..1 as zero and leaves the transaction uncategorized`
- `tests/Feature/Ai/CategorizeTransactionsTest.php::it skips results whose category index does not resolve`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it categorizes the most recent transactions first`
- `tests/Feature/Ai/CategorizeUncategorizedTransactionsTest.php::it records progress while categorizing the uncategorized transactions`
- `tests/Feature/Ai/RetryTransientAiCategorizationJobTest.php::it categorizes the still-pending transactions when run for a consenting user`
- `tests/Feature/Ai/RetryTransientAiCategorizationJobTest.php::it does nothing when the user has not consented to AI`

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Browser | 300 | 195 | 65.0 % |
| Feature | 5,414 | 2,555 | 47.2 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 197 | 84 | 42.6 % |

</details>

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| api-resource | 27 | 0 | 0 | 0.0 % |
| command | 75 | 10 | 3 | 15.3 % |
| config | 137 | 41 | 0 | 29.9 % |
| enum | 83 | 72 | 1 | 87.3 % |
| event | 3 | 3 | 0 | 100.0 % |
| feature | 3 | 3 | 0 | 100.0 % |
| form-request | 151 | 81 | 15 | 58.6 % |
| inertia | 59 | 34 | 2 | 59.3 % |
| job | 45 | 16 | 2 | 37.8 % |
| listener | 24 | 11 | 0 | 45.8 % |
| mailable | 38 | 5 | 1 | 14.5 % |
| mcp | 53 | 0 | 0 | 0.0 % |
| middleware | 24 | 9 | 3 | 43.8 % |
| notification | 6 | 5 | 0 | 83.3 % |
| observer | 5 | 2 | 1 | 50.0 % |
| policy | 21 | 21 | 0 | 100.0 % |
| route | 386 | 212 | 27 | 58.4 % |
| schedule | 28 | 4 | 0 | 14.3 % |

</details>

<details><summary>Inventory by domain</summary>

| Domain | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| Actions/Fortify | 3 | 0 | 0 | 0.0 % |
| Actions/Subscription | 2 | 0 | 0 | 0.0 % |
| Console/Commands | 98 | 20 | 3 | 21.9 % |
| Enums | 84 | 72 | 1 | 86.3 % |
| Events | 3 | 3 | 0 | 100.0 % |
| Features | 3 | 3 | 0 | 100.0 % |
| Http/Controllers | 156 | 80 | 6 | 53.2 % |
| Http/Controllers/Admin | 18 | 0 | 0 | 0.0 % |
| Http/Controllers/Ai | 10 | 4 | 0 | 40.0 % |
| Http/Controllers/Api | 90 | 45 | 17 | 59.4 % |
| Http/Controllers/Auth | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Dashboards | 9 | 9 | 0 | 100.0 % |
| Http/Controllers/Forecast | 12 | 12 | 0 | 100.0 % |
| Http/Controllers/OAuth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/OpenBanking | 27 | 0 | 0 | 0.0 % |
| Http/Controllers/Settings | 60 | 57 | 3 | 97.5 % |
| Http/Controllers/Sync | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Widgets | 6 | 0 | 0 | 0.0 % |
| Http/Middleware | 8 | 0 | 0 | 0.0 % |
| Http/Requests | 42 | 22 | 6 | 59.5 % |
| Http/Requests/Ai | 2 | 0 | 0 | 0.0 % |
| Http/Requests/Api | 45 | 19 | 7 | 50.0 % |
| Http/Requests/Dashboards | 7 | 7 | 0 | 100.0 % |
| Http/Requests/Forecast | 13 | 13 | 0 | 100.0 % |
| Http/Requests/OpenBanking | 13 | 0 | 0 | 0.0 % |
| Http/Requests/Settings | 24 | 20 | 2 | 87.5 % |
| Http/Requests/Widgets | 5 | 0 | 0 | 0.0 % |
| Http/Resources/V1 | 27 | 0 | 0 | 0.0 % |
| Jobs | 26 | 15 | 1 | 59.6 % |
| Jobs/Drip | 20 | 2 | 1 | 12.5 % |
| Listeners | 20 | 8 | 0 | 40.0 % |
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
| Services/Ai | 33 | 14 | 0 | 42.4 % |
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

<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (47)</summary>

Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don't count as passing nor join the baseline. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Browser/RenderWidgetTest.php` | 10 |
| `tests/Feature/Parity/RustHooksTest.php` | 6 |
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
| `tests/Feature/DocumentationTest.php` | 1 |
| `tests/Feature/Newsletters/AdminNewsletterPagesTest.php` | 1 |
| `tests/Feature/OpenAiAppsChallengeTest.php` | 1 |
| `tests/Feature/OpenBanking/ConnectionAccountTest.php` | 1 |
| `tests/Feature/OpenBanking/UnconfiguredOpenBankingTest.php` | 1 |
| `tests/Feature/RoadmapTest.php` | 1 |

…and 2 more.

</details>

<details><summary>Vacuous tests: 47</summary>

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
- `tests/Feature/ComparisonPageTest.php::a slug from one language does not resolve under the other`
- `tests/Feature/ComparisonPageTest.php::an unknown comparison slug is not found in either language`
- `tests/Feature/Dashboards/CustomDashboardsLifecycleTest.php::off the paid plan > it still answers 404 for a widget that is not the user's`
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
- `tests/Feature/Widgets/WidgetRoutesTest.php::runtime errors > it does not let a user report errors on another user's widget`
- `tests/Feature/Widgets/WidgetRoutesTest.php::widget data > it does not exist for another user`
- `tests/Feature/Widgets/WidgetStateTest.php::writing it from the dashboard > it does not let another user read or write it`

</details>

<details><summary>In-process tests without a Rust port (2,284)</summary>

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
| `tests/Feature/Listeners/SendAnnualRenewalReminderTest.php` | 20 |

…and 294 more.

</details>

