<?php

/*
 * What PHP makes of the in-app cancel flow and of "Resume now", for `cancellation_parity.rs`: random
 * users (on any plan, tier and status, on trial, cancelled, paused now or later, with the discount or
 * the trial extension already had, seeded, the demo account, without a subscription) say why they
 * leave, with any reason and any input, and take any step on their answer, on one that has ended, on
 * someone else's or on none, with Stripe answering anything it may: discounts, pauses set there,
 * unknown period ends, cards refused or waiting on their bank, refusals and outages.
 *
 * What a refused input says is recorded as the fields it is about: the framework's own messages are
 * English in Rust, whatever the language.
 *
 * Recorded per step: the response (status, JSON, where it redirects), what the session is left holding,
 * every request sent to Stripe with the answer it got, and the rows afterwards. `{answer}` in a URI is
 * the id of the user's latest answer. No provider is reached: a stand-in replaces the SDK's HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/cancellation-by-php.php \
 *         > rust/tests/fixtures/cancellation-by-php.json
 */

use App\Enums\CancellationReason;
use App\Http\Middleware\HandleInertiaRequests;
use App\Models\CancellationSurveyResponse;
use App\Models\User;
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

mt_srand(20261224);
Queue::fake();
Http::preventStrayRequests();
config([
    'app.debug' => false,
    'app.demo.email' => 'demo@example.com',
    'cache.default' => 'array',
    'session.driver' => 'array',
    'cashier.key' => 'pk_test_cross_check',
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
$prices = [
    ...array_fill(0, 4, 'price_whisper_pro_monthly_high'), ...array_fill(0, 3, 'price_whisper_pro_latam_monthly'), ...array_fill(0, 2, 'price_whisper_pro_monthly'),
    ...array_fill(0, 2, 'price_whisper_pro_yearly_high'), 'price_whisper_pro_latam_yearly', 'price_whisper_pro_yearly', 'price_unknown',
];
/** The subscription as Stripe has it in this scenario, the same however often it is read. */
$inStripe = [];
$stripe->answer = function (string $request, array $params) use ($pick, $maybe, &$inStripe, &$counter): array {
    $counter++;
    $ok = fn (array $json): array => ['status' => 200, 'json' => $json];
    $error = fn (int $status, string $code): array => ['status' => $status, 'json' => ['error' => ['type' => match (true) {
        $status === 402 => 'card_error',
        $status < 500 => 'invalid_request_error',
        default => 'api_error',
    }, 'code' => $code, 'message' => "Refused: {$code}"]]];
    if ($maybe(4)) {
        return $maybe(50) ? $error(500, 'api_down') : $error($pick([401, 403, 429]), 'refused');
    }
    $id = basename($request);

    return match (true) {
        $request === 'get /v1/prices' => $ok(['object' => 'list', 'data' => $maybe(3) ? [] : array_values(array_map(
            fn (string $key): array => ['id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key],
            array_filter($params, fn (string $name): bool => str_starts_with($name, 'lookup_keys'), ARRAY_FILTER_USE_KEY),
        ))]),
        str_starts_with($request, 'delete /v1/subscriptions/') => $maybe(12)
            ? $error($pick([400, 404]), 'resource_missing')
            : $ok(['id' => $id, 'object' => 'subscription', 'status' => 'canceled']),
        str_starts_with($request, 'post /v1/subscriptions/') => $maybe(12) ? $error($pick([400, 402, 402, 404]), $pick(['resource_missing', 'card_declined'])) : $ok([
            'id' => $id, 'object' => 'subscription',
            'status' => isset($params['items[0][price]']) ? $pick(['active', 'active', 'trialing', 'past_due', 'past_due', 'incomplete']) : $pick(['active', 'active', 'trialing', 'past_due']),
            'items' => ['object' => 'list', 'data' => [[
                'id' => "si_{$counter}", 'object' => 'subscription_item', 'quantity' => 1,
                'price' => ['id' => $params['items[0][price]'] ?? 'price_1', 'object' => 'price', 'product' => 'prod_pro', 'recurring' => ['usage_type' => 'licensed']],
            ]]],
        ]),
        str_starts_with($request, 'get /v1/subscriptions/') && isset($params['expand[0]']) => $ok([
            'id' => $id, 'object' => 'subscription', 'status' => 'past_due',
            'latest_invoice' => ['id' => 'in_1', 'object' => 'invoice', 'payments' => ['object' => 'list', 'data' => $maybe(5) ? [] : [
                ['id' => 'inpay_1', 'object' => 'invoice_payment', 'payment' => ['type' => 'payment_intent', 'payment_intent' => "pi_{$counter}"]],
            ]]],
        ]),
        str_starts_with($request, 'get /v1/subscriptions/') => $ok(['id' => $id, ...$inStripe]),
        str_starts_with($request, 'get /v1/subscription_items/') => $ok([
            'id' => $id, 'object' => 'subscription_item', ...($maybe(94) ? ['current_period_end' => now()->addDays(mt_rand(1, 40))->getTimestamp()] : []),
        ]),
        str_ends_with($request, '/confirm') => $maybe(30) ? $error(402, 'card_declined') : $ok([
            'id' => basename(dirname($request)), 'object' => 'payment_intent', 'status' => $pick(['succeeded', 'requires_action', 'requires_payment_method', 'processing']),
        ]),
        str_starts_with($request, 'get /v1/payment_intents/') => $ok([
            'id' => $id, 'object' => 'payment_intent', 'status' => $pick(['requires_action', 'requires_action', 'requires_payment_method', 'requires_confirmation', 'succeeded', 'processing']),
        ]),
        default => throw new LogicException("Nothing answers {$request}"),
    };
};

$kernel = app(Kernel::class);

/** One call through the HTTP kernel, as the user: what comes of it. */
$call = function (string $userId, string $uri, array $input, string $as) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser(User::query()->findOrFail($userId));
    app('auth')->shouldUse('web');
    app()->forgetScopedInstances();
    // Each request makes its own controller, whose offers keep what Stripe said.
    foreach (app('router')->getRoutes() as $route) {
        $route->flushController();
    }
    $store = app('session')->driver();
    $store->setId($id = Str::random(40));
    $store->start();
    $store->flush();
    $store->save();
    $cookie = config('session.cookie');
    $request = Request::create($uri, 'POST', [], [$cookie => app('encrypter')->encrypt(CookieValuePrefix::create($cookie, app('encrypter')->getKey()).$id, false)], [], [
        'HTTP_ACCEPT' => $as === 'json' ? 'application/json' : 'text/html',
        'CONTENT_TYPE' => 'application/json',
        'HTTP_SEC_FETCH_SITE' => 'same-origin',
        'HTTP_REFERER' => 'http://localhost/settings/billing',
        ...($as === 'inertia' ? ['HTTP_X_INERTIA' => 'true', 'HTTP_X_INERTIA_VERSION' => (string) app(HandleInertiaRequests::class)->version(Request::create('/'))] : []),
    ], json_encode((object) $input, JSON_THROW_ON_ERROR));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $seen = ['status' => $response->getStatusCode()];
    if ($response->headers->has('Location')) {
        $seen['location'] = $response->headers->get('Location');
        $seen['success'] = $request->session()->get('success');
        $errors = $request->session()->get('errors')?->getMessages();
        $seen['errors'] = isset($errors['months']) ? array_keys($errors) : $errors;
    } elseif ($response->headers->has('X-Inertia-Location')) {
        $seen['leaves_for'] = $response->headers->get('X-Inertia-Location');
    } elseif ($as === 'json') {
        $seen['json'] = json_decode((string) $response->getContent(), true, flags: JSON_THROW_ON_ERROR);
        if ($seen['status'] === 422) {
            $seen['json'] = array_keys($seen['json']['errors']);
        }
        if (isset($seen['json']['id'])) {
            $seen['json']['id'] = '{answer}';
        }
    }

    return $seen;
};

/** The rows the steps write, as the replay reads them. */
$effects = fn (string $userId): array => [
    'user' => (array) DB::table('users')->where('id', $userId)->first(['retention_coupon_redeemed_at', 'trial_extended_at']),
    'subscriptions' => DB::table('subscriptions')->where('user_id', $userId)->orderBy('id')
        ->get(['id', 'stripe_id', 'stripe_status', 'stripe_price', 'quantity', 'trial_ends_at', 'ends_at', 'pause_starts_at', 'pause_resumes_at'])->map(fn ($row) => (array) $row)->all(),
    'items' => DB::table('subscription_items')->whereIn('subscription_id', DB::table('subscriptions')->where('user_id', $userId)->select('id'))->orderBy('stripe_id')
        ->get(['subscription_id', 'stripe_id', 'stripe_product', 'stripe_price', 'quantity'])->map(fn ($row) => (array) $row)->all(),
    'answers' => DB::table('cancellation_survey_responses')->orderByRaw('details, reason, offer_shown, offer_accepted, outcome, stripe_subscription_id')
        ->get(['stripe_subscription_id', 'reason', 'details', 'offer_shown', 'offer_accepted', 'outcome', 'on_trial'])->map(fn ($row) => (array) $row)->all(),
];

$around = fn (array $days): Carbon => now()->addDays($pick($days))->addMinutes(mt_rand(-700, 700));
$reasons = array_column(CancellationReason::cases(), 'value');
$likely = ['too_expensive', 'too_expensive', 'not_using_enough', 'not_using_enough', 'not_using_enough'];
$steps = ['retention-coupon', 'switch-to-yearly', 'pause', 'extend-trial', 'cancel'];

$groups = [
    ['config' => ['subscriptions.enabled' => true, 'subscriptions.retention_coupon.id' => 'wm_retention_30_3m'], 'scenarios' => 420],
    ['config' => ['subscriptions.enabled' => true, 'subscriptions.retention_coupon.id' => ' '], 'scenarios' => 60],
    ['config' => ['subscriptions.enabled' => false, 'subscriptions.retention_coupon.id' => 'wm_retention_30_3m'], 'scenarios' => 15],
];
$fixture = ['groups' => []];
foreach ($groups as $number => $group) {
    config($group['config']);
    $scenarios = [];
    for ($index = 0; $index < $group['scenarios']; $index++) {
        // Months of every length ahead, where "three months from now" and the renewals disagree.
        Carbon::setTestNow($now = $pick(['2026-12-01 10:00:00', '2026-11-30 23:30:00', '2027-01-31 09:15:00', '2028-02-29 12:00:00', '2026-08-31 00:10:00']));
        DB::beginTransaction();
        Cache::flush();
        fake()->unique(true);
        $user = User::factory()->create([
            'email' => $maybe(3) ? 'demo@example.com' : "someone+{$number}.{$index}@example.com",
            'onboarded_at' => now()->subDays(30),
            'locale' => $pick(['en', 'en', 'es', 'fr']),
            'timezone' => $pick([null, 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland']),
            'price_arm' => $pick([null, 'latam', 'high']),
            'stripe_id' => 'cus_mine',
            'retention_coupon_redeemed_at' => $maybe(10) ? now()->subDays(100) : null,
            'trial_extended_at' => $maybe(10) ? now()->subDays(3) : null,
        ]);
        $stripeId = ($maybe(4) ? $pick(['sub_demo_', 'sub_press_', 'sub_e2e_']) : 'sub_')."{$number}_{$index}";
        $trialEndsAt = null;
        if ($maybe(96)) {
            [$status, $trialEndsAt, $endsAt] = $pick([
                ...array_fill(0, 5, ['active', null, null]), ['active', $around([-5]), null],
                ...array_fill(0, 4, ['trialing', $around([1, 6, 12]), null]),
                ['active', null, $around([3])], ['trialing', $trial = $around([4]), $trial], ['past_due', null, null], ['canceled', null, $around([-3])],
            ]);
            $startsAt = $around([-5, -5, 5, -60]);
            $paused = $maybe(22);
            $subscriptionId = DB::table('subscriptions')->insertGetId([
                'user_id' => $user->id,
                'type' => $maybe(97) ? 'default' : 'side',
                'stripe_id' => $stripeId,
                'stripe_status' => $status,
                'stripe_price' => $price = $pick($prices),
                'quantity' => 1,
                'trial_ends_at' => $trialEndsAt,
                'ends_at' => $endsAt,
                'pause_starts_at' => $paused ? $startsAt : null,
                'pause_resumes_at' => $paused && $maybe(85) ? $startsAt->copy()->addDays(31) : null,
                'created_at' => '2026-07-01 08:00:00',
                'updated_at' => '2026-07-01 08:00:00',
            ]);
            foreach (range(1, $pick([1, 1, 1, 2])) as $item) {
                DB::table('subscription_items')->insert([
                    'subscription_id' => $subscriptionId, 'stripe_id' => "si_old_{$item}", 'stripe_product' => 'prod_old',
                    'stripe_price' => $price, 'quantity' => 1, 'created_at' => '2026-07-01 08:00:00', 'updated_at' => '2026-07-01 08:00:00',
                ]);
            }
        }
        $stranger = User::factory()->create(['email' => "stranger+{$number}.{$index}@example.com"]);
        $theirs = CancellationSurveyResponse::factory()->for($stranger)->create(['stripe_subscription_id' => $stripeId, 'reason' => 'other', 'details' => 'Theirs']);
        // An answer from before: about this subscription, a former one, or one that has ended.
        $earlier = CancellationSurveyResponse::factory()->for($user)->create([
            'stripe_subscription_id' => $maybe(85) ? $stripeId : 'sub_former', 'reason' => $pick($reasons), 'details' => null, 'on_trial' => false,
            ...($maybe(12) ? ['outcome' => 'saved', 'offer_accepted' => 'support'] : []),
        ]);
        $end = $pick([now()->addDays(mt_rand(1, 45)), now()->addDays(mt_rand(1, 45)), now()->addDays(mt_rand(60, 100)), now()->addDays(300), now()->subDay()]);
        $inStripe = [
            'object' => 'subscription', 'status' => 'active',
            'billing_cycle_anchor' => $maybe(92) ? $end->copy()->subMonths(3)->addDays($pick([0, 0, 2]))->getTimestamp() : null,
            'pause_collection' => $maybe(8) ? ['behavior' => 'void', 'resumes_at' => null] : null,
            'discounts' => $maybe(10) ? ['di_1'] : [],
            'items' => ['object' => 'list', 'data' => [[
                'id' => 'si_stripe', 'object' => 'subscription_item', 'quantity' => 1,
                'price' => ['id' => 'price_1', 'object' => 'price', 'product' => 'prod_pro', 'recurring' => ['usage_type' => 'licensed']],
                ...($maybe(94) ? ['current_period_end' => $end->getTimestamp()] : []),
            ]]],
        ];

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id, $stranger->id]),
            $insert('spaces', 'owner_id', [$user->id, $stranger->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('subscription_items', 'subscription_id', DB::table('subscriptions')->where('user_id', $user->id)->pluck('id')->all()),
            $insert('cancellation_survey_responses', 'user_id', [$user->id, $stranger->id]),
        ]));

        $taken = [];
        $latest = null;
        foreach (range(1, mt_rand(2, 6)) as $count) {
            $input = [];
            if ($count === 1 && $maybe(70) || $maybe(25)) {
                [$uri, $as] = ['/settings/billing/cancellation', 'json'];
                $input = $maybe(90) ? ['reason' => $maybe(60) ? $pick($likely) : $pick($reasons)] : $pick([[], ['reason' => 'nonsense'], ['reason' => ''], ['reason' => ['too_expensive']], ['reason' => 3]]);
                $input += $pick([[], [], ['details' => "  Too many tabs, ñ € \n "], ['details' => '   '], ['details' => null], ['details' => str_repeat('ñ', 1000)], ['details' => str_repeat('a', 1001)], ['details' => 7], ['details' => 'My own words']]);
            } elseif ($maybe(18)) {
                [$uri, $as] = ['/settings/billing/pause/resume', $pick(['html', 'inertia'])];
            } else {
                $answer = $latest !== null && $maybe(90) ? '{answer}' : $pick([...array_fill(0, 12, $earlier->id), $theirs->id, (string) Str::uuid()]);
                $step = $pick([...$steps, ...($trialEndsAt?->isFuture() ? ['extend-trial', 'extend-trial'] : ['pause', 'pause', 'pause'])]);
                [$uri, $as] = ["/settings/billing/cancellation/{$answer}/{$step}", $pick(['html', 'inertia'])];
                if ($step === 'pause') {
                    $input = $maybe(85) ? ['months' => $pick([1, 2, 3, '2'])] : $pick([[], ['months' => 0], ['months' => 4], ['months' => 'one'], ['months' => null], ['months' => 1.5], ['months' => [1]]]);
                }
            }
            $stripe->sent = [];
            $known = DB::table('cancellation_survey_responses')->pluck('id');
            $response = $call($user->id, str_replace('{answer}', (string) $latest, $uri), $input, $as);
            $latest = DB::table('cancellation_survey_responses')->whereNotIn('id', $known)->value('id') ?? $latest;
            $taken[] = ['uri' => $uri, 'as' => $as, 'input' => (object) $input, 'response' => $response, 'sent' => $stripe->sent, 'effects' => $effects($user->id)];
        }
        $scenarios[] = ['now' => str_replace(' ', 'T', $now).'Z', 'user' => $user->id, 'sql' => $sql, 'steps' => $taken];
        DB::rollBack();
    }
    $fixture['groups'][] = ['scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
