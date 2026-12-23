<?php

/*
 * What PHP makes of the billing settings and of Cashier's payment page, for `billing_parity.rs`:
 * random users (on any plan and status, on trial, cancelled, paused, seeded, the demo account, with
 * failed invoices waiting on their bank or settled, never paid) open the billing page, the portal and
 * a page of the app, whose shared props carry the payment banner, take back a cancellation, cancel an
 * unpaid plan and move from latam to the standard price, with Stripe answering anything it may,
 * refusals and outages included. Anyone opens a payment's page, with every kind of way back.
 *
 * Recorded per step: the response (status, where it redirects, the page and its own props, what the
 * payment page hands its script), what the session is left holding, every request sent to Stripe with
 * the answer it got, and the rows afterwards. No provider is reached: a stand-in replaces the SDK's
 * HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/billing-by-php.php \
 *         > rust/tests/fixtures/billing-by-php.json
 */

use App\Http\Middleware\HandleInertiaRequests;
use App\Models\AiConsent;
use App\Models\FailedInvoice;
use App\Models\User;
use App\Services\Subscriptions\SubscribedPlan;
use App\Services\Subscriptions\TrialEndingBanner;
use App\Services\Subscriptions\TrialProgress;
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
    'app.name' => 'Whisper Money',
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
$counter = 0;
$standard = ['price_whisper_pro_monthly_high', 'price_whisper_pro_yearly_high'];
$prices = [...$standard, 'price_whisper_pro_monthly', 'price_whisper_pro_yearly', ...array_fill(0, 4, 'price_whisper_pro_latam_monthly'), ...array_fill(0, 4, 'price_whisper_pro_latam_yearly'), 'price_unknown'];
$items = function (array $prices) use (&$counter): array {
    return ['object' => 'list', 'data' => array_map(fn (string $price): array => [
        'id' => 'si_'.(++$counter), 'object' => 'subscription_item', 'quantity' => 1,
        'price' => ['id' => $price, 'object' => 'price', 'product' => 'prod_pro', 'recurring' => ['usage_type' => 'licensed']],
    ], $prices)];
};
$stripe->answer = function (string $request, array $params) use ($pick, $maybe, $prices, $standard, $items, &$counter): array {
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
        $request === 'get /v1/prices' => $ok(['object' => 'list', 'data' => $maybe(4) ? [] : array_values(array_map(
            fn (string $key): array => ['id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key],
            array_filter($params, fn (string $name): bool => str_starts_with($name, 'lookup_keys'), ARRAY_FILTER_USE_KEY),
        ))]),
        $request === 'post /v1/customers' => $ok(['id' => "cus_new_{$counter}", 'object' => 'customer']),
        $request === 'post /v1/billing_portal/sessions' => isset($params['flow_data[type]']) && $maybe(40)
            ? $error($pick([400, 404]), 'flow_disabled')
            : $ok(['id' => "bps_{$counter}", 'object' => 'billing_portal.session', 'url' => "https://billing.stripe.test/p/session/{$counter}"]),
        str_starts_with($request, 'delete /v1/subscriptions/') => $maybe(35)
            ? $error($pick([400, 404]), $pick(['resource_missing', 'resource_missing', 'subscription_locked']))
            : $ok(['id' => $id, 'object' => 'subscription', 'status' => 'canceled']),
        str_starts_with($request, 'post /v1/subscriptions/') => $maybe(6) ? $error($pick([400, 402, 404]), 'resource_missing') : $ok([
            'id' => $id, 'object' => 'subscription',
            'status' => $pick(['active', 'active', 'trialing', 'past_due', 'past_due', 'incomplete']),
            'items' => $items($maybe(90) ? [$params['items[0][price]'] ?? 'price_1'] : ['price_1', 'price_2']),
        ]),
        str_starts_with($request, 'get /v1/subscriptions/') && isset($params['expand[0]']) => $ok([
            'id' => $id, 'object' => 'subscription', 'status' => 'past_due',
            'latest_invoice' => ['id' => 'in_1', 'object' => 'invoice', 'payments' => ['object' => 'list', 'data' => $maybe(5) ? [] : [
                ...($maybe(20) ? [['id' => 'inpay_0', 'object' => 'invoice_payment', 'payment' => ['type' => 'payment_intent', 'payment_intent' => 'pi_old']]] : []),
                ['id' => 'inpay_1', 'object' => 'invoice_payment', 'payment' => ['type' => 'payment_intent', 'payment_intent' => "pi_{$counter}"]],
            ]]],
        ]),
        str_starts_with($request, 'get /v1/subscriptions/') => $ok([
            'id' => $id, 'object' => 'subscription', 'status' => $pick(['active', 'active', 'past_due', 'incomplete']),
            'items' => $items($maybe(80) ? [$pick($prices)] : ($maybe(50) ? [$pick($standard), 'price_extra'] : ['price_extra', $pick($prices)])),
        ]),
        str_ends_with($request, '/confirm') => $maybe(30) ? $error(402, 'card_declined') : $ok([
            'id' => basename(dirname($request)), 'object' => 'payment_intent', 'status' => $pick(['succeeded', 'requires_action', 'requires_payment_method', 'processing']),
        ]),
        str_starts_with($request, 'get /v1/payment_intents/') && ! isset($params['expand[0]']) => $ok([
            'id' => $id, 'object' => 'payment_intent', 'status' => $pick(['requires_action', 'requires_action', 'requires_payment_method', 'requires_confirmation', 'requires_confirmation', 'requires_confirmation', 'succeeded', 'processing']),
        ]),
        str_starts_with($request, 'get /v1/payment_intents/') => $maybe(8) ? $error($pick([400, 404]), 'resource_missing') : $ok([
            'id' => $id, 'object' => 'payment_intent',
            'amount' => $pick([0, 5, 899, 5394, 123456, 98765432]), 'currency' => 'eur',
            'status' => $pick(['requires_action', 'requires_payment_method', 'requires_confirmation', 'succeeded', 'processing', 'canceled']),
            'client_secret' => $maybe(90) ? "{$id}_secret_<'\"&\\`\${x}>" : null,
            'payment_method_types' => $pick([['card'], ['card', 'sepa_debit'], ['ideal', 'card'], ['link']]),
            'payment_method' => $maybe(70) ? ['id' => 'pm_1', 'object' => 'payment_method', 'type' => $pick(['card', 'sepa_debit', 'link'])] : null,
            'customer' => $pick([null, 'cus_unknown', 'cus_mine', 'cus_mine', 'cus_mine']),
        ]),
        default => throw new LogicException("Nothing answers {$request}"),
    };
};

// The trial's banner is ported apart (`trialEndingBanner` is null in Rust until then), and would ask
// Stripe for the trial's first invoice from every page here.
app()->bind(TrialEndingBanner::class, fn (): TrialEndingBanner => new class(app(SubscribedPlan::class), app(TrialProgress::class)) extends TrialEndingBanner
{
    public function for(User $user): ?array
    {
        return null;
    }
});

$kernel = app(Kernel::class);
/** What the billing page is about, and the payment banner every page shares. */
$ownProps = ['hasAiConsent', 'hasUnpaidSubscription', 'paymentConfirmationUrl', 'subscription', 'subscriptionPaymentIssue'];

/** What the payment page writes into its script, in order, and the page without it. */
$literals = '/(?<=Stripe\(|paymentIntent: |name: |email: |errorMessage: |\? \(|data\.return_url = )(null|\'(?:[^\'\\\\]|\\\\.)*\'|\{.*\})(?=\);|,|$| \|\||;| +\})/m';
$paymentPage = function (string $html) use ($literals): array {
    preg_match_all($literals, $html, $found);

    return [
        'script' => array_map(fn (string $literal): mixed => json_decode(
            $literal[0] === "'" ? '"'.substr($literal, 1, -1).'"' : $literal, flags: JSON_THROW_ON_ERROR,
        ), $found[1]),
        'html' => preg_replace($literals, '§', $html),
    ];
};

/** One call through the HTTP kernel, as the user: what comes of it. */
$call = function (string $userId, string $method, string $uri) use ($kernel, $ownProps, $paymentPage): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser(User::query()->findOrFail($userId));
    app('auth')->shouldUse('web');
    $store = app('session')->driver();
    $store->setId($id = Str::random(40));
    $store->start();
    $store->flush();
    $store->save();
    $cookie = config('session.cookie');
    $onItsOwn = str_starts_with($uri, '/stripe/');
    $request = Request::create($uri, $method, [], [$cookie => app('encrypter')->encrypt(CookieValuePrefix::create($cookie, app('encrypter')->getKey()).$id, false)], [], [
        'HTTP_ACCEPT' => 'text/html',
        'HTTP_SEC_FETCH_SITE' => 'same-origin',
        'HTTP_REFERER' => 'http://localhost/settings/billing',
        // A page as JSON, which needs no built assets.
        ...($method === 'GET' && ! $onItsOwn ? ['HTTP_X_INERTIA' => 'true', 'HTTP_X_INERTIA_VERSION' => (string) app(HandleInertiaRequests::class)->version(Request::create('/'))] : []),
    ]);
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $content = (string) $response->getContent();
    $status = $response->getStatusCode();
    $seen = ['status' => $status];
    if ($response->isRedirect()) {
        $seen['location'] = $response->headers->get('Location');
        $seen['success'] = $request->session()->get('success');
        $seen['errors'] = $request->session()->get('errors')?->getMessages();
    } elseif ($onItsOwn && $status === 200) {
        $seen['payment'] = $paymentPage($content);
    } elseif ($response->headers->has('X-Inertia')) {
        $page = json_decode($content, true);
        $seen['page'] = [
            'component' => $page['component'],
            'props' => array_intersect_key($page['props'], array_flip($ownProps)),
        ];
    }

    return $seen;
};

/** The rows the steps write, as the replay reads them. */
$effects = fn (string $userId): array => [
    'stripe_id' => DB::table('users')->where('id', $userId)->value('stripe_id'),
    'subscriptions' => DB::table('subscriptions')->where('user_id', $userId)->orderBy('id')
        ->get(['id', 'stripe_id', 'stripe_status', 'stripe_price', 'quantity', 'trial_ends_at', 'ends_at'])->map(fn ($row) => (array) $row)->all(),
    'items' => DB::table('subscription_items')->whereIn('subscription_id', DB::table('subscriptions')->where('user_id', $userId)->select('id'))->orderBy('stripe_id')
        ->get(['subscription_id', 'stripe_id', 'stripe_product', 'stripe_price', 'quantity'])->map(fn ($row) => (array) $row)->all(),
];

$around = fn (array $days): Carbon => now()->addDays($pick($days))->addMinutes(mt_rand(1, 50));
$waysBack = ['/settings/billing', 'settings/billing/', '/', '', null, '/a b?x=1&y=<"\'>#top', 'http://localhost/settings/billing?utm_source=mail', 'https://localhost:8443/x', 'https://evil.example/steal', '//evil.example/steal', 'http://localhost.evil.example/', 'javascript:alert(1)', 'JAVASCRIPT:alert(1)', 'ftp://localhost/x'];

$groups = [
    ['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => true],
    ['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => false],
    ['subscriptions.enabled' => false, 'subscriptions.latam_pricing' => false],
];
$fixture = ['groups' => []];
foreach ($groups as $number => $config) {
    config($config);
    $scenarios = [];
    for ($index = 0; $index < [260, 120, 30][$number]; $index++) {
        DB::beginTransaction();
        Cache::flush();
        fake()->unique(true);
        // Many of them can move to the standard price, which takes everything being in place.
        $onLatam = $maybe(45);
        $user = User::factory()->create([
            'name' => $pick(['Ana', '0', "Ana \"O'Hara\" </script> & \\ `\${x}` ñ\u{2028}"]),
            'email' => $maybe(4) ? 'demo@example.com' : "someone+{$number}.{$index}@example.com",
            'onboarded_at' => $around([-30]),
            'locale' => 'en',
            'format_locale' => 'en-US',
            'price_arm' => $pick([null, 'latam', 'latam', 'high']),
            'stripe_id' => $onLatam || $maybe(80) ? 'cus_mine' : null,
        ]);
        $stripeIds = [];
        foreach ($onLatam || $maybe(92) ? range(1, $pick([1, 1, 1, 2])) : [] as $count) {
            [$status, $trialEndsAt, $endsAt] = $onLatam ? $pick([['active', null, null], ['trialing', $around([1, 6]), null]]) : $pick([
                ['active', null, null], ['active', null, null], ['active', null, null], ['active', $around([-5]), null],
                ['trialing', $around([1, 6]), null], ['trialing', $around([1, 6]), null],
                ['active', null, $around([3, 40])], ['trialing', $trial = $around([4]), $trial], ['active', null, $around([3])],
                ['past_due', null, null], ['past_due', $around([-2]), null], ['unpaid', null, null], ['incomplete', null, null], ['past_due', null, $around([2])],
                ['canceled', null, $around([-1, -40])], ['incomplete_expired', null, null],
            ]);
            $stripeIds[] = $stripeId = ($maybe(5) ? $pick(['sub_demo_', 'sub_press_', 'sub_e2e_']) : 'sub_')."{$number}_{$index}_{$count}";
            $paused = $maybe(12);
            $startsAt = $around([-5, 5]);
            $subscriptionId = DB::table('subscriptions')->insertGetId([
                'user_id' => $user->id,
                'type' => $maybe(95) ? 'default' : 'side',
                'stripe_id' => $stripeId,
                'stripe_status' => $status,
                'stripe_price' => $onLatam ? $pick(['price_whisper_pro_latam_monthly', 'price_whisper_pro_latam_yearly']) : ($maybe(96) ? $pick($prices) : null),
                'quantity' => $pick([1, 1, 1, 2, null]),
                'trial_ends_at' => $trialEndsAt,
                'ends_at' => $endsAt,
                'pause_starts_at' => $paused ? $startsAt : null,
                'pause_resumes_at' => $paused && $maybe(80) ? $startsAt->copy()->addDays($pick([1, 30])) : null,
                'created_at' => Carbon::parse('2026-10-01 08:00:00')->addMinutes($count),
                'updated_at' => '2026-11-01 08:00:00',
            ]);
            foreach (range(1, $pick([1, 1, 2])) as $item) {
                DB::table('subscription_items')->insert([
                    'subscription_id' => $subscriptionId, 'stripe_id' => "si_old_{$count}_{$item}", 'stripe_product' => 'prod_old',
                    'stripe_price' => $pick($prices), 'quantity' => 1, 'created_at' => '2026-10-01 08:00:00', 'updated_at' => '2026-10-01 08:00:00',
                ]);
            }
            foreach ($maybe(60) ? range(1, $pick([1, 2, 3])) : [] as $invoice) {
                FailedInvoice::factory()->for($user)->create([
                    'stripe_subscription_id' => $maybe(90) ? $stripeId : 'sub_other',
                    'payment_intent_id' => $maybe(85) ? "pi_failed_{$count}_{$invoice}" : null,
                    'action_required_at' => $maybe(80) ? now()->subHours(mt_rand(1, 90))->subMinutes($invoice)->subSeconds($count) : null,
                    'resolved_at' => $maybe(20) ? now()->subMinute() : null,
                ]);
            }
        }
        if ($maybe(40)) {
            AiConsent::factory()->for($user)->create(['version' => config('ai_suggestions.consent_version'), 'accepted_at' => $around([-3]), 'revoked_at' => $maybe(30) ? $around([-1]) : null]);
        }

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'owner_id', [$user->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('subscription_items', 'subscription_id', DB::table('subscriptions')->where('user_id', $user->id)->pluck('id')->all()),
            $insert('failed_invoices', 'user_id', [$user->id]),
            $insert('ai_consents', 'user_id', [$user->id]),
        ]));

        $steps = [];
        foreach (range(1, mt_rand(3, 6)) as $count) {
            $payment = '/stripe/payment/pi_'.mt_rand(1, 9);
            $query = http_build_query(array_filter([
                'redirect' => $pick($waysBack),
                'redirect_status' => $maybe(25) ? $pick(['failed', 'failed', 'succeeded']) : null,
                'source_type' => $maybe(30) ? $pick(['sepa_debit', 'ideal', 'card', '']) : null,
            ], fn (?string $value): bool => $value !== null));
            [$method, $uri] = $pick([
                ...array_fill(0, 3, ['GET', '/settings/billing']),
                ['GET', '/settings/appearance'],
                ['GET', '/settings/billing/portal'], ['GET', '/settings/billing/portal?flow=payment_method_update'], ['GET', '/settings/billing/portal?flow='.$pick(['', 'cancel'])],
                ...array_fill(0, 2, ['POST', '/settings/billing/cancel-unpaid']),
                ...array_fill(0, 2, ['POST', '/settings/billing/resume']),
                ...array_fill(0, $onLatam ? 10 : 2, ['POST', '/settings/billing/swap-to-standard']),
                ['GET', $payment], ...array_fill(0, 2, ['GET', "{$payment}?{$query}"]),
            ]);
            $stripe->sent = [];
            $response = $call($user->id, $method, $uri);
            $steps[] = ['method' => $method, 'uri' => $uri, 'response' => $response, 'sent' => $stripe->sent, 'effects' => $effects($user->id)];
        }
        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }
    $fixture['groups'][] = ['scenarios' => $scenarios];
}

// The payment page around what differs is the same every time, but for the amount and the way back.
$fixture['pages'] = [];
foreach ($fixture['groups'] as &$group) {
    foreach ($group['scenarios'] as &$scenario) {
        foreach ($scenario['steps'] as &$step) {
            if (isset($step['response']['payment'])) {
                preg_match('/Your (.*?) payment/', $step['response']['payment']['html'], $amount);
                preg_match('/data-redirect="(.*?)"/', $step['response']['payment']['html'], $redirect);
                $page = str_replace([$amount[1], $redirect[0]], ['§', '§'], $step['response']['payment']['html']);
                $step['response']['payment'] = ['script' => $step['response']['payment']['script'], 'amount' => $amount[1], 'redirect' => $redirect[1]];
                $fixture['pages'][md5($page)] = $page;
            }
        }
    }
}
unset($group, $scenario, $step);
$fixture['pages'] = array_values($fixture['pages']);

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
