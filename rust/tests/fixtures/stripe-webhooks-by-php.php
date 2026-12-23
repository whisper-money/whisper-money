<?php

/*
 * What PHP makes of random series of Stripe webhooks, for `stripe_webhooks_parity.rs`: users with
 * or without subscriptions (seeded, paused, on trial, of several prices, somebody else's), survey
 * answers, a generic trial or a deleted account get the events Cashier handles, some it doesn't,
 * out of order, twice, or about customers and subscriptions nobody knows, through `POST
 * /stripe/webhook` with signatures that hold, don't, are missing or are stale.
 *
 * Recorded per step: the response (its status, and its body when it is a 200), every request sent
 * to Stripe (method, path, parameters, and the headers that matter), and the rows afterwards. A
 * step PHP answers with a 500 for what a payload or Stripe lacks is recorded too. No provider is
 * reached: a stand-in replaces the SDK's HTTP client. It also replaces the SDK's retries, so its
 * failures are ones the SDK doesn't retry; the retries are tested in `stripe_webhooks.rs`.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/stripe-webhooks-by-php.php \
 *         > rust/tests/fixtures/stripe-webhooks-by-php.json
 */

use App\Enums\UpsellSource;
use App\Models\FailedInvoice;
use App\Models\FreePlanSurveyResponse;
use App\Models\User;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Stripe\ApiRequestor;
use Stripe\HttpClient\ClientInterface;
use Stripe\Util\Util;
use Stripe\WebhookSignature;

require __DIR__.'/forecast-scenarios.php';

const SECRET = 'whsec_cross_check';

mt_srand(20261222);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
Http::preventStrayRequests();
config([
    'app.debug' => false,
    'cache.default' => 'array',
    'cashier.secret' => 'sk_test_cross_check',
    'cashier.webhook.secret' => SECRET,
    'cashier.webhook.tolerance' => 300,
    'mail.drip_emails_enabled' => false,
    'subscriptions.enabled' => true,
]);

/** Stripe, answering a step's objects by path and recording what it is asked. */
$stripe = new class implements ClientInterface
{
    /** @var array<string, array{status: int, json: mixed}> */
    public array $answers = [];

    /** @var list<array<string, mixed>> */
    public array $sent = [];

    public function request($method, $absUrl, $headers, $params, $hasFile, $apiMode = 'v1', $maxNetworkRetries = null)
    {
        $path = parse_url($absUrl, PHP_URL_PATH);
        $named = [];
        foreach ($headers as $header) {
            [$name, $value] = explode(': ', $header, 2);
            $named[strtolower($name)] = $value;
        }
        $this->sent[] = [
            'method' => strtoupper($method),
            'path' => $path,
            'params' => Util::flattenParams($params),
            'authorization' => $named['authorization'],
            'version' => $named['stripe-version'],
            'retries' => $maxNetworkRetries,
        ];
        $answer = $this->answers["{$method} {$path}"]
            ?? ['status' => 404, 'json' => ['error' => ['code' => 'resource_missing', 'message' => 'No such object']]];

        return [json_encode($answer['json']), $answer['status'], []];
    }
};
ApiRequestor::setHttpClient($stripe);

$kernel = app(Kernel::class);
/** One delivery of Stripe's through the HTTP kernel. */
$deliver = function (string $body, string $signature) use ($kernel): array {
    $header = match ($signature) {
        'valid' => WebhookSignature::generateSignatureHeader($body, SECRET),
        'wrong secret' => WebhookSignature::generateSignatureHeader($body, 'whsec_other'),
        'stale' => WebhookSignature::generateSignatureHeader($body, SECRET, time() - 400),
        'other body' => WebhookSignature::generateSignatureHeader($body.' ', SECRET),
        'missing' => null,
    };
    $request = Request::create('/stripe/webhook', 'POST', [], [], [], array_filter([
        'CONTENT_TYPE' => 'application/json; charset=utf-8',
        'HTTP_ACCEPT' => '*/*; q=0.5, application/xml',
        'HTTP_STRIPE_SIGNATURE' => $header,
    ]), $body);
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);

    return ['status' => $response->getStatusCode(), 'body' => $response->getStatusCode() === 200 ? $response->getContent() : null];
};

/** The rows a webhook can change, as the replay reads them. */
$effects = function (array $userIds): array {
    $subscriptions = DB::table('subscriptions')->whereIn('user_id', $userIds)->orderBy('stripe_id')->get();

    return [
        'users' => DB::table('users')->whereIn('id', $userIds)->orderBy('id')
            ->get(['id', 'stripe_id', 'pm_type', 'pm_last_four', 'trial_ends_at', 'updated_at'])->map(fn ($row) => (array) $row)->all(),
        'subscriptions' => $subscriptions->map(fn ($row) => collect((array) $row)->except('id')->all())->all(),
        'items' => DB::table('subscription_items')
            ->join('subscriptions', 'subscriptions.id', '=', 'subscription_items.subscription_id')
            ->whereIn('subscriptions.user_id', $userIds)->orderBy('subscription_items.stripe_id')
            ->get(['subscriptions.stripe_id as subscription', 'subscription_items.stripe_id', 'stripe_product', 'subscription_items.stripe_price', 'subscription_items.quantity', 'subscription_items.created_at', 'subscription_items.updated_at'])
            ->map(fn ($row) => (array) $row)->all(),
        'answers' => DB::table('free_plan_survey_responses')->whereIn('user_id', $userIds)->orderBy('id')
            ->get(['id', 'converted_at', 'updated_at'])->map(fn ($row) => (array) $row)->all(),
    ];
};

$now = Carbon::now()->getTimestamp();
$day = 86400;
$statuses = ['active', 'active', 'active', 'trialing', 'trialing', 'past_due', 'unpaid', 'incomplete', 'canceled'];
/** A time some days either side of now, never now itself. */
$moment = fn (int $from, int $to): int => $now + $pick(array_values(array_diff(range($from, $to), [0]))) * $day + mt_rand(1, 5000);

$item = fn (string $id): array => [
    'id' => $id,
    'object' => 'subscription_item',
    'price' => ['id' => $pick(['price_monthly', 'price_yearly', 'price_latam']), 'product' => $pick(['prod_pro', 'prod_old'])],
    ...($maybe(85) ? ['quantity' => mt_rand(1, 3)] : []),
];

/** What Stripe has set as the pause: none, one with no end, or one ending somewhere. */
$pause = fn (?string $resumesAt): ?array => $pick([
    null,
    ['behavior' => 'void', 'resumes_at' => null],
    ['behavior' => 'void', 'resumes_at' => $moment(1, 90)],
    ['behavior' => 'void', 'resumes_at' => $moment(1, 90)],
    // The pause as the app stored it, which Stripe holds an hour ahead of the renewal.
    ...($resumesAt === null ? [] : array_fill(0, 3, ['behavior' => 'void', 'resumes_at' => Carbon::parse($resumesAt)->getTimestamp() - 3600])),
]);

$metadata = fn (): array => array_filter([
    'type' => $maybe(10) ? 'side' : null,
    'name' => $maybe(10) ? 'named' : null,
    'upsell_source' => $maybe(45) ? $pick([...array_column(UpsellSource::cases(), 'value'), 'bogus', '']) : null,
    'preselected_plan' => $maybe(45) ? $pick(['monthly', 'yearly', 'weekly', 'yearly.features']) : null,
], fn ($value): bool => $value !== null);

$fixture = ['secret' => SECRET, 'scenarios' => []];
for ($index = 0; $index < 300; $index++) {
    DB::beginTransaction();
    $customer = "cus_{$index}";
    $user = User::factory()->onboarded()->create([
        'stripe_id' => $customer,
        'trial_ends_at' => $maybe(25) ? Carbon::createFromTimestamp($moment(-10, 10)) : null,
        'pm_type' => $maybe(50) ? 'visa' : null,
        'pm_last_four' => $maybe(50) ? '4242' : null,
        'updated_at' => '2026-11-01 08:00:00',
    ]);
    $other = User::factory()->onboarded()->create(['stripe_id' => "cus_other_{$index}", 'updated_at' => '2026-11-01 08:00:00']);
    $userIds = [$user->id, $other->id];
    $known = [];
    foreach (range(1, $pick([1, 1, 2])) as $count) {
        if ($maybe(20)) {
            continue;
        }
        $stripeId = ($maybe(8) ? 'sub_demo_' : 'sub_')."{$index}_{$count}";
        $paused = $maybe(40);
        $startsAt = $moment(-40, 20);
        $subscription = $user->subscriptions()->create([
            'type' => 'default',
            'stripe_id' => $stripeId,
            'stripe_status' => $pick($statuses),
            'stripe_price' => 'price_monthly',
            'quantity' => 1,
            'trial_ends_at' => $maybe(40) ? Carbon::createFromTimestamp($moment(-10, 10)) : null,
            'ends_at' => $maybe(15) ? Carbon::createFromTimestamp($moment(-10, 10)) : null,
        ]);
        DB::table('subscriptions')->where('id', $subscription->id)->update([
            'switches_to_monthly_at' => $maybe(30) ? Carbon::createFromTimestamp($moment(-20, 60)) : null,
            'pause_starts_at' => $paused ? Carbon::createFromTimestamp($startsAt) : null,
            'pause_resumes_at' => $paused && $maybe(85) ? Carbon::createFromTimestamp($startsAt + mt_rand(5, 60) * $day) : null,
            'upsell_source' => $maybe(25) ? 'accounts' : null,
            'preselected_plan' => $maybe(25) ? 'yearly' : null,
            'created_at' => Carbon::parse('2026-10-01 08:00:00')->addMinutes($count),
            'updated_at' => '2026-11-01 08:00:00',
        ]);
        foreach (range(1, $pick([1, 1, 2])) as $number) {
            $subscription->items()->create(['stripe_id' => "si_{$index}_{$count}_{$number}", 'stripe_product' => 'prod_pro', 'stripe_price' => 'price_monthly', 'quantity' => 1]);
        }
        DB::table('subscription_items')->where('subscription_id', $subscription->id)
            ->update(['created_at' => '2026-10-01 08:00:00', 'updated_at' => '2026-11-01 08:00:00']);
        if ($maybe(35)) {
            FailedInvoice::factory()->for($user)->create(['stripe_subscription_id' => $stripeId, 'resolved_at' => $maybe(30) ? now() : null]);
        }
        $known[] = $stripeId;
    }
    $responses = $maybe(50)
        ? FreePlanSurveyResponse::factory()->for($user)->count(2)->sequence(['converted_at' => null], ['converted_at' => $pick([null, '2026-10-05 09:00:00'])])->create()
        : collect();
    // Somebody else's answer, which no event about the first user may stamp.
    $responses->push(FreePlanSurveyResponse::factory()->for($other)->create(['converted_at' => null]));
    FreePlanSurveyResponse::query()->whereIn('user_id', $userIds)->toBase()->update(['updated_at' => '2026-11-01 08:00:00']);
    if ($maybe(6)) {
        DB::table('users')->where('id', $user->id)->update(['deleted_at' => '2026-11-20 08:00:00']);
        DB::table('subscriptions')->where('user_id', $user->id)->update(['pause_starts_at' => null, 'pause_resumes_at' => null, 'switches_to_monthly_at' => null]);
        FailedInvoice::query()->where('user_id', $user->id)->delete();
    }
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('subscriptions', 'user_id', $userIds),
        $insert('subscription_items', 'subscription_id', DB::table('subscriptions')->whereIn('user_id', $userIds)->pluck('id')->all()),
        $insert('failed_invoices', 'user_id', $userIds),
        $insert('free_plan_survey_responses', 'id', $responses->pluck('id')->all()),
    ]));
    $isDeleted = DB::table('users')->where('id', $user->id)->value('deleted_at') !== null;

    $steps = [];
    $previous = null;
    foreach (range(1, mt_rand(2, 6)) as $count) {
        Cache::flush();
        $type = $pick([
            ...array_fill(0, 4, 'customer.subscription.created'),
            ...array_fill(0, 9, 'customer.subscription.updated'),
            ...array_fill(0, 2, 'customer.subscription.deleted'),
            'customer.updated', 'customer.updated', 'payment_method.automatically_updated',
            'invoice.payment_succeeded', 'invoice.payment_succeeded', 'invoice.payment_action_required',
            'customer.deleted', 'customer.created', 'charge.refunded',
        ]);
        $who = $maybe(90) ? $customer : $pick(['cus_unknown', "cus_other_{$index}", null]);
        $id = $known !== [] && $maybe(80) ? $pick($known) : "sub_{$index}_new{$count}";
        $row = DB::table('subscriptions')->where('stripe_id', $id)->first();
        $stripe->sent = [];
        $stripe->answers = [];
        $previousAttributes = [];

        if (str_starts_with($type, 'customer.subscription.')) {
            $status = $type === 'customer.subscription.deleted' ? 'canceled' : ($maybe(6) ? 'incomplete_expired' : $pick($statuses));
            $payloadPause = $maybe(50) ? $pause($row?->pause_resumes_at) : null;
            $object = [
                'id' => $id,
                'object' => 'subscription',
                'customer' => $who,
                'status' => $status,
                'metadata' => $metadata(),
                'items' => ['object' => 'list', 'data' => array_map(
                    fn (int $number): array => $item($maybe(70) ? 'si_'.str_replace(['sub_demo_', 'sub_'], '', $id)."_{$number}" : "si_{$id}_{$count}_{$number}"),
                    range(1, $pick([1, 1, 1, 2, 3])),
                )],
                'pause_collection' => $payloadPause,
                'cancel_at_period_end' => $maybe(25),
                'cancel_at' => $maybe(10) ? $moment(1, 40) : null,
                'canceled_at' => $maybe(15) ? $moment(-10, -1) : null,
                ...($maybe(70) ? ['schedule' => $maybe(25) ? 'sub_sched_1' : null] : []),
            ];
            if ($maybe(85)) {
                $object['trial_end'] = $maybe(45) ? $moment(-10, 14) : null;
            }
            // What a payload never lacks, lacking.
            if ($maybe(2)) {
                $object['items']['data'] = [];
            }
            if ($maybe(35)) {
                $previousAttributes = ['status' => $pick($statuses)];
            }
            // PHP can't find a deleted owner when it asks Stripe about their subscription, and fails.
            if ($isDeleted) {
                $object['cancel_at_period_end'] = false;
                $object['pause_collection'] = null;
            }
            if ($maybe(92)) {
                $stripe->answers["get /v1/subscriptions/{$id}"] = ['status' => 200, 'json' => [
                    'id' => $id,
                    'object' => 'subscription',
                    'status' => $maybe(50) ? $status : $pick($statuses),
                    'schedule' => $maybe(30) ? 'sub_sched_1' : null,
                    'pause_collection' => $maybe(70) ? $payloadPause : $pause($row?->pause_resumes_at),
                    'items' => ['object' => 'list', 'data' => [['id' => 'si_x', 'object' => 'subscription_item', 'current_period_end' => $moment(1, 40)]]],
                ]];
            }
            foreach (DB::table('subscription_items')->where('subscription_id', $row?->id)->pluck('stripe_id') as $itemId) {
                if ($maybe(96)) {
                    $stripe->answers["get /v1/subscription_items/{$itemId}"] = ['status' => 200, 'json' => [
                        'id' => $itemId, 'object' => 'subscription_item', ...($maybe(90) ? ['current_period_end' => $moment(1, 40)] : []),
                    ]];
                }
            }
        } elseif (str_starts_with($type, 'invoice.')) {
            $subscriptionMark = $maybe(50) ? ['is_on_session_checkout' => $pick(['1', '0', ''])] : [];
            $object = [
                'id' => "in_{$index}_{$count}",
                'object' => 'invoice',
                'customer' => $who,
                'metadata' => $maybe(30) ? ['is_on_session_checkout' => $pick(['1', ''])] : [],
                'parent' => $maybe(85) ? ['subscription_details' => ['subscription' => $id, 'metadata' => $subscriptionMark]] : null,
            ];
            if ($maybe(85)) {
                $stripe->answers["post /v1/subscriptions/{$id}"] = ['status' => 200, 'json' => ['id' => $id, 'object' => 'subscription']];
            }
        } elseif ($type === 'payment_method.automatically_updated') {
            $object = ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => $who];
        } else {
            $object = ['id' => $who, 'object' => 'customer'];
        }

        if (in_array($type, ['customer.updated', 'payment_method.automatically_updated'], true) && $who !== null && $maybe(92)) {
            $method = $pick([
                null,
                ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => $who, 'type' => 'card', 'card' => ['brand' => 'mastercard', 'last4' => (string) mt_rand(1000, 9999)]],
                ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => $who, 'type' => 'card', 'card' => ['brand' => 'visa', 'last4' => '4242']],
                ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => $who, 'type' => 'sepa_debit', 'sepa_debit' => ['last4' => '3000']],
                ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => $who, 'type' => 'link', 'link' => ['email' => 'a@example.com']],
                ['id' => 'pm_1', 'object' => 'payment_method', 'customer' => 'cus_someone', 'type' => 'card', 'card' => ['brand' => 'visa', 'last4' => '1111']],
            ]);
            $source = $pick([
                null,
                ['id' => 'card_1', 'object' => 'card', 'brand' => 'Visa', 'last4' => '0005'],
                ['id' => 'ba_1', 'object' => 'bank_account', 'last4' => '6789'],
                ['id' => 'src_1', 'object' => 'source', 'type' => 'card', 'card' => ['brand' => 'Amex', 'last4' => '8431']],
                ['id' => 'src_2', 'object' => 'source', 'type' => 'ideal'],
            ]);
            $stripe->answers["get /v1/customers/{$who}"] = ['status' => 200, 'json' => [
                'id' => $who, 'object' => 'customer', 'default_source' => $source, 'invoice_settings' => ['default_payment_method' => $method],
            ]];
        }

        $payload = ['id' => "evt_{$index}_{$count}", 'object' => 'event', 'type' => $type, 'data' => ['object' => $object, ...($previousAttributes === [] ? [] : ['previous_attributes' => $previousAttributes])]];
        $body = json_encode($payload, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
        // The same event again, as Stripe delivers one it got no 2xx for.
        if ($previous !== null && $maybe(12)) {
            [$body, $stripe->answers] = $previous;
        }
        $previous = [$body, $stripe->answers];
        $signature = $maybe(92) ? 'valid' : $pick(['wrong secret', 'stale', 'other body', 'missing']);

        $response = $deliver($body, $signature);
        $steps[] = [
            'body' => $body,
            'signature' => $signature,
            'answers' => (object) $stripe->answers,
            'response' => $response,
            'sent' => $stripe->sent,
            'effects' => $effects($userIds),
        ];
    }

    $fixture['scenarios'][] = ['users' => $userIds, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
