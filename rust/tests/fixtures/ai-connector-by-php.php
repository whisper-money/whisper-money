<?php

/*
 * What PHP answers about the dashboard's AI Connector notice, for `ai_connector_parity.rs`: random users
 * with the flag on, off or never read, who used the connector or not (tool calls, OAuth apps live,
 * revoked and expired, personal tokens of every ability), and six months of spending built around the
 * finding's floors: rises at and one minor unit under each, ties, refunds, uncategorized money that could
 * explain a rise, estimates, foreign currencies of 0, 2, 3 and 8 decimals, shares, archived and deleted
 * accounts, categories three levels deep, some deleted or another user's. "Now" falls on the edges of a
 * week and a month, near midnight, in many timezones.
 *
 * Regenerate from the repository root, against a migrated scratch database (`WORLDS` and `SEED` make a
 * larger or another run):
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-connector-by-php.php \
 *         > rust/tests/fixtures/ai-connector-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Enums\LabelSource;
use App\Features\AiConnectorNotice;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\ExchangeRate;
use App\Models\Label;
use App\Models\McpToolCall;
use App\Models\Transaction;
use App\Models\User;
use App\Services\CurrencyOptions;
use App\Services\ExchangeRateService;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\Str;
use Inertia\Inertia;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand((int) (getenv('SEED') ?: 20261224));
config([
    'app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'app.url' => 'http://localhost',
    'app.demo.email' => 'demo@whisper.money', 'app.press.email' => 'prensa@whisper.money',
]);
URL::forceRootUrl('http://localhost');

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};
// As in the test suite, which runs without the CSRF check.
$client->withoutMiddleware(PreventRequestForgery::class);

$send = function (User $user, string $method, string $uri, array $headers = []) use ($client): array {
    Cache::flush();
    Feature::flushCache();
    app('auth')->forgetGuards();
    app()->forgetInstance(ExchangeRateService::class);
    // A route keeps its controller, and with it the rates it read for the scenario before.
    foreach (Route::getRoutes() as $route) {
        $route->flushController();
    }
    app('session')->driver()->flush();
    $client->flushHeaders()->actingAs($user->fresh());
    $response = $client->{$method}($uri, ...array_filter([
        'data' => $method === 'post' ? [] : null,
        'headers' => ['Accept' => 'application/json', 'Referer' => 'http://localhost/dashboard', ...$headers],
    ], fn (?array $argument): bool => $argument !== null));
    $page = str_contains((string) $response->headers->get('Content-Type'), 'json') ? $response->json() : null;

    return ['status' => $response->getStatusCode(), 'location' => $response->headers->get('Location'), 'body' => $page];
};
$inertia = fn (array $headers = []): array => ['Accept' => 'text/html, application/xhtml+xml', 'X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia::getVersion(), 'X-Requested-With' => 'XMLHttpRequest', ...$headers];
$noticeProps = function (User $user, string $uri) use ($send, $inertia): array {
    $answer = $send($user, 'get', $uri, $inertia(['X-Inertia-Partial-Component' => 'dashboard', 'X-Inertia-Partial-Data' => 'aiConnectorNotice']));

    return ['uri' => $uri, 'status' => $answer['status'], 'has' => array_key_exists('aiConnectorNotice', $answer['body']['props'] ?? []), 'notice' => $answer['body']['props']['aiConnectorNotice'] ?? null];
};

$currencies = ['EUR', 'EUR', 'EUR', 'USD', 'JPY', 'COP', 'CLP', 'KWD', 'KWD', 'BTC'];
$unitOf = fn (string $currency): int => 10 ** app(CurrencyOptions::class)->decimals($currency);

$worlds = [];
for ($index = 0; $index < (int) (getenv('WORLDS') ?: 70); $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    Carbon::setTestNow('2025-01-01 00:00:00');

    $month = CarbonImmutable::parse($pick(['2026-12-01', '2026-03-01', '2028-03-01', '2028-02-01', '2027-01-01', '2026-07-01', '2026-10-01', '2026-05-01']));
    $dayOfMonth = min($pick([6, 7, 7, 8, 12, 15, 20, 24, 27, 28, 29, 30, 31, 31]), $month->daysInMonth);
    $timezone = $pick(['UTC', 'Europe/Madrid', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland', 'Pacific/Kiritimati', 'Asia/Kolkata', 'America/Santiago', null]);
    $now = CarbonImmutable::parse($month->day($dayOfMonth)->toDateString().' '.$pick(['00:20:00', '12:00:00', '23:40:00']), $timezone ?? 'UTC')->utc();
    $today = $month->day($dayOfMonth);

    $currency = $pick($currencies);
    $unit = $unitOf($currency);
    $user = User::factory()->onboarded()->create([
        'currency_code' => $currency, 'timezone' => $timezone, 'locale' => $pick(['en', 'en', 'es', 'fr']),
        'onboarded_at' => $maybe(93) ? $now->subYear() : $now->subDays(mt_rand(1, 16)),
        'dashboard_setup_dismissed_at' => $maybe(10) ? $now->subDay() : null,
        'ai_connector_notice_dismissed_at' => $maybe(4) ? $now->subDay() : null,
        ...($maybe(4) ? ['email' => $pick(['demo@whisper.money', 'prensa@whisper.money'])] : []),
    ]);
    $stranger = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $owned = ['user_id' => $user->id, 'space_id' => $user->activeSpace()->id];
    $foreign = ['user_id' => $stranger->id, 'space_id' => $stranger->activeSpace()->id];

    $bases = array_values(array_unique([strtolower($currency), 'eur', 'usd']));
    for ($ago = -1; $ago <= 6; $ago++) {
        foreach ($bases as $base) {
            $rates = [];
            foreach (['eur', 'usd', 'jpy', 'cop', 'clp', 'kwd', 'btc'] as $code) {
                if ($code !== $base) {
                    $rates[$code] = round(mt_rand(20, 3000) / 700, 6);
                }
            }
            if ($maybe(95)) {
                ExchangeRate::query()->create(['base_currency' => $base, 'date' => $month->subMonthsNoOverflow($ago)->toDateString(), 'rates' => $rates]);
            }
        }
    }

    $onlyInvests = $maybe(3);
    $accounts = [];
    foreach (range(0, $pick([0, 0, 1, 1, 2])) as $position) {
        $accounts[] = Account::factory()->create([
            ...$owned, 'name' => 'Account '.$position, 'position' => $position,
            'type' => $onlyInvests ? AccountType::Investment : ($position === 0 ? AccountType::Checking : $pick([AccountType::CreditCard, AccountType::Savings, AccountType::Checking])),
            'currency_code' => $maybe(85) ? $currency : $pick($currencies),
            'ownership_percentage' => $maybe(12) ? $pick([50, 33]) : 100,
            'archived_at' => $position > 0 && $maybe(20) ? $today->subDays(mt_rand(0, 60))->toDateString().' 10:00:00' : null,
            'deleted_at' => $position > 0 && $maybe(8) ? $now : null,
        ]);
    }
    $strangersAccount = Account::factory()->create([...$foreign, 'currency_code' => 'EUR']);
    foreach ($accounts as $account) {
        if ($maybe(50)) {
            AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => $today->subDays(30)->toDateString(), 'balance' => 100 * $unit]);
        }
    }

    $category = fn (CategoryType $type, ?Category $parent = null, array $attributes = []): Category => Category::factory()->create([
        ...$owned, 'type' => $type, 'parent_id' => $parent?->id, 'name' => $pick(['Food', 'Ocio y ñapas ✓', 'Rent', 'Travel']).' '.mt_rand(), ...$attributes,
    ]);
    $spend = function (?Category $category, string $date, int $amount, array $attributes = []) use ($owned, $accounts, $currency, $pick, $maybe): Transaction {
        return Transaction::factory()->create([
            ...$owned, 'account_id' => $maybe(75) ? $accounts[0]->id : $pick($accounts)->id, 'category_id' => $category?->id,
            'description' => 'M', 'notes' => null, 'currency_code' => $currency, 'amount' => -$amount, 'transaction_date' => $date, ...$attributes,
        ]);
    };

    // Whether the history can prove a rise: each account's first movement, some of them too late.
    $lastMonth = $month->subMonthNoOverflow();
    if (! $onlyInvests || $maybe(50)) {
        foreach ($accounts as $account) {
            $first = $maybe(96) ? $pick([$month->subMonthsNoOverflow(5), $lastMonth->subDay(), $month->subYear()]) : $pick([$lastMonth, $lastMonth->addDays(9), $today]);
            $spend(null, $first->toDateString(), mt_rand(1, 3), ['account_id' => $account->id]);
        }
    }

    // Categories around the floors: what each had spent by this day of last month, and how much more now.
    $sameDays = min($dayOfMonth, $lastMonth->daysInMonth);
    $before = [];
    $tops = [];
    foreach (range(0, mt_rand(0, 4)) as $position) {
        $tops[$position] = $category($maybe(94) ? CategoryType::Expense : $pick([CategoryType::Income, CategoryType::Transfer, CategoryType::Savings]), null, ['deleted_at' => $maybe(6) ? $now : null]);
        $before[$position] = $pick([0, mt_rand(1, 30), mt_rand(40, 400), mt_rand(40, 400), 100, 1000]) * $unit + $pick([0, 0, mt_rand(0, 99)]);
    }
    $total = array_sum($before);
    $rise = 0;
    foreach ($tops as $position => $top) {
        $share = intdiv($total * 3, 100);
        $rise = $pick([
            20 * $unit, 20 * $unit - 1, intdiv($before[$position], 5), intdiv($before[$position] + 4, 5), intdiv($before[$position], 5) - 1,
            $share, $share + 1, $share - 1, $rise, $rise, -mt_rand(1, 50) * $unit, ...array_fill(0, 8, mt_rand(20, 900) * $unit),
        ]);
        $holders = [$top];
        if ($maybe(40)) {
            $holders[] = $child = $category($top->type, $top, ['deleted_at' => $maybe(10) ? $now : null]);
            if ($maybe(40)) {
                $holders[] = $category($top->type, $child);
            }
        }
        // Paid at once, or in parts with a refund, on the first and the last day compared.
        $pay = function (CarbonImmutable $from, int $days, int $amount) use ($spend, $pick, $maybe, $holders, $unit): void {
            $refund = $maybe(20) ? mt_rand(1, 40) * $unit : 0;
            $part = $maybe(30) ? intdiv($amount, 3) : 0;
            foreach ([$amount + $refund - $part, $part, -$refund] as $paid) {
                if ($paid !== 0) {
                    $spend($pick($holders), $from->addDays($pick([0, $days - 1, mt_rand(0, $days - 1)]))->toDateString(), $paid);
                }
            }
        };
        $pay($lastMonth, $sameDays, $before[$position]);
        $pay($month, $dayOfMonth, $before[$position] + $rise);
        if ($sameDays < $lastMonth->daysInMonth && $maybe(40)) {
            $spend($pick($holders), $lastMonth->addDays(mt_rand($sameDays, $lastMonth->daysInMonth - 1))->toDateString(), mt_rand(1, 600) * $unit);
        }
        if ($dayOfMonth < $month->daysInMonth && $maybe(20)) {
            $spend($pick($holders), $today->addDay()->toDateString(), 5000 * $unit);
        }
        foreach (range(2, 5) as $ago) {
            if ($maybe(60)) {
                $earlier = $month->subMonthsNoOverflow($ago);
                $spend($pick($holders), $pick([$earlier, $earlier->endOfMonth(), $earlier->addDays(13)])->toDateString(), $pick([$before[$position] + $rise, $before[$position] + $rise - 1, mt_rand(1, 900) * $unit, -mt_rand(1, 90) * $unit]));
            }
        }
    }

    // Money no category claims, some of it enough to explain the last rise.
    if ($maybe(35)) {
        $spend(null, $lastMonth->addDays(mt_rand(0, $sameDays - 1))->toDateString(), $pick([$rise, $rise - 1, $rise + 1, $unit, -40 * $unit]));
    }
    if ($maybe(35)) {
        $spend(null, $month->subMonthsNoOverflow(mt_rand(2, 5))->addDays(3)->toDateString(), mt_rand(1, 900) * $unit);
    }
    // Foreign money, another share, an estimate, a deleted row, another user's category, account or row.
    foreach (range(1, 6) as $_) {
        $date = $pick([$month, $lastMonth])->addDays(mt_rand(0, $sameDays - 1))->toDateString();
        $other = $pick($currencies);
        match (mt_rand(1, 14)) {
            1, 2, 3 => $spend($pick($tops), $date, mt_rand(1, 90_000) * $pick([1, intdiv($unitOf($other), 100) ?: 1]), ['currency_code' => $maybe(85) ? $other : $pick(['', strtolower($other)])]),
            4, 5 => $spend($pick($tops), $date, mt_rand(1, 90) * $unit + 1, ['ownership_percentage' => $pick([0, 33.33, 50, 100])]),
            6 => $spend($pick($tops), $date, 700 * $unit)->labels()->attach(Label::factory()->create([...$owned, 'source' => LabelSource::Estimate])),
            7 => $spend($pick($tops), $date, 700 * $unit, ['deleted_at' => $now]),
            8 => $spend(Category::factory()->create([...$foreign, 'type' => CategoryType::Expense]), $date, 700 * $unit),
            9 => $spend($pick($tops), $date, 60 * $unit, ['account_id' => $strangersAccount->id]),
            10 => Transaction::factory()->create([...$foreign, 'account_id' => $accounts[0]->id, 'category_id' => $tops[0]->id, 'currency_code' => $currency, 'amount' => -700 * $unit, 'transaction_date' => $date, 'notes' => null]),
            default => null,
        };
    }

    // How they used the connector, if they did.
    $token = function (User $holder, array $scopes) use ($pick, $maybe, $now): void {
        [$name, $redirects] = $pick([
            ['Claude', ['https://claude.ai/api/mcp/auth_callback']], ['Whatever', ['https://chatgpt.com/connector_platform_oauth_redirect']],
            ['Claude', ['http://localhost:8123/callback']], ['Mixed', ['https://claude.ai/api/mcp/auth_callback', 'https://evil.test/callback']],
        ]);
        $clientId = (string) Str::uuid();
        $connected = $now->subDays(mt_rand(1, 90));
        if ($maybe(92)) {
            DB::table('oauth_clients')->insert(['id' => $clientId, 'name' => $name, 'redirect_uris' => json_encode($redirects), 'grant_types' => '["authorization_code","refresh_token"]', 'revoked' => false, 'created_at' => $connected, 'updated_at' => $connected]);
        }
        DB::table('oauth_access_tokens')->insert([
            'id' => $id = Str::random(80), 'user_id' => $holder->id, 'client_id' => $clientId, 'scopes' => json_encode($scopes), 'revoked' => $maybe(30),
            'created_at' => $connected, 'updated_at' => $connected, 'expires_at' => $maybe(60) ? $now->addDay() : $now->subDay(),
        ]);
        if ($maybe(50)) {
            DB::table('oauth_refresh_tokens')->insert(['id' => Str::random(80), 'access_token_id' => $id, 'revoked' => $maybe(30), 'expires_at' => $maybe(70) ? $now->addMonth() : $now->subDay()]);
        }
    };
    if ($maybe(4)) {
        McpToolCall::factory()->create(['user_id' => $user->id]);
    }
    if ($maybe(12)) {
        foreach (range(1, mt_rand(1, 3)) as $_) {
            $token($user, $pick([['mcp:use'], ['mcp:use'], ['api:use'], ['api:use', 'mcp:use'], []]));
        }
    }
    if ($maybe(12)) {
        $user->createToken('cli', $pick([['mcp:read'], ['mcp:read', 'mcp:write'], ['*'], ['api:read'], ['api:read'], []]), $maybe(30) ? $now->subDay() : null);
    }
    if ($maybe(15)) {
        McpToolCall::factory()->create(['user_id' => $stranger->id]);
        $token($stranger, ['mcp:use']);
        $stranger->createToken('cli', ['mcp:read']);
    }

    $dashboard = Dashboard::factory()->create(['user_id' => $user->id]);
    $strangersDashboard = Dashboard::factory()->create(['user_id' => $stranger->id]);
    if ($maybe(6)) {
        $user->forceFill(['default_dashboard_id' => $dashboard->id])->save();
    }
    Carbon::setTestNow($now);
    if ($maybe(92)) {
        Feature::for($user)->activate(AiConnectorNotice::class);
    } elseif ($maybe(50)) {
        Feature::for($user)->deactivate(AiConnectorNotice::class);
    }

    $userIds = [$user->id, $stranger->id];
    $accountIds = Account::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    $transactionIds = Transaction::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    $spaceIds = DB::table('spaces')->whereIn('owner_id', $userIds)->pluck('id')->all();
    $tokenIds = DB::table('oauth_access_tokens')->whereIn('user_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('exchange_rates', 'base_currency', $bases), $insert('dashboards', 'user_id', $userIds),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->whereNotNull('bank_id')->distinct()->pluck('bank_id')->all()),
        $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('mcp_tool_calls', 'user_id', $userIds), $insert('oauth_access_tokens', 'id', $tokenIds), $insert('oauth_refresh_tokens', 'access_token_id', $tokenIds),
        $insert('oauth_clients', 'id', DB::table('oauth_access_tokens')->whereIn('id', $tokenIds)->pluck('client_id')->all()),
        $insert('personal_access_tokens', 'tokenable_id', $userIds), $insert('features', 'scope', ['App\Models\User|'.$user->id]),
    ]));

    $page = $send($user, 'get', '/dashboard', $inertia());
    $features = DB::table('features')->where('scope', 'App\Models\User|'.$user->id)->orderBy('name')->pluck('value', 'name')->all();
    $notices = array_map(fn (string $query): array => $noticeProps($user, '/dashboard'.$query), ['', '?dashboard='.$pick([$dashboard->id, $strangersDashboard->id, 'system', 'nope'])]);
    $status = $send($user, 'get', '/dashboard/ai-connector/status');
    $user = $user->fresh();
    $dismissal = $send($user, 'post', '/dashboard/ai-connector/dismiss');
    $worlds[] = [
        'at' => $now->toIso8601ZuluString(), 'user' => $user->id, 'currency' => $currency, 'sql' => $sql,
        'page' => ['status' => $page['status'], 'deferred' => $page['body']['deferredProps'], 'dismissed_at' => $page['body']['props']['auth']['user']['ai_connector_notice_dismissed_at']],
        'features' => $features, 'notices' => $notices, 'connection' => $status, 'dismissal' => $dismissal,
        'dismissed' => DB::table('users')->where('id', $user->id)->first(['ai_connector_notice_dismissed_at', 'updated_at']),
        'after' => $noticeProps($user, '/dashboard'),
    ];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";
