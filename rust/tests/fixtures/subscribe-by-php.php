<?php

/*
 * What PHP makes of the pages under `/subscribe`, for `subscribe_parity.rs`: random users (still
 * onboarding or done, paying any tier, paused, lapsed, seeded, the demo account, never paid; with
 * banks, AI consent, movements, estimates, a lead's promotion code, the second offer shown or not)
 * open the paywall, the free-plan confirmation, Stripe's checkout with every kind of query, the way
 * back from it, choose the free plan, answer its survey, and open a page of the app, whose shared
 * props say what the plan unlocks.
 *
 * Recorded per step: the response (status, where it redirects, the page and its own props), what the
 * session is left holding, every request sent to Stripe with the answer it got (method, path,
 * parameters, and the headers that matter), and the rows afterwards. No provider is reached: a
 * stand-in replaces the SDK's HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/subscribe-by-php.php \
 *         > rust/tests/fixtures/subscribe-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\FreePlanSurveyReason;
use App\Enums\UpsellSource;
use App\Http\Middleware\HandleInertiaRequests;
use App\Models\Account;
use App\Models\AiConsent;
use App\Models\AutomationRule;
use App\Models\BankingConnection;
use App\Models\Category;
use App\Models\Label;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserLead;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Cookie\CookieValuePrefix;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;
use Stripe\ApiRequestor;
use Stripe\HttpClient\ClientInterface;
use Stripe\Util\Util;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
Http::preventStrayRequests();
config([
    'app.debug' => false,
    'app.demo.email' => 'demo@example.com',
    'cache.default' => 'array',
    'session.driver' => 'array',
    'cashier.secret' => 'sk_test_cross_check',
    'mail.drip_emails_enabled' => false,
    'mail.email_verification_enabled' => false,
]);

/** Stripe, answering what `$answer` makes of each request, and recording both. */
$stripe = new class implements ClientInterface
{
    /** @var list<array<string, mixed>> */
    public array $sent = [];

    public Closure $answer;

    public function request($method, $absUrl, $headers, $params, $hasFile, $apiMode = 'v1', $maxNetworkRetries = null)
    {
        $path = parse_url($absUrl, PHP_URL_PATH);
        $named = [];
        foreach ($headers as $header) {
            [$name, $value] = explode(': ', $header, 2);
            $named[strtolower($name)] = $value;
        }
        $flat = collect(Util::flattenParams($params))->mapWithKeys(fn (array $pair): array => [$pair[0] => (string) $pair[1]])->sortKeys()->all();
        $answer = ($this->answer)("{$method} {$path}", $flat);
        $this->sent[] = [
            'method' => strtoupper($method),
            'path' => $path,
            'params' => (object) $flat,
            'authorization' => $named['authorization'],
            'version' => $named['stripe-version'],
            'retries' => $maxNetworkRetries ?? 0,
            'answer' => $answer,
        ];

        return [json_encode($answer['json']), $answer['status'], []];
    }
};
ApiRequestor::setHttpClient($stripe);
$counter = 0;
$stripe->answer = function (string $request, array $params) use ($pick, $maybe, &$counter): array {
    $counter++;
    $error = fn (int $status, string $code): array => ['status' => $status, 'json' => ['error' => ['type' => $status < 500 ? 'invalid_request_error' : 'api_error', 'code' => $code, 'message' => "Refused: {$code}"]]];
    if ($maybe(4)) {
        return $error(500, 'api_down');
    }
    if ($request === 'get /v1/prices') {
        $keys = array_values(array_filter($params, fn (string $name): bool => str_starts_with($name, 'lookup_keys'), ARRAY_FILTER_USE_KEY));

        return ['status' => 200, 'json' => ['object' => 'list', 'data' => $maybe(5) ? [] : array_map(
            fn (string $key): array => ['id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key], $keys,
        )]];
    }
    if ($request === 'post /v1/customers') {
        return ['status' => 200, 'json' => ['id' => "cus_new_{$counter}", 'object' => 'customer']];
    }
    if (str_starts_with($request, 'get /v1/customers/')) {
        return $maybe(5) ? $error(404, 'resource_missing') : ['status' => 200, 'json' => ['id' => basename($request), 'object' => 'customer']];
    }
    if ($request === 'get /v1/promotion_codes') {
        return ['status' => 200, 'json' => ['object' => 'list', 'data' => $maybe(20) ? [] : [['id' => "promo_{$counter}", 'object' => 'promotion_code']]]];
    }
    if (isset($params['discounts[0][coupon]']) && $maybe(45)) {
        return $maybe(75) ? $error($pick([400, 404]), 'resource_missing') : $error(400, 'coupon_expired');
    }

    return ['status' => 200, 'json' => ['id' => "cs_{$counter}", 'object' => 'checkout.session', 'url' => "https://checkout.stripe.test/c/pay/cs_{$counter}"]];
};

$kernel = app(Kernel::class);
/** What each page is about, and what every page shares of the plan. */
$ownProps = ['stats', 'canUseFreePlan', 'canEscapeToFreePlan', 'canManageConnectionsForFreePlan', 'pause', 'banks', 'transactionsCount', 'hasAiConsent', 'gate', 'continueUrl', 'showSecondOffer', 'source', 'subscriptionsEnabled'];

/** One call through the HTTP kernel, as the user, with a session holding `$return`: what comes of it. */
$call = function (string $userId, string $method, string $uri, ?array $body, ?array $return) use ($kernel, $ownProps): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser(User::query()->findOrFail($userId));
    app('auth')->shouldUse('web');
    $store = app('session')->driver();
    $store->setId($id = Str::random(40));
    $store->start();
    $store->flush();
    if ($return !== null) {
        $store->put('subscription.onboarding_return', $return);
    }
    $store->save();
    $cookie = config('session.cookie');
    $request = Request::create($uri, $method, [], [$cookie => app('encrypter')->encrypt(CookieValuePrefix::create($cookie, app('encrypter')->getKey()).$id, false)], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => $method === 'POST' ? 'application/json' : 'text/html',
        'HTTP_SEC_FETCH_SITE' => 'same-origin',
        // A page as JSON, which needs no built assets.
        ...($method === 'GET' ? ['HTTP_X_INERTIA' => 'true', 'HTTP_X_INERTIA_VERSION' => (string) app(HandleInertiaRequests::class)->version(Request::create('/'))] : []),
    ], $body === null ? null : json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $content = (string) $response->getContent();
    $status = $response->getStatusCode();
    $seen = ['status' => $status];
    if ($response->isRedirect()) {
        $seen['location'] = $response->headers->get('Location');
    } elseif ($status === 422) {
        $seen['errors'] = json_decode($content, true)['errors'];
    } elseif ($uri === '/subscribe/second-offer/backlog' && $status === 200) {
        $seen['json'] = json_decode($content, true);
    } elseif ($response->headers->has('X-Inertia')) {
        $page = json_decode($content, true);
        $seen['page'] = [
            'component' => $page['component'],
            'props' => array_intersect_key($page['props'], array_flip($ownProps)),
            'auth' => array_diff_key($page['props']['auth'] ?? [], ['user' => true]),
            // Without the reason, whose new values (#1658) come with the banking port.
            'issues' => array_column($page['props']['bankConnectionIssues'] ?? [], 'id'),
        ];
    }
    if ($status < 500) {
        $seen['return'] = $request->session()->get('subscription.onboarding_return');
    }

    return $seen;
};

/** The rows the steps write, as the replay reads them. */
$effects = fn (string $userId): array => [
    'user' => (array) DB::table('users')->where('id', $userId)->first(['stripe_id', 'paywall_seen_at', 'second_offer_shown_at']),
    'consents' => DB::table('ai_consents')->where('user_id', $userId)->orderBy('accepted_at')->orderBy('version')->orderBy('revoked_at')
        ->get(['scope', 'version', 'accepted_at', 'revoked_at'])->map(fn ($row) => (array) $row)->all(),
    'connections' => DB::table('banking_connections')->where('user_id', $userId)->orderBy('id')
        ->get(['id', 'status', 'deleted_at'])->map(fn ($row) => (array) $row)->all(),
    'accounts' => DB::table('accounts')->where('user_id', $userId)->orderBy('id')
        ->get(['id', 'banking_connection_id', 'deleted_at'])->map(fn ($row) => (array) $row)->all(),
    'answers' => DB::table('free_plan_survey_responses')->where('user_id', $userId)->orderBy('reason')->orderBy('details')->orderBy('gate')
        ->get(['reason', 'details', 'gate', 'converted_at'])->map(fn ($row) => (array) $row)->all(),
];

$ago = fn (array $hours): Carbon => now()->subHours($pick($hours))->subMinutes(mt_rand(1, 50));
$sources = array_column(UpsellSource::cases(), 'value');
$query = function () use ($pick, $maybe, $sources): string {
    return http_build_query(array_filter([
        'plan' => $maybe(80) ? $pick(['monthly', 'monthly', 'yearly', 'yearly', ' yearly ', 'weekly', 'yearly.features', '']) : null,
        'tier' => $maybe(30) ? $pick(['latam', 'latam', 'latam', 'high', '']) : null,
        'source' => $maybe(80) ? $pick([...$sources, ...array_fill(0, 12, 'second_offer'), 'bogus', '']) : null,
        'preselected_plan' => $maybe(40) ? $pick(['monthly', 'yearly', 'weekly', 'yearly.features', '']) : null,
    ], fn (?string $value): bool => $value !== null));
};

$groups = [
    ['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => true, 'subscriptions.second_offer' => true, 'subscriptions.default_plan' => 'yearly', 'subscriptions.second_offer_coupon.id' => 'wm_offer', 'subscriptions.tax_rates' => ['txr_1', 'txr_2']],
    ['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => false, 'subscriptions.second_offer' => true, 'subscriptions.default_plan' => 'monthly', 'subscriptions.second_offer_coupon.id' => 'wm_offer', 'subscriptions.tax_rates' => ['txr_1']],
    ['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => true, 'subscriptions.second_offer' => false, 'subscriptions.default_plan' => 'yearly', 'subscriptions.second_offer_coupon.id' => '', 'subscriptions.tax_rates' => []],
    ['subscriptions.enabled' => false, 'subscriptions.latam_pricing' => false, 'subscriptions.second_offer' => true, 'subscriptions.default_plan' => 'yearly', 'subscriptions.second_offer_coupon.id' => 'wm_offer', 'subscriptions.tax_rates' => ['txr_1']],
];
$fixture = ['groups' => []];
foreach ($groups as $number => $config) {
    config($config);
    $scenarios = [];
    for ($index = 0; $index < ($number === 3 ? 30 : 130); $index++) {
        DB::beginTransaction();
        Cache::flush();
        fake()->unique(true);
        // Half of them never paid, whom the second offer is about: some first had data after the
        // paywall, which makes them eligible. Some of the others are on a running pause.
        $paid = $maybe(50);
        $eligible = ! $paid && $maybe(22);
        $onAPause = $paid && $maybe(20);
        $paywallSeenAt = $eligible || $maybe(65) ? $ago([1, 30, 100]) : null;
        $user = User::factory()->create([
            'name' => $maybe(95) ? 'Ana & Bea' : '0',
            'email' => $maybe(4) ? 'demo@example.com' : "someone+{$number}.{$index}@example.com",
            'onboarded_at' => $eligible || $maybe(65) ? $ago([1, 2, 3, 30, 200]) : null,
            'locale' => 'en',
            'format_locale' => 'en-US',
            'paywall_seen_at' => $paywallSeenAt,
            'second_offer_shown_at' => ! $eligible && $maybe($paid ? 20 : 80) ? $ago([1, 100, 166, 168, 300]) : null,
            'price_arm' => $pick([null, 'latam', 'latam', 'high']),
            'stripe_id' => $maybe(50) ? "cus_{$number}_{$index}" : null,
        ]);
        foreach ($paid ? range(1, $pick([1, 1, 2])) : [] as $count) {
            $status = $onAPause ? 'active' : $pick(['active', 'active', 'active', 'trialing', 'past_due', 'unpaid', 'incomplete', 'canceled', 'canceled', 'canceled']);
            $paused = $onAPause || $maybe(45);
            $startsAt = $onAPause ? $ago([5]) : $pick([$ago([5, 200]), now()->addDays(5)]);
            DB::table('subscriptions')->insert([
                'user_id' => $user->id,
                'type' => $maybe(93) ? 'default' : 'side',
                'stripe_id' => ($maybe(7) ? 'sub_demo_' : 'sub_')."{$number}_{$index}_{$count}",
                'stripe_status' => $status,
                'stripe_price' => $pick(['price_whisper_pro_monthly_high', 'price_whisper_pro_yearly_high', 'price_whisper_pro_monthly', 'price_whisper_pro_yearly', 'price_whisper_pro_latam_monthly', 'price_whisper_pro_latam_monthly', 'price_whisper_pro_latam_yearly', 'price_unknown', null]),
                'quantity' => 1,
                'ends_at' => $status === 'canceled' ? ($maybe(80) ? $ago([1, 500]) : now()->addDays(3)) : ($maybe(10) ? now()->addDays(3) : null),
                'pause_starts_at' => $paused ? $startsAt : null,
                'pause_resumes_at' => $paused && $maybe(80) ? $startsAt->copy()->addDays($pick([1, 30])) : null,
                'created_at' => Carbon::parse('2026-10-01 08:00:00')->addMinutes($count),
                'updated_at' => '2026-11-01 08:00:00',
            ]);
        }
        foreach ($maybe(45) ? range(1, $pick([1, 2])) : [] as $count) {
            AiConsent::factory()->for($user)->create([
                'version' => $maybe(75) ? config('ai_suggestions.consent_version') : 'old',
                'accepted_at' => $ago([10, 100]),
                'revoked_at' => $maybe(30) ? $ago([1, 5]) : null,
            ]);
        }
        $connections = collect();
        foreach ($maybe($paid ? 60 : 20) ? range(1, mt_rand(1, 3)) : [] as $count) {
            $factory = BankingConnection::factory()->for($user);
            $connections->push(($maybe(65) ? $factory : $factory->wise())->create([
                'aspsp_name' => $pick(['BBVA', 'bbva', 'Revolut', 'N26']),
                // Without a session there is nothing to revoke at the provider, whose calls the
                // cross-check of the connections page covers.
                'session_id' => null,
                'api_token' => null,
                'api_secret' => null,
                'status' => $pick([BankingConnectionStatus::Active, BankingConnectionStatus::Expired, BankingConnectionStatus::Error]),
                'valid_until' => $pick([now()->addDays(40), now()->subDay()]),
                'deleted_at' => $maybe(15) ? now()->subDay() : null,
            ]));
        }
        $accounts = collect();
        foreach (range(1, mt_rand(1, 4)) as $count) {
            $accounts->push(Account::factory()->for($user)->create([
                'currency_code' => 'EUR',
                'banking_connection_id' => $connections->isNotEmpty() && $maybe(50) ? $connections->random()->id : null,
                'archived_at' => $maybe(20) ? now()->subDay() : null,
                'deleted_at' => $maybe(10) ? now()->subDay() : null,
            ]));
        }
        $category = Category::factory()->for($user)->create();
        if ($maybe(40)) {
            AutomationRule::factory()->for($user)->create(['deleted_at' => $maybe(20) ? now() : null]);
        }
        $estimate = Label::factory()->for($user)->estimate()->create(['deleted_at' => $maybe(20) ? now() : null]);
        $transactions = collect();
        foreach ($eligible || $maybe(75) ? range(1, mt_rand(1, 6)) : [] as $count) {
            $at = ($paywallSeenAt ?? now())->copy()->addMinutes($eligible || $maybe(75) ? mt_rand(0, 40) : -mt_rand(0, 4000));
            $transaction = Transaction::factory()->for($user)->for($accounts->random())->create([
                'category_id' => $maybe(50) ? $category->id : null,
                'transaction_date' => Carbon::parse('2026-11-01')->addDays(mt_rand(0, 25)),
                'created_at' => $at->addSeconds($count),
                'deleted_at' => $maybe(10) ? now() : null,
            ]);
            if ($maybe(20)) {
                $transaction->labels()->attach($estimate);
            }
            $transactions->push($transaction);
        }
        $lead = $maybe(45) ? UserLead::factory()->create([
            'email' => $user->email,
            'promo_code_monthly' => $pick(['MONTHLY5', null, '', '0']),
            'promo_code_yearly' => $pick(['YEARLY5', 'YEARLY5', null]),
        ]) : null;

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'owner_id', [$user->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('ai_consents', 'user_id', [$user->id]),
            $insert('banking_connections', 'user_id', [$user->id]),
            $insert('banks', 'id', $accounts->pluck('bank_id')->filter()->unique()->values()->all()),
            $insert('accounts', 'user_id', [$user->id]),
            $insert('categories', 'user_id', [$user->id]),
            $insert('automation_rules', 'user_id', [$user->id]),
            $insert('labels', 'user_id', [$user->id]),
            $insert('transactions', 'user_id', [$user->id]),
            $insert('label_transaction', 'transaction_id', $transactions->pluck('id')->all()),
            $lead === null ? null : $insert('user_leads', 'id', [$lead->id]),
        ]));

        $steps = [];
        foreach (range(1, mt_rand(3, 6)) as $count) {
            [$method, $uri, $body] = $pick([
                ['GET', '/subscribe', null], ['GET', '/subscribe?'.$pick(['source=custom_dashboard', 'source=custom_dashboard', 'source[]=custom_dashboard', 'source=', 'source='.$pick($sources), 'source=bogus']), null],
                ['GET', '/subscribe/free-plan', null], ['GET', '/subscribe/free-plan', null],
                ...array_fill(0, 5, ['GET', '/subscribe/checkout?'.$query(), null]),
                ...array_fill(0, 2, ['GET', '/subscribe/checkout?source=second_offer&plan='.$pick(['monthly', 'yearly']), null]),
                ['GET', '/subscribe/success', null], ['GET', '/subscribe/success', null],
                ['GET', '/subscribe/cancel', null], ['GET', '/subscribe/cancel', null],
                ['POST', '/subscribe/free-plan', null],
                ['POST', '/subscribe/free-plan/survey', array_filter([
                    'reason' => $maybe(90) ? $pick([...array_column(FreePlanSurveyReason::cases(), 'value'), 'other', 'other', 'other', 'too_shiny', 7]) : null,
                    'details' => $maybe(70) ? $pick(['  Only cash  ', '   ', str_repeat('ñ', 1000), str_repeat('ñ', 1001), 12, '']) : null,
                ], fn (mixed $value): bool => $value !== null)],
                ['POST', '/subscribe/second-offer/shown', null], ...array_fill(0, $eligible ? 6 : 1, ['GET', '/subscribe/second-offer/backlog', null]),
                ['GET', '/settings/appearance', null], ['GET', '/settings/appearance', null],
            ]);
            $return = $maybe(str_contains($uri, 'success') || str_contains($uri, 'cancel') ? 70 : 30)
                ? $pick([['step' => 'create-account', 'connect' => 'bank'], ['step' => 'ai-suggestions']])
                : null;
            $stripe->sent = [];
            $response = $call($user->id, $method, $uri, $body, $return);
            $steps[] = [
                'method' => $method,
                'uri' => $uri,
                'body' => $body === null ? null : (object) $body,
                'return' => $return,
                'response' => $response,
                'sent' => $stripe->sent,
                'effects' => $effects($user->id),
            ];
        }
        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }
    $fixture['groups'][] = ['scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
