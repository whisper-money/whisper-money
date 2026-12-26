<?php

/*
 * What PHP makes of a trial about to end, for `trial_parity.rs`: random users (on trial for any number
 * of days, cancelled during it, paused, paying, seeded, the demo account, already extended, still
 * onboarding, in any timezone) open the app over several days, with the banner every page shares, close
 * it with the key it has, an older one or none, and open and take the two more weeks the email to someone
 * who cancelled offers, with Stripe answering anything it may, refusals and outages included.
 *
 * What a refused input says is recorded as the fields it is about: what it says is compared, in every
 * language, in `validation_messages_parity.rs`.
 *
 * Recorded per step: when it was taken, the response (status, where it redirects, the page and its own
 * props), what the session is left holding, every request sent to Stripe with the answer it got, and the
 * rows afterwards. No provider is reached: a stand-in replaces the SDK's HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/trial-by-php.php \
 *         > rust/tests/fixtures/trial-by-php.json
 */

use App\Http\Middleware\HandleInertiaRequests;
use App\Models\Account;
use App\Models\Category;
use App\Models\Transaction;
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

mt_srand(20261225);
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
/** The subscription as Stripe has it in this scenario, the same however often it is read. */
$inStripe = [];
$stripe->answer = function (string $request, array $params) use ($pick, $maybe, &$inStripe): array {
    $ok = fn (array $json): array => ['status' => 200, 'json' => $json];
    $error = fn (int $status, string $code): array => ['status' => $status, 'json' => ['error' => [
        'type' => $status < 500 ? 'invalid_request_error' : 'api_error', 'code' => $code, 'message' => "Refused: {$code}",
    ]]];
    if ($maybe(5)) {
        return $maybe(50) ? $error(500, 'api_down') : $error($pick([401, 402, 403, 429]), 'refused');
    }
    $id = basename($request);

    return match (true) {
        $request === 'get /v1/prices' => $ok(['object' => 'list', 'data' => $maybe(3) ? [] : array_values(array_map(
            fn (string $key): array => ['id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key],
            array_filter($params, fn (string $name): bool => str_starts_with($name, 'lookup_keys'), ARRAY_FILTER_USE_KEY),
        ))]),
        $request === 'post /v1/invoices/create_preview' => $maybe(8) ? $error($pick([400, 404]), 'invoice_upcoming_none') : $ok([
            'id' => 'upcoming_in_1', 'object' => 'invoice', 'customer' => $maybe(96) ? 'cus_mine' : 'cus_other', 'currency' => $pick(['eur', 'eur', 'usd']),
            ...($maybe(96) ? ['amount_due' => $pick([0, 1, 599, 899, 3599])] : []),
        ]),
        str_starts_with($request, 'post /v1/subscriptions/') => $maybe(12) ? $error($pick([400, 402, 404]), 'resource_missing') : $ok([
            'id' => $id, 'object' => 'subscription', 'status' => $pick(['trialing', 'trialing', 'trialing', 'active']), 'items' => ['object' => 'list', 'data' => []],
        ]),
        str_starts_with($request, 'get /v1/subscriptions/') => $ok(['id' => $id, ...$inStripe]),
        default => throw new LogicException("Nothing answers {$request}"),
    };
};

$kernel = app(Kernel::class);
/** What the extension page is about, and the banner every page shares. */
$ownProps = ['extension', 'canKeepPlan', 'planIsOn', 'trialEndingBanner'];

/** One call through the HTTP kernel, as the user: what comes of it. */
$call = function (string $userId, string $method, string $uri, array $input, string $as) use ($kernel, $ownProps): array {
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
    $request = Request::create($uri, $method, [], [$cookie => app('encrypter')->encrypt(CookieValuePrefix::create($cookie, app('encrypter')->getKey()).$id, false)], [], [
        'HTTP_ACCEPT' => $as === 'json' ? 'application/json' : 'text/html',
        'HTTP_SEC_FETCH_SITE' => 'same-origin',
        'HTTP_REFERER' => 'http://localhost/settings/appearance',
        ...($method === 'POST' ? ['CONTENT_TYPE' => 'application/json'] : []),
        ...($as === 'inertia' ? ['HTTP_X_INERTIA' => 'true', 'HTTP_X_INERTIA_VERSION' => (string) app(HandleInertiaRequests::class)->version(Request::create('/'))] : []),
    ], $method === 'POST' ? json_encode((object) $input, JSON_THROW_ON_ERROR) : null);
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $seen = ['status' => $response->getStatusCode()];
    if ($response->headers->has('Location')) {
        $seen['location'] = $response->headers->get('Location');
        $seen['success'] = $request->session()->get('success');
        $errors = $request->session()->get('errors')?->getMessages();
        $seen['errors'] = isset($errors['dismissal_key']) ? array_keys($errors) : $errors;
    } elseif ($response->headers->has('X-Inertia')) {
        $page = json_decode((string) $response->getContent(), true, flags: JSON_THROW_ON_ERROR);
        $seen['page'] = ['component' => $page['component'], 'props' => array_intersect_key($page['props'], array_flip($ownProps))];
    } elseif ($seen['status'] === 422) {
        $seen['errors'] = array_keys(json_decode((string) $response->getContent(), true)['errors']);
    }

    return $seen;
};

/** The rows the steps write, as the replay reads them. */
$effects = fn (string $userId): array => [
    'user' => (array) DB::table('users')->where('id', $userId)->first(['trial_banner_dismissed_for', 'trial_extended_at']),
    'subscriptions' => DB::table('subscriptions')->where('user_id', $userId)->orderBy('id')
        ->get(['id', 'stripe_status', 'trial_ends_at', 'ends_at'])->map(fn ($row) => (array) $row)->all(),
];

$prices = [
    ...array_fill(0, 4, 'price_whisper_pro_monthly_high'), ...array_fill(0, 3, 'price_whisper_pro_yearly_high'),
    'price_whisper_pro_latam_monthly', 'price_whisper_pro_latam_yearly', 'price_whisper_pro_monthly', 'price_unknown', null,
];
$fixture = ['groups' => []];
foreach ([true, false] as $number => $enabled) {
    config(['subscriptions.enabled' => $enabled]);
    $scenarios = [];
    for ($index = 0; $index < [320, 20][$number]; $index++) {
        // Midnights and clock changes (Madrid, 25 October and 28 March; Los Angeles, 1 November) nearby.
        Carbon::setTestNow($pick(['2026-12-01 10:00:00', '2026-10-22 22:30:00', '2026-10-30 07:15:00', '2027-03-25 23:10:00', '2027-02-26 12:00:00']));
        DB::beginTransaction();
        Cache::flush();
        fake()->unique(true);
        $user = User::factory()->create([
            'email' => $maybe(3) ? 'demo@example.com' : "someone+{$number}.{$index}@example.com",
            'onboarded_at' => $maybe(95) ? now()->subDays(30) : null,
            'locale' => $pick(['en', 'en', 'es', 'fr']),
            'timezone' => $pick([null, 'Europe/Madrid', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland']),
            'stripe_id' => $maybe(96) ? 'cus_mine' : null,
            'trial_extended_at' => $maybe(12) ? now()->subDays(3) : null,
        ]);
        $cancelled = $maybe(45);
        if ($maybe(97)) {
            $trialEndsAt = $maybe(90) ? now()->addMinutes(mt_rand(30, 9 * 24 * 60)) : $pick([null, now()->subDays(2)]);
            $endsAt = $cancelled ? $pick([$trialEndsAt, $trialEndsAt, $trialEndsAt, now()->addDays(5), now()->subHour()]) : null;
            DB::table('subscriptions')->insert([
                'user_id' => $user->id,
                'type' => $maybe(98) ? 'default' : 'side',
                'stripe_id' => ($maybe(4) ? $pick(['sub_demo_', 'sub_press_', 'sub_e2e_']) : 'sub_')."{$number}_{$index}",
                'stripe_status' => $maybe(90) ? 'trialing' : $pick(['active', 'past_due', 'canceled']),
                'stripe_price' => $pick($prices),
                'quantity' => 1,
                'trial_ends_at' => $trialEndsAt,
                'ends_at' => $endsAt,
                'pause_starts_at' => $maybe(5) ? $pick([now()->addDays(3), now()->subDay()]) : null,
                'created_at' => $pick([now()->subDays(20), now()->subDays(8), now()->subDays(8), now()->subDays(2), now()->subHour()]),
                'updated_at' => now()->subHour(),
            ]);
        }
        $account = Account::factory()->for($user)->create();
        $category = Category::factory()->for($user)->create();
        foreach ($maybe(80) ? range(1, mt_rand(1, 7)) : [] as $count) {
            Transaction::factory()->for($user)->for($account)->create([
                'source' => $pick(['enablebanking', 'enablebanking', 'wise', 'imported', 'manually_created']),
                'category_id' => $maybe(55) ? $category->id : null,
                'transaction_date' => '2026-10-01',
                'created_at' => now()->subHours(mt_rand(1, 15 * 24)),
                'deleted_at' => $maybe(8) ? now()->subMinute() : null,
            ]);
        }
        $inStripe = [
            'object' => 'subscription', 'status' => 'trialing', 'items' => ['object' => 'list', 'data' => []],
            'pause_collection' => $maybe(8) ? ['behavior' => 'void', 'resumes_at' => null] : null,
            'discounts' => $maybe(10) ? ['di_1'] : [],
        ];

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'owner_id', [$user->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('banks', 'id', [$account->bank_id]),
            $insert('accounts', 'user_id', [$user->id]),
            $insert('categories', 'user_id', [$user->id]),
            $insert('transactions', 'user_id', [$user->id]),
        ]));

        $keys = [];
        $taken = [];
        foreach (range(1, mt_rand(3, 7)) as $count) {
            if ($maybe(35)) {
                // Within what the caches keep, past it, and on to another day.
                Carbon::setTestNow(now()->addMinutes($pick([4, 12, 35, 7 * 60, 24 * 60, 2 * 24 * 60])));
            }
            $input = [];
            [$method, $uri, $as] = $pick([
                ...array_fill(0, 4, ['GET', '/settings/appearance', 'inertia']),
                ['GET', '/settings/billing/extend-trial', 'inertia'],
                ...array_fill(0, 3, ['POST', '/trial-banner/dismiss', $pick(['html', 'inertia', 'json'])]),
                ...array_fill(0, $cancelled ? 4 : 1, ['POST', '/settings/billing/extend-trial', $pick(['html', 'inertia'])]),
            ]);
            if ($uri === '/trial-banner/dismiss') {
                $input = $maybe(80) && $keys !== []
                    ? ['dismissal_key' => $maybe(85) ? end($keys) : $keys[0]]
                    : $pick([[], ['dismissal_key' => ''], ['dismissal_key' => null], ['dismissal_key' => str_repeat('ñ', 20)], ['dismissal_key' => str_repeat('a', 21)], ['dismissal_key' => now()->addDays(3)->toDateString().':3']]);
            }
            $stripe->sent = [];
            $response = $call($user->id, $method, $uri, $input, $as);
            if (isset($response['page']['props']['trialEndingBanner'])) {
                $keys[] = $response['page']['props']['trialEndingBanner']['dismissalKey'];
            }
            $taken[] = ['now' => now()->format('Y-m-d\TH:i:s\Z'), 'method' => $method, 'uri' => $uri, 'as' => $as, 'input' => (object) $input, 'response' => $response, 'sent' => $stripe->sent, 'effects' => $effects($user->id)];
        }
        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $taken];
        DB::rollBack();
    }
    $fixture['groups'][] = ['scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
