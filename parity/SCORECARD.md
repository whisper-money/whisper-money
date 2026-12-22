<!-- parity-scorecard -->
## Parity scorecard

| Metric | Score | Detail |
| --- | --- | --- |
| Behaviour parity | **73.6 %** | 4,166 of 5,664 tests passing on PHP pass against Rust |
| – run against Rust | 2,444 tests | portable: the PHP test itself passes over HTTP |
| – ported | 1,595 tests | in-process: a 1:1 `cargo test` port passes (`rust_port`) |
| – covered by a cross-check | 127 tests | in-process: a cross-check or another test that exercises the same behaviour passes (`covered_by`) |
| Inventory | **77.1 %** | 869 done and 45 partial of 1,156 items |
| Schema | **100.0 %** | 86 of 86 tables identical (floor 100.0 %) |
| Coverage | 99.9 % | 1 inventory items no test covers |
| Baseline | 4,166 tests | 0 regressions, 0 waived |
| Vacuous | 16 tests | pass against Rust without reaching a Rust route: not counted |
| Out of scope | 290 tests, 12 items | not in any figure above; reasons in `parity/out-of-scope.json` |

<details><summary>Behaviour by suite</summary>

| Suite | Passing on PHP | Passing on Rust | % |
| --- | --- | --- | --- |
| Browser | 300 | 224 | 74.7 % |
| Feature | 5,174 | 3,808 | 73.6 % |
| Performance | 24 | 0 | 0.0 % |
| Unit | 166 | 134 | 80.7 % |

</details>

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| api-resource | 27 | 27 | 0 | 100.0 % |
| command | 63 | 42 | 2 | 68.3 % |
| config | 137 | 91 | 0 | 66.4 % |
| enum | 83 | 76 | 1 | 92.2 % |
| event | 3 | 3 | 0 | 100.0 % |
| feature | 3 | 3 | 0 | 100.0 % |
| form-request | 151 | 129 | 10 | 88.7 % |
| inertia | 59 | 50 | 1 | 85.6 % |
| job | 45 | 35 | 3 | 81.1 % |
| listener | 24 | 13 | 0 | 54.2 % |
| mailable | 38 | 21 | 2 | 57.9 % |
| mcp | 53 | 0 | 0 | 0.0 % |
| middleware | 24 | 11 | 3 | 52.1 % |
| notification | 6 | 6 | 0 | 100.0 % |
| observer | 5 | 2 | 1 | 50.0 % |
| policy | 21 | 21 | 0 | 100.0 % |
| route | 386 | 317 | 22 | 85.0 % |
| schedule | 28 | 22 | 0 | 78.6 % |

</details>

<details><summary>Inventory by domain</summary>

| Domain | Items | Done | Partial | % |
| --- | --- | --- | --- | --- |
| Actions/Fortify | 3 | 0 | 0 | 0.0 % |
| Actions/Subscription | 2 | 0 | 0 | 0.0 % |
| Console/Commands | 86 | 58 | 2 | 68.6 % |
| Enums | 84 | 76 | 1 | 91.1 % |
| Events | 3 | 3 | 0 | 100.0 % |
| Features | 3 | 3 | 0 | 100.0 % |
| Http/Controllers | 156 | 120 | 5 | 78.5 % |
| Http/Controllers/Admin | 18 | 18 | 0 | 100.0 % |
| Http/Controllers/Ai | 10 | 10 | 0 | 100.0 % |
| Http/Controllers/Api | 90 | 78 | 12 | 93.3 % |
| Http/Controllers/Auth | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Dashboards | 9 | 9 | 0 | 100.0 % |
| Http/Controllers/Forecast | 12 | 12 | 0 | 100.0 % |
| Http/Controllers/OAuth | 1 | 0 | 0 | 0.0 % |
| Http/Controllers/OpenBanking | 27 | 25 | 1 | 94.4 % |
| Http/Controllers/Settings | 60 | 57 | 3 | 97.5 % |
| Http/Controllers/Sync | 1 | 1 | 0 | 100.0 % |
| Http/Controllers/Widgets | 6 | 6 | 0 | 100.0 % |
| Http/Middleware | 8 | 1 | 0 | 12.5 % |
| Http/Requests | 42 | 28 | 6 | 73.8 % |
| Http/Requests/Ai | 2 | 2 | 0 | 100.0 % |
| Http/Requests/Api | 45 | 42 | 2 | 95.6 % |
| Http/Requests/Dashboards | 7 | 7 | 0 | 100.0 % |
| Http/Requests/Forecast | 13 | 13 | 0 | 100.0 % |
| Http/Requests/OpenBanking | 13 | 12 | 0 | 92.3 % |
| Http/Requests/Settings | 24 | 20 | 2 | 87.5 % |
| Http/Requests/Widgets | 5 | 5 | 0 | 100.0 % |
| Http/Resources/V1 | 27 | 27 | 0 | 100.0 % |
| Jobs | 26 | 23 | 3 | 94.2 % |
| Jobs/Drip | 20 | 13 | 0 | 65.0 % |
| Listeners | 20 | 10 | 0 | 50.0 % |
| Mail | 20 | 12 | 2 | 65.0 % |
| Mail/Drip | 22 | 13 | 0 | 59.1 % |
| Mcp/Resources | 1 | 0 | 0 | 0.0 % |
| Mcp/Tools | 52 | 0 | 0 | 0.0 % |
| Models | 13 | 6 | 0 | 46.2 % |
| Models/Concerns | 2 | 1 | 1 | 75.0 % |
| Notifications | 7 | 6 | 0 | 85.7 % |
| Policies | 21 | 21 | 0 | 100.0 % |
| Providers | 14 | 12 | 0 | 85.7 % |
| Services | 8 | 2 | 0 | 25.0 % |
| Services/Achievements | 5 | 5 | 0 | 100.0 % |
| Services/Ai | 33 | 33 | 0 | 100.0 % |
| Services/Banking | 1 | 1 | 0 | 100.0 % |
| Services/Browser | 1 | 1 | 0 | 100.0 % |
| Services/Forecast | 1 | 0 | 0 | 0.0 % |
| Services/MonthlySummary | 6 | 6 | 0 | 100.0 % |
| Services/Newsletter | 1 | 1 | 0 | 100.0 % |
| Services/Subscriptions | 6 | 0 | 0 | 0.0 % |
| Services/Widgets | 5 | 3 | 0 | 60.0 % |
| Support | 1 | 0 | 0 | 0.0 % |
| Support/Documentation | 1 | 1 | 0 | 100.0 % |
| bootstrap | 12 | 7 | 2 | 66.7 % |
| routes | 44 | 31 | 0 | 70.5 % |
| vendor/inertiajs/inertia-laravel | 1 | 0 | 0 | 0.0 % |
| vendor/laravel/cashier | 2 | 0 | 0 | 0.0 % |
| vendor/laravel/fortify | 24 | 22 | 2 | 95.8 % |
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

<details><summary>Out of scope: 40</summary>

- `tests/Browser/Parity/RustBrowserSessionTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/BackfillAccountIbansCommandTest.php`: one-off; run in PHP before cutover if still needed
- `tests/Feature/BackfillLatamPriceArmCommandTest.php`: one-off; run in PHP before cutover if still needed
- `tests/Feature/Console/BackfillTransactionDescriptionsCommandTest.php`: one-off; run in PHP before cutover if still needed
- `tests/Feature/Console/E2eBankingFixtureCommandTest.php`: dev tooling: seeds the PHP end-to-end banking fixture, goes away with PHP at the cutover
- `tests/Feature/CrapCommandTest.php`: PHP dev tooling (complexity check of PHP code): goes away with PHP at the cutover
- `tests/Feature/GenerateStripePromotionCodesCommandTest.php`: one-off; run in PHP before cutover if still needed
- `tests/Feature/Parity/Coverage/ParityCoverageCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Coverage/RegionResolverTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Inventory/ArrayKeysTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Inventory/CollectorsTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Inventory/InventoryRepositoryTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Inventory/ParityInventoryCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Inventory/RustMarkersTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/MarketingContentExportTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/ParityClassifyCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/ParitySchemaCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Progress/ParityProgressCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/RemoteDriverTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/RemoteHooksTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/RustBrowserDriverTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/RustHooksTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Feature/Parity/Score/ParityScoreCommandTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Unit/Parity/SchemaDifferTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Unit/Parity/SchemaNormalizerTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Unit/Parity/ScoreReadersTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Unit/Parity/TestClassificationRulesTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `tests/Unit/Parity/TestIdentifierTest.php`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:banking:backfill-descriptions`: one-off; run in PHP before cutover if still needed
- `command:banking:backfill-ibans`: one-off; run in PHP before cutover if still needed
- `command:crap`: PHP dev tooling (complexity check of PHP code): goes away with PHP at the cutover
- `command:e2e:banking-fixture`: dev tooling: seeds the PHP end-to-end banking fixture, goes away with PHP at the cutover
- `command:parity:classify`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:parity:coverage`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:parity:inventory`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:parity:progress`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:parity:schema`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:parity:score`: PHP-only parity tooling: goes away with PHP at the cutover
- `command:pricing:backfill-latam-price-arm`: one-off; run in PHP before cutover if still needed
- `command:stripe:generate-promotion-codes`: one-off; run in PHP before cutover if still needed

</details>

<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (16)</summary>

Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don't count as passing nor join the baseline. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Browser/RenderWidgetTest.php` | 10 |
| `tests/Feature/Api/V1/CrossCuttingTest.php` | 3 |
| `tests/Feature/Api/V1/OpenApiSpecTest.php` | 1 |
| `tests/Feature/OpenAiAppsChallengeTest.php` | 1 |
| `tests/Feature/RoadmapTest.php` | 1 |

</details>

<details><summary>Vacuous tests: 16</summary>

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
- `tests/Feature/Api/V1/CrossCuttingTest.php::CORS > it answers a preflight from any origin on the public API, without credentials`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers a wrong method with the JSON error shape`
- `tests/Feature/Api/V1/CrossCuttingTest.php::errors > it answers an unknown endpoint with the JSON error shape, even without an Accept header`
- `tests/Feature/Api/V1/OpenApiSpecTest.php::it does not register the Scramble UI or its own spec route`
- `tests/Feature/OpenAiAppsChallengeTest.php::it 404s when no verification token is configured`
- `tests/Feature/RoadmapTest.php::the roadmap page is gone`

</details>

<details><summary>In-process tests without a Rust port or a covering test (1,206)</summary>

They don't run against Rust: port them to `cargo test` (`rust_port`) or name the test that already covers them (`covered_by`) in `parity/classification-overrides.json`. The files with the most of them first.

| File | Tests |
| --- | --- |
| `tests/Feature/Mcp/McpWriteToolsTest.php` | 85 |
| `tests/Feature/Mcp/McpDashboardToolsTest.php` | 52 |
| `tests/Feature/SubscriptionCancellationFlowTest.php` | 39 |
| `tests/Feature/SubscriptionPauseTest.php` | 39 |
| `tests/Feature/Console/BankHealthCommandTest.php` | 30 |
| `tests/Feature/Mcp/McpToolsTest.php` | 25 |
| `tests/Feature/Dunning/SyncFailedInvoicesFromStripeTest.php` | 24 |
| `tests/Feature/Listeners/SendTrialEndingEmailTest.php` | 21 |
| `tests/Feature/Listeners/SendAnnualRenewalReminderTest.php` | 20 |
| `tests/Feature/Mcp/McpSavingsGoalToolsTest.php` | 18 |
| `tests/Feature/Jobs/Drip/SendSubscriptionCancelledEmailJobTest.php` | 17 |
| `tests/Feature/OpenBanking/SyncBankingConnectionJobTest.php` | 17 |
| `tests/Feature/BudgetTransactionServiceTest.php` | 16 |
| `tests/Feature/Console/NotifyBankUsersCommandTest.php` | 15 |
| `tests/Feature/DocumentationTreeTest.php` | 15 |
| `tests/Feature/SubscriptionTest.php` | 15 |
| `tests/Performance/PageQueryCountTest.php` | 15 |
| `tests/Feature/Console/NotifyBankConnectFailureCommandTest.php` | 14 |
| `tests/Feature/Widgets/Gateway/WidgetDataGatewayTest.php` | 14 |
| `tests/Feature/Widgets/WidgetDefinitionServiceTest.php` | 14 |

…and 182 more.

</details>

<details><summary>In-process tests not counted: the test their `rust_port` or `covered_by` names is missing from the run or did not pass: 2</summary>

- `tests/Feature/Api/V1/CursorPaginatorTest.php::it requires the order to end on the primary key`: `http::handlers::api_v1::cursor::tests::requires_the_order_to_end_on_the_primary_key`
- `tests/Feature/BalanceLookupTest.php::getBalanceAt refuses to walk a balance back past the range start`: `balance_lookup_refuses_to_walk_back_past_the_range_start`

</details>

