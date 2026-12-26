<?php

use App\Enums\AccountType;
use App\Enums\BankingConnectionStatus;
use App\Enums\CategoryCashflowDirection;
use App\Enums\CategoryType;
use App\Http\Controllers\Api\V1\Controller;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\BankingConnection;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\Category;
use App\Models\Label;
use App\Models\MonthlySummary;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\CategoryCatalog;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\EnableBankingProvider;
use App\Services\Banking\PsuContext;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use App\Services\Banking\TransactionSyncService;
use App\Services\Forecast\ForecastCalendar;
use Illuminate\Cache\RateLimiter;
use Illuminate\Contracts\Queue\Job;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Foundation\Testing\DatabaseTruncation;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\ConnectionException;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\Facades\Storage;
use Illuminate\Support\Str;
use Illuminate\Testing\TestResponse;
use Laravel\Ai\Exceptions\ProviderConnectionException;
use Laravel\Ai\Exceptions\ProviderOverloadedException;
use Laravel\Passport\Client;
use Laravel\Passport\ClientRepository;
use Stripe\Collection as StripeCollection;
use Stripe\Invoice as StripeInvoice;
use Stripe\Service\InvoiceService;
use Stripe\Service\SubscriptionService;
use Stripe\StripeClient;
use Stripe\Subscription;
use Tests\Support\Parity\Browser\RustHttpServer;
use Tests\Support\Parity\ParityTarget;
use Tests\TestCase;

/*
|--------------------------------------------------------------------------
| Test Case
|--------------------------------------------------------------------------
|
| The closure you provide to your test functions is always bound to a specific PHPUnit test
| case class. By default, that class is "PHPUnit\Framework\TestCase". Of course, you may
| need to change it using the "pest()" function to bind a different classes or traits.
|
*/

// The Rust server is another process: it can't see rows inside a test's transaction, so against
// Rust the tables a test filled are truncated before the next one instead.
pest()->extend(TestCase::class)
    ->use(ParityTarget::isRust() ? DatabaseTruncation::class : RefreshDatabase::class)
    ->in('Feature', 'Browser', 'Performance');

pest()->browser()->timeout(15000);

// Against Rust, a browser test's visit() reaches the Rust server instead of the in-process app.
RustHttpServer::registerWhenTargetingRust();

/**
 * True once every finite animation on the page has finished, so a screenshot
 * catches the settled frame. Infinite ones (spinners, skeleton pulses) never
 * finish and are left out. assertScript() retries it until it holds.
 */
const ANIMATIONS_SETTLED = "document.getAnimations().every(a => a.playState !== 'running' || a.effect?.getTiming().iterations === Infinity)";

/*
|--------------------------------------------------------------------------
| Transaction share fixtures
|--------------------------------------------------------------------------
|
| A transaction can carry its own share of the user ("my share"), which beats
| its account's in every figure weighed by ownership. These build the account
| and the row every share test starts from, and the cases they all run.
|
*/

/**
 * @param  array<string, mixed>  $attributes
 */
function shareAccount(User $user, int $percentage, array $attributes = []): Account
{
    return Account::factory()->create([
        'user_id' => $user->id,
        'type' => AccountType::Checking,
        'currency_code' => 'EUR',
        'ownership_percentage' => $percentage,
        ...$attributes,
    ]);
}

/**
 * A row booked today on $account, with its own share (null inherits the
 * account's).
 *
 * @param  array<string, mixed>  $attributes
 */
function shareRow(Account $account, ?Category $category, int $amount, int|float|null $share, array $attributes = []): Transaction
{
    return Transaction::factory()->create([
        'user_id' => $account->user_id,
        'account_id' => $account->id,
        'category_id' => $category?->id,
        'amount' => $amount,
        'currency_code' => 'EUR',
        'transaction_date' => now(),
        'ownership_percentage' => $share,
        ...$attributes,
    ]);
}

/*
 * The account's share, the row's own share, the row's amount and the user's
 * part of it, as a positive spend.
 */
dataset('transaction shares', [
    'a share on a fully owned account' => [100, 50, -80000, 40000],
    'a share above its account\'s' => [50, 100, -80000, 80000],
    'a share below its account\'s' => [50, 25, -80000, 20000],
    'none of it' => [50, 0, -80000, 0],
    'no share inherits the account\'s' => [50, null, -80000, 40000],
    'a two-decimal share' => [100, 35.71, -3333, 1190],
    'a half rounds away from zero' => [100, 12.5, -2004, 251],
]);

/*
|--------------------------------------------------------------------------
| Transient AI provider failures
|--------------------------------------------------------------------------
|
| The ways an AI provider fails with nobody having a bug to fix: it answers badly
| (overloaded, rate-limiting us), it cannot be reached at all (DNS, connect
| timeout), or it accepts the request and then never answers - the 30s read
| timeout that cost readers their monthly analysis in PHP-LARAVEL-5Q. Every
| service that prompts a provider has to treat all of them the same way, so they
| assert against one shared list rather than each keeping its own.
|
*/

dataset('transient provider failures', [
    'provider overloaded' => fn (): Throwable => ProviderOverloadedException::forProvider('gemini'),
    'provider unreachable' => fn (): Throwable => ProviderConnectionException::forProvider('gemini', previous: new ConnectionException(
        'cURL error 6: Could not resolve host: generativelanguage.googleapis.com',
    )),
    'http client unreachable' => fn (): Throwable => new ConnectionException(
        'cURL error 6: Could not resolve host: generativelanguage.googleapis.com',
    ),
    'provider timed out' => fn (): Throwable => new ConnectionException(
        'cURL error 28: Operation timed out after 30002 milliseconds with 0 bytes received',
    ),
]);

/*
|--------------------------------------------------------------------------
| AI categorization fixtures
|--------------------------------------------------------------------------
|
| The user, category and catalog lookup every AI categorization test starts
| from. The agent answers with a category's index in the catalog the prompt
| listed, so a fake has to look that index up rather than guess it.
|
*/

/**
 * Rows like the ones the onboarding quick-expenses step stores: round monthly
 * figures carrying an Estimate-source label, not data the user brought in.
 *
 * @return Collection<int, Transaction>
 */
function giveOnboardingEstimates(User $user, int $count = 1): Collection
{
    $label = Label::factory()->for($user)->estimate()->create();

    return Transaction::factory()->for($user)->count($count)->create()
        ->each(fn (Transaction $transaction) => $transaction->labels()->attach($label));
}

/**
 * An onboarded user who has consented to AI categorization.
 */
function aiEligibleUser(): User
{
    $user = User::factory()->onboarded()->create();
    $user->recordAiConsent();

    return $user;
}

/**
 * A leaf expense category, the kind the catalog offers for a card payment.
 */
function aiExpenseCategory(User $user): Category
{
    return Category::factory()->for($user)->create([
        'type' => CategoryType::Expense,
        'cashflow_direction' => CategoryCashflowDirection::Outflow,
    ]);
}

/**
 * The index the catalog lists a category under, which is what the agent answers with.
 */
function catalogLeafIndex(CategoryCatalog $catalog, string $categoryId): int
{
    $index = 0;

    while (($id = $catalog->categoryIdForIndex($index)) !== null) {
        if ($id === $categoryId) {
            return $index;
        }
        $index++;
    }

    throw new RuntimeException("category {$categoryId} is not a leaf in the catalog");
}

/*
|--------------------------------------------------------------------------
| Disable Vite globally for non-browser suites
|--------------------------------------------------------------------------
|
| Feature/Performance suites render Inertia pages but never assert on
| the JS bundle. Calling withoutVite() here removes the dependency on a
| compiled Vite manifest, so these jobs no longer need the build-assets
| artifact in CI. Browser tests still get a real manifest because the
| dev server / built assets are required to drive Playwright.
*/
pest()->beforeEach(function () {
    $this->withoutVite();
})->in('Feature', 'Performance');

/*
|--------------------------------------------------------------------------
| Block stray HTTP requests in Feature tests
|--------------------------------------------------------------------------
|
| Any Feature test whose code path hits the network without a matching
| Http::fake() should fail loudly instead of making a real request. Tests
| that legitimately talk to external services register their own fakes,
| which take precedence over this guard.
*/
pest()->beforeEach(function () {
    Http::preventStrayRequests();
})->in('Feature');

/*
|--------------------------------------------------------------------------
| Keep the currency rate provider out of Browser tests
|--------------------------------------------------------------------------
|
| Any page that shows a movement in another currency asks the server for a
| rate, and the server asks a public CDN. The app is served from the test
| process itself, so every one of those round trips stalls the browser: an
| out-of-range date walks back through days of 404s and held a single test
| for 40 seconds. The fake answers 1:1 and only matches the provider's URLs.
*/
pest()->beforeEach(function () {
    fakeCurrencyApi();
})->in('Browser');

/*
|--------------------------------------------------------------------------
| Keep throttle bookkeeping out of the query counts
|--------------------------------------------------------------------------
|
| The rate limiter runs on the "failover" store, whose first store is
| "database", so counting a hit costs a few queries against the cache table.
| Production has always paid those — it runs CACHE_STORE=database, and the
| limiter reached the same table long before the failover store did — so they
| are not a cost this suite exists to watch. It runs CACHE_STORE=array, where
| the limiter would otherwise spend nothing, and the ceilings below are there
| to catch an endpoint loading its own data badly.
|
*/
pest()->beforeEach(function () {
    config(['cache.limiter' => 'array']);

    app()->forgetInstance(RateLimiter::class);
})->in('Performance');

/*
|--------------------------------------------------------------------------
| Expectations
|--------------------------------------------------------------------------
|
| When you're writing tests, you often need to check that values meet certain conditions. The
| "expect()" function gives you access to a set of "expectations" methods that you can use
| to assert different things. Of course, you may extend the Expectation API at any time.
|
*/

// expect()->extend('toBeOne', function () {
//     return $this->toBe(1);
// });

/*
|--------------------------------------------------------------------------
| Functions
|--------------------------------------------------------------------------
|
| While Pest is very powerful out-of-the-box, you may have some testing code specific to your
| project that you don't want to repeat in every file. Here you can also expose helpers as
| global functions to help you to reduce the number of lines of code in your test files.
|
*/

/**
 * Create a user with realistic data for performance testing.
 *
 * Includes 3 accounts, 30 transactions, 15 balances, 5 categories,
 * 3 labels, and 1 budget with a current period.
 */
function performanceSeedUser(): User
{
    $user = User::factory()->onboarded()->create();

    $categories = Category::factory(5)->create(['user_id' => $user->id]);
    Label::factory(3)->create(['user_id' => $user->id]);

    $accounts = Account::factory(3)->create([
        'user_id' => $user->id,
        'currency_code' => $user->currency_code,
    ]);

    foreach ($accounts as $index => $account) {
        Transaction::factory(10)->create([
            'user_id' => $user->id,
            'account_id' => $account->id,
            'category_id' => $categories->random()->id,
            'currency_code' => $user->currency_code,
        ]);

        for ($i = 0; $i < 5; $i++) {
            AccountBalance::factory()->create([
                'account_id' => $account->id,
                'balance_date' => now()->subDays(($index * 5) + $i + 1)->toDateString(),
            ]);
        }
    }

    $budget = Budget::factory()->monthly()->create(['user_id' => $user->id]);
    BudgetPeriod::factory()->create([
        'budget_id' => $budget->id,
        'start_date' => now()->startOfMonth(),
        'end_date' => now()->endOfMonth(),
    ]);

    return $user;
}

/**
 * Count the number of database queries executed by the given callback.
 *
 * @return array{count: int, queries: list<string>}
 */
function countQueries(Closure $callback): array
{
    $queryLog = [];

    DB::listen(function ($query) use (&$queryLog) {
        $queryLog[] = $query->sql;
    });

    $callback();

    return ['count' => count($queryLog), 'queries' => $queryLog];
}

/**
 * Assert that the callback executes at most $max database queries.
 *
 * On failure, dumps all executed queries for easy debugging.
 */
function assertMaxQueries(int $max, Closure $callback, string $context = ''): void
{
    $result = countQueries($callback);

    if ($result['count'] > $max) {
        $message = "{$context}: Expected at most {$max} queries, but {$result['count']} were executed.\n\nQueries:\n";
        foreach ($result['queries'] as $i => $sql) {
            $message .= sprintf("  %d. %s\n", $i + 1, $sql);
        }
        test()->fail($message);
    }

    expect($result['count'])->toBeLessThanOrEqual($max);
}

/**
 * Build a fake Stripe subscription object for stats tests.
 */
function makeStripeSubscription(string $currency, int $unitAmount, string $interval, int $quantity = 1, int $intervalCount = 1): Subscription
{
    return Subscription::constructFrom([
        'object' => 'subscription',
        'currency' => $currency,
        'items' => [
            'object' => 'list',
            'data' => [
                [
                    'object' => 'subscription_item',
                    'quantity' => $quantity,
                    'price' => [
                        'object' => 'price',
                        'unit_amount' => $unitAmount,
                        'recurring' => [
                            'interval' => $interval,
                            'interval_count' => $intervalCount,
                        ],
                    ],
                ],
            ],
        ],
    ]);
}

/**
 * @param  list<Subscription>  $subscriptions
 */
function makeSubscriptionCollection(array $subscriptions): StripeCollection
{
    return StripeCollection::constructFrom([
        'object' => 'list',
        'has_more' => false,
        'data' => array_map(fn (Subscription $s) => $s->toArray(), $subscriptions),
    ]);
}

/**
 * Bind a mocked Stripe client that returns subscriptions per status.
 *
 * @param  array<string, list<Subscription>>  $byStatus
 */
function bindMockStripeClientForStats(array $byStatus): void
{
    $subscriptionService = Mockery::mock(SubscriptionService::class);

    $subscriptionService->shouldReceive('all')
        ->andReturnUsing(function (array $params) use ($byStatus): StripeCollection {
            $status = $params['status'] ?? 'active';

            return makeSubscriptionCollection($byStatus[$status] ?? []);
        });

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->subscriptions = $subscriptionService;

    app()->bind(StripeClient::class, fn () => $stripeClient);
}

function createCategoryViaUI($page, string $name, string $color = 'green', string $type = 'Expense'): void
{
    $page->click('Create Category')
        ->fill('name', $name)
        ->click('Select an icon')
        ->click('//div[@role="option"][1]')
        ->click('Select a color')
        ->click("//div[@role=\"option\"][contains(., \"{$color}\")]")
        ->click('Select a type')
        ->click("//div[@role=\"option\"][contains(., \"{$type}\")]")
        ->click('button[type="submit"]')
        ->assertDontSee('Add a new category to organize your transactions.');
}

function createAccountViaUI($page, string $displayName, string $bankName, string $type = 'Checking', string $currency = 'USD'): void
{
    $page->assertSee('View and manage your bank accounts');
    $page->click('Create Account')
        ->waitForText('Manual', 5)
        ->click('Manual')
        ->fill('#display_name', $displayName)
        ->click('[data-testid="bank-select"]')
        ->fill('input[placeholder="Search bank..."]', $bankName)
        ->click($bankName)
        ->click('button[name="type"]')
        ->click("[role=\"option\"]:has-text(\"{$type}\")")
        ->click('button[name="currency_code"]')
        ->click("[role=\"option\"]:has-text(\"{$currency}\")")
        ->click('[data-testid="submit-account"]')
        ->assertDontSee('Create a bank account, loan, or property to track it manually.');
}

/**
 * The path of a throwaway key to sign Enable Banking's requests with.
 */
function enableBankingTestKey(): string
{
    // Generated once per process rather than committed: a working RSA key in a
    // public repo is a bad pattern to keep, and the signature is never verified
    // by anything but the faked HTTP layer.
    static $path = null;

    if ($path === null) {
        openssl_pkey_export(openssl_pkey_new([
            'private_key_bits' => 2048,
            'private_key_type' => OPENSSL_KEYTYPE_RSA,
        ]), $privateKey);

        $path = tempnam(sys_get_temp_dir(), 'enablebanking-test-key');
        file_put_contents($path, $privateKey);
    }

    return $path;
}

/**
 * An EnableBankingProvider signing with a throwaway key, for tests that drive
 * the real provider against a faked HTTP layer.
 */
function enableBankingProviderForTest(): EnableBankingProvider
{
    return new EnableBankingProvider('test-app-id', enableBankingTestKey(), app(PsuContext::class));
}

/**
 * Has the share cards drawn as 1x1 PNGs, by PHP or by Rust, without starting Chromium.
 */
function fakeCardBrowser(): void
{
    config(['monthly_summary.node_binary' => base_path('tests/Support/bin/fake-card-browser')]);
}

/**
 * Removes the cards of the readers a test made from the disks they were stored on. They are the
 * app's real ones: Rust can't see a faked disk.
 */
function forgetStoredCards(): void
{
    foreach (MonthlySummary::query()->pluck('id') as $id) {
        Storage::disk('public')->deleteDirectory("monthly-summaries/{$id}");
    }

    foreach (User::query()->pluck('id') as $id) {
        Storage::disk('local')->deleteDirectory("achievements/v1/{$id}");
    }
}

/**
 * Run the banking sync job through the real syncer factory, binding any
 * EnableBanking sync-service mocks the test provides so the resolved syncer
 * uses them instead of the container defaults.
 */
function runSync(
    SyncBankingConnectionJob $job,
    ?object $transactionSync = null,
    ?object $balanceSync = null,
): void {
    if ($transactionSync !== null) {
        app()->instance(TransactionSyncService::class, $transactionSync);
    }

    if ($balanceSync !== null) {
        app()->instance(BalanceSyncService::class, $balanceSync);
    }

    $job->handle(app(BankingConnectionSyncerFactory::class));
}

/**
 * A connection whose accounts the bank serves unevenly. Production had a CaixaBank
 * one in this shape for five weeks: account 1 importing transactions while accounts
 * 2 and 3 sat frozen at the date of the last complete run.
 */
function enableBankingConnectionWithAccounts(int $count): BankingConnection
{
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'status' => BankingConnectionStatus::Active,
        'last_synced_at' => now()->subDay(),
        'consecutive_sync_failures' => 0,
    ]);

    for ($i = 1; $i <= $count; $i++) {
        Account::factory()->connected()->create([
            'user_id' => $user->id,
            'banking_connection_id' => $connection->id,
            'external_account_id' => "ext-{$i}",
        ]);
    }

    return $connection;
}

/**
 * A throwaway P-256 private key in PEM form, the kind Coinbase CDP API keys use,
 * so the client can sign JWTs against a faked HTTP layer.
 */
function testEcPrivateKey(): string
{
    $key = openssl_pkey_new([
        'private_key_type' => OPENSSL_KEYTYPE_EC,
        'curve_name' => 'prime256v1',
    ]);

    openssl_pkey_export($key, $pem);

    return $pem;
}

/**
 * A sync job that believes the queue is on the given attempt, so its retry
 * bookkeeping runs the way it would on a real worker.
 */
function syncJobOnAttempt(BankingConnection $connection, int $attempt): SyncBankingConnectionJob
{
    $job = new SyncBankingConnectionJob($connection);
    $job->job = Mockery::mock(Job::class);
    $job->job->shouldReceive('attempts')->andReturn($attempt);
    $job->job->shouldReceive('isReleased')->andReturn(false);
    $job->job->shouldReceive('isDeletedOrReleased')->andReturn(false);
    $job->job->shouldReceive('hasFailed')->andReturn(false);

    return $job;
}

function finalAttemptJobFor(BankingConnection $connection): SyncBankingConnectionJob
{
    return syncJobOnAttempt($connection, 3);
}

/**
 * Two accounts either side of the archive cutoff, for the surfaces that must
 * stop counting an archived account from the day it was archived.
 *
 * One account is archived mid-May at 10:30 — a time of day, so a cutoff that
 * compares the raw timestamp instead of the day is caught — and the other stays
 * live. Both get the same three expenses: the day before the archive date, the
 * day of, and the day after. So of the archived account's 7000 only the first
 * 1000 may ever count, while the live account keeps all 7000, for 8000 in total
 * over May 2026.
 *
 * Currencies are pinned to the user's so no exchange rate is involved.
 *
 * @return array{archived: Account, active: Account}
 */
function accountsAcrossArchiveCutoff(User $user, Category $category): array
{
    $accounts = [
        'archived' => Account::factory()->create([
            'user_id' => $user->id,
            'currency_code' => $user->currency_code,
            'archived_at' => '2026-05-15 10:30:00',
        ]),
        'active' => Account::factory()->create([
            'user_id' => $user->id,
            'currency_code' => $user->currency_code,
            'archived_at' => null,
        ]),
    ];

    foreach ($accounts as $account) {
        foreach (['2026-05-14' => -1000, '2026-05-15' => -2000, '2026-05-16' => -4000] as $date => $amount) {
            Transaction::factory()->create([
                'user_id' => $user->id,
                'account_id' => $account->id,
                'category_id' => $category->id,
                'currency_code' => $user->currency_code,
                'amount' => $amount,
                'transaction_date' => $date,
            ]);
        }
    }

    return $accounts;
}

/**
 * Fake the external currency-rate provider (the jsdelivr CDN and its pages.dev
 * fallback) that CurrencyConversionService and ExchangeRateService fetch from,
 * returning a deterministic 1:1 rate for every currency. Tests that trigger a
 * currency conversion (e.g. the balance-evolution endpoint) can call this in
 * their setup to stay hermetic under the stray-request guard.
 *
 * The stubs only match the provider's `/currencies/{code}.min.json` path, so
 * they never shadow another test's own Http::fake() nor the stray-request
 * guard for unrelated hosts. They are URL patterns with a fixed body, one per
 * currency the app offers, rather than one closure, so the parity driver can
 * hand them to the Rust server as well.
 */
function fakeCurrencyApi(): void
{
    $stubs = [];

    foreach (config('currencies.options') as $option) {
        $currency = strtolower($option['code']);

        $stubs["*/currencies/{$currency}.min.json"] = Http::response([
            'date' => '2024-01-01',
            $currency => [
                'usd' => 1.0,
                'eur' => 1.0,
                'gbp' => 1.0,
                'jpy' => 1.0,
                'btc' => 1.0,
                'eth' => 1.0,
            ],
        ]);
    }

    Http::fake($stubs);
}

/*
|--------------------------------------------------------------------------
| Public API v1
|--------------------------------------------------------------------------
*/

/**
 * The `Authorization` header for a fresh API personal access token.
 *
 * Also forgets the resolved guards: they cache the first request's user for
 * the rest of the test (each request is a fresh process in production), so
 * a test switching tokens would otherwise keep authenticating the old one.
 *
 * @param  array<int, string>  $abilities
 * @return array{Authorization: string}
 */
function apiV1Bearer(User $user, array $abilities = ['api:read'], ?DateTimeInterface $expiresAt = null): array
{
    app('auth')->forgetGuards();

    return ['Authorization' => 'Bearer '.$user->createToken('api', $abilities, $expiresAt)->plainTextToken];
}

/**
 * Register throwaway routes under the real `api-v1` middleware group, for the
 * cross-cutting behaviour (write abilities, idempotency, errors) no shipped
 * endpoint exercises yet: `POST /api/v1/_test/echo` answers 201 with the body
 * it got (a `name` over 10 characters is a 422), `GET /api/v1/_test/space` names the space the request resolves to
 * and `GET /api/v1/_test/boom` throws.
 */
function registerApiV1TestRoutes(): void
{
    Route::middleware('api-v1')->prefix('api/v1/_test')->name('api.v1._test.')->group(function (): void {
        Route::post('echo', fn (Request $request) => response()->json([
            'data' => ['id' => (string) Str::uuid(), ...$request->validate(['name' => ['sometimes', 'string', 'max:10']])],
        ], 201))->name('echo');
        Route::get('space', fn (Request $request) => (new class extends Controller
        {
            /** @return array{data: array{id: string}} */
            public function __invoke(Request $request): array
            {
                return ['data' => ['id' => $this->space($request)->id]];
            }
        })($request))->name('space');
        Route::get('boom', fn () => throw new RuntimeException('secret internals'))->name('boom');
    });
}

/*
|--------------------------------------------------------------------------
| OAuth (Authorization Code + PKCE)
|--------------------------------------------------------------------------
*/

/**
 * A hosted-callback redirect URI inside the config('mcp.redirect_domains')
 * allowlist (Anthropic's Claude connector callback).
 */
const CLAUDE_CALLBACK = 'https://claude.ai/api/mcp/auth_callback';

/**
 * Generate a PKCE (verifier, S256 challenge) pair.
 *
 * @return array{0: string, 1: string}
 */
function pkcePair(): array
{
    $verifier = Str::random(64);
    $challenge = rtrim(strtr(base64_encode(hash('sha256', $verifier, true)), '+/', '-_'), '=');

    return [$verifier, $challenge];
}

/**
 * A public (PKCE) client, as dynamic client registration creates one.
 */
function oauthClient(string $name = 'Claude', string $redirectUri = CLAUDE_CALLBACK): Client
{
    return app(ClientRepository::class)->createAuthorizationCodeGrantClient(
        name: $name,
        redirectUris: [$redirectUri],
        confidential: false,
    );
}

/**
 * Open the consent screen for the client as the user. A null scope list sends
 * no `scope` parameter at all.
 *
 * @param  list<string>|null  $scopes
 */
function requestOAuthConsent(User $user, Client $client, ?array $scopes, string $challenge): TestResponse
{
    return test()->actingAs($user)->get('/oauth/authorize?'.http_build_query(array_filter([
        'client_id' => $client->id,
        'redirect_uri' => $client->redirect_uris[0],
        'response_type' => 'code',
        'scope' => $scopes === null ? null : implode(' ', $scopes),
        'state' => 'state-token',
        'code_challenge' => $challenge,
        'code_challenge_method' => 'S256',
    ], fn (?string $value): bool => $value !== null)));
}

/**
 * The single-use token a consent screen echoes back in its form.
 */
function consentAuthToken(TestResponse $consent): string
{
    preg_match('/name="auth_token" value="([^"]+)"/', $consent->getContent(), $matches);
    expect($matches[1] ?? null)->not->toBeNull();

    return $matches[1];
}

/**
 * Press the approve button of a consent screen, echoing its single-use token.
 */
function approveOAuthConsent(User $user, Client $client, TestResponse $consent): TestResponse
{
    return test()->actingAs($user)->post('/oauth/authorize', [
        'auth_token' => consentAuthToken($consent),
        'client_id' => $client->id,
        'state' => 'state-token',
    ]);
}

/**
 * The query string of the client callback a response redirects to.
 *
 * @return array<string, string>
 */
function oauthRedirectQuery(TestResponse $response): array
{
    parse_str((string) parse_url((string) $response->headers->get('Location'), PHP_URL_QUERY), $query);

    return $query;
}

/**
 * Drop the browser session the consent flow signed in with, so the next
 * request authenticates with its bearer token alone, as a real client does.
 */
function forgetSignedInUser(): void
{
    app('auth')->forgetGuards();
}

/**
 * Drive the full Authorization Code + PKCE flow for the user and return the
 * issued bearer access token, exactly as Claude/ChatGPT would obtain one:
 * authorize with a code challenge, approve on the consent screen, then
 * exchange the code + verifier at the token endpoint.
 *
 * @param  list<string>|null  $scopes
 */
function issueOAuthToken(User $user, ?array $scopes = ['mcp:use'], ?Client $client = null): string
{
    $client ??= oauthClient();
    [$verifier, $challenge] = pkcePair();

    $consent = requestOAuthConsent($user, $client, $scopes, $challenge)->assertOk();
    $code = oauthRedirectQuery(approveOAuthConsent($user, $client, $consent)->assertRedirect())['code'] ?? null;
    expect($code)->not->toBeNull();

    $token = test()->post('/oauth/token', [
        'grant_type' => 'authorization_code',
        'client_id' => $client->id,
        'redirect_uri' => $client->redirect_uris[0],
        'code_verifier' => $verifier,
        'code' => $code,
    ])->assertOk()->json('access_token');

    return $token;
}

/**
 * Bind a Stripe client whose paid-invoice listing answers with invoices for
 * the given amounts (in cents). A trial opens with a paid invoice for 0.
 * Its cancelled-subscription listing answers with one subscription ended for
 * the given `cancellation_details.reason`, or none at all when
 * `$hasCancelledSubscription` is false.
 *
 * @param  list<int>  $amountsPaid
 */
function bindStripeBillingHistory(
    array $amountsPaid,
    string $customerId = 'cus_cancelled',
    ?string $cancellationReason = null,
    bool $hasCancelledSubscription = true,
): void {
    $invoiceService = Mockery::mock(InvoiceService::class);
    $invoiceService->shouldReceive('all')
        ->with(Mockery::on(fn (array $params): bool => $params['status'] === 'paid' && $params['customer'] === $customerId))
        ->andReturn(StripeCollection::constructFrom([
            'object' => 'list',
            'data' => array_map(fn (int $amount) => ['object' => 'invoice', 'status' => 'paid', 'amount_paid' => $amount], $amountsPaid),
            'has_more' => false,
        ]));

    $subscriptionService = Mockery::mock(SubscriptionService::class);
    $subscriptionService->shouldReceive('all')
        ->with(Mockery::on(fn (array $params): bool => $params['status'] === 'canceled' && $params['customer'] === $customerId))
        ->andReturn(StripeCollection::constructFrom([
            'object' => 'list',
            'data' => $hasCancelledSubscription ? [[
                'object' => 'subscription',
                'id' => 'sub_ended',
                'status' => 'canceled',
                'ended_at' => now()->subMinute()->getTimestamp(),
                'cancellation_details' => ['reason' => $cancellationReason, 'comment' => null, 'feedback' => null],
            ]] : [],
            'has_more' => false,
        ]));

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->invoices = $invoiceService;
    $stripeClient->subscriptions = $subscriptionService;
    app()->bind(StripeClient::class, fn () => $stripeClient);
}

/**
 * Bind a Stripe client that answers the dunning's reads: any invoice with the
 * given status (or the given failure) and any subscription with the given
 * one. Counts the reads, so a test can tell whether Stripe was asked at all.
 *
 * @return ArrayObject<string, int>
 */
function fakeStripeForDunning(string $invoiceStatus = 'open', string $subscriptionStatus = 'past_due', ?Throwable $invoiceFailure = null): ArrayObject
{
    $reads = new ArrayObject(['invoices' => 0, 'subscriptions' => 0]);

    $invoiceService = Mockery::mock(InvoiceService::class);
    $invoiceService->shouldReceive('retrieve')->andReturnUsing(function (string $id) use ($reads, $invoiceStatus, $invoiceFailure): StripeInvoice {
        $reads['invoices']++;

        if ($invoiceFailure !== null) {
            throw $invoiceFailure;
        }

        return StripeInvoice::constructFrom(['id' => $id, 'object' => 'invoice', 'status' => $invoiceStatus]);
    });

    $subscriptionService = Mockery::mock(SubscriptionService::class);
    $subscriptionService->shouldReceive('retrieve')->andReturnUsing(function (string $id) use ($reads, $subscriptionStatus): Subscription {
        $reads['subscriptions']++;

        return Subscription::constructFrom(['id' => $id, 'object' => 'subscription', 'status' => $subscriptionStatus]);
    });

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->invoices = $invoiceService;
    $stripeClient->subscriptions = $subscriptionService;
    app()->bind(StripeClient::class, fn () => $stripeClient);

    return $reads;
}

/*
|--------------------------------------------------------------------------
| Forecast history
|--------------------------------------------------------------------------
|
| The forecast learns from a user's past: these book that past on an account,
| in its own currency, the way a bank would describe it.
|
*/

/**
 * @param  array<string, mixed>  $attributes
 */
function forecastCharge(Account $account, string $date, int $amount, string $description, ?Category $category = null, array $attributes = []): Transaction
{
    return Transaction::factory()->create([
        'user_id' => $account->user_id,
        'account_id' => $account->id,
        'category_id' => $category?->id,
        'description' => $description,
        'transaction_date' => $date,
        'amount' => $amount,
        'currency_code' => $account->currency_code,
        ...$attributes,
    ]);
}

/**
 * The same charge on the same day of each month, from the first date on.
 *
 * @param  list<int>|int  $amounts  One per month, or the same every month.
 * @return list<Transaction>
 */
function forecastMonthlyCharges(Account $account, string $firstDate, int $months, array|int $amounts, string|Closure $description, ?Category $category = null, int $stepMonths = 1): array
{
    $charges = [];

    for ($index = 0; $index < $months; $index++) {
        $date = ForecastCalendar::addMonths($firstDate, $index * $stepMonths);
        $amount = is_array($amounts) ? $amounts[$index] : $amounts;
        $text = $description instanceof Closure ? $description($index, $date) : $description;
        $charges[] = forecastCharge($account, $date, $amount, $text, $category);
    }

    return $charges;
}

function forecastExpenseCategory(User $user, ?Category $parent = null, ?string $name = null): Category
{
    return forecastCategory($user, CategoryType::Expense, $parent, $name);
}

function forecastIncomeCategory(User $user, ?Category $parent = null, ?string $name = null): Category
{
    return forecastCategory($user, CategoryType::Income, $parent, $name);
}

function forecastCategory(User $user, CategoryType $type, ?Category $parent = null, ?string $name = null): Category
{
    $factory = Category::factory();

    return ($parent !== null ? $factory->childOf($parent) : $factory)->create([
        'user_id' => $user->id,
        'type' => $type,
        'name' => $name ?? Str::random(10),
    ]);
}

/**
 * A recurring-charges history as seen today, laid out as it was on 26 Nov 2026,
 * the day the tests that travel there were written for: a checking account
 * paying a gym (45.00, 24 days before the day of the month today is) and
 * Netflix (21 days before; 14.99, then 15.99 for the latest two months) every
 * month in "Leisure", a home insurance (300.00, 14 days before) every quarter,
 * and transferring 500 to savings every month (16 days before); it is also
 * paid a salary (25 days before). Seven months of it, the latest within the
 * last month; on 26 Nov 2026 that is May to November, on the 2nd, 5th, 12th, 10th
 * and 1st.
 *
 * @return array{0: Account, 1: Category}
 */
function recurringChargesHistory(User $user): array
{
    $today = now()->toImmutable()->startOfDay();
    $monthsAgo = fn (int $months, int $daysBefore): string => $today->subMonthsNoOverflow($months)->subDays($daysBefore)->toDateString();

    $checking = Account::factory()->create(['user_id' => $user->id, 'name' => 'Checking', 'type' => AccountType::Checking, 'currency_code' => 'EUR']);
    $savings = Account::factory()->create(['user_id' => $user->id, 'name' => 'Savings', 'type' => AccountType::Savings, 'currency_code' => 'EUR']);
    AccountBalance::factory()->create(['account_id' => $checking->id, 'balance_date' => $monthsAgo(0, 1), 'balance' => 500000]);

    $leisure = forecastExpenseCategory($user, name: 'Leisure');
    $streaming = forecastExpenseCategory($user, $leisure, 'Streaming');
    $insurance = forecastExpenseCategory($user, name: 'Insurance');
    $salary = forecastIncomeCategory($user, name: 'Salary');
    $transfer = forecastCategory($user, CategoryType::Transfer, name: 'Transfer');

    foreach (range(6, 0) as $months) {
        forecastCharge($checking, $monthsAgo($months, 24), -4500, 'GYM', $leisure, ['creditor_name' => 'Basic Fit']);
        forecastCharge($checking, $monthsAgo($months, 21), $months >= 2 ? -1499 : -1599, 'NETFLIX.COM', $streaming, ['creditor_name' => 'Netflix']);
        forecastCharge($checking, $monthsAgo($months, 25), 250000, 'NOMINA', $salary, ['debtor_name' => 'ACME']);
        forecastCharge($checking, $monthsAgo($months, 16), -50000, 'TO SAVINGS', $transfer, ['creditor_name' => 'Me']);
        forecastCharge($savings, $monthsAgo($months, 16), 50000, 'FROM CHECKING', $transfer, ['debtor_name' => 'Me']);
    }

    foreach ([9, 6, 3, 0] as $months) {
        forecastCharge($checking, $monthsAgo($months, 14), -30000, 'MAPFRE HOGAR', $insurance, ['creditor_name' => 'Mapfre']);
    }

    return [$checking, $leisure];
}

/**
 * Press the transactions list's "Load more" button where it sits, without
 * scrolling to it.
 *
 * The button also loads the next page by itself once scrolled near (an
 * IntersectionObserver). Playwright's click scrolls the button into view
 * first, so the observer could win the race: the button turned into
 * "Loading", then went away with the last page, and the click waited on it
 * until it timed out. A DOM click leaves the page where it is, so only the
 * button loads the page.
 */
function clickLoadMore(mixed $page): mixed
{
    return $page->assertScript(<<<'JS'
        function () {
            const button = [...document.querySelectorAll('button')]
                .find((element) => element.textContent.trim() === 'Load more');
            button?.click();

            return Boolean(button);
        }
        JS);
}
