<?php

/*
 * What PHP makes of payments Stripe can't collect, for `dunning_parity.rs`. Each scenario is a user (a
 * tricky name, a language, a region, the demo account, a suppressed address, product news off, a deleted
 * account) with a subscription in some state, over a month: Stripe reports invoices failing, held by the
 * bank, paid, voided or of no interest, out of order, twice, with fields missing or in the shapes of
 * older API versions, and the subscription created, updated or deleted; the emails that queues run when
 * they are due, the daily reminders run, and the subscription changes in between.
 *
 * Recorded: the rows each scenario starts from, and per step the response, every request
 * sent to Stripe with the answer it got, the jobs queued, the invoices, mails and mail logs afterwards,
 * and what the team's Discord channel is told. No provider is reached: stand-ins replace the SDK's HTTP
 * client and Discord.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/dunning-by-php.php \
 *         > rust/tests/fixtures/dunning-by-php.json
 *
 * A number after the script's name asks for that many scenarios instead of the 100 kept.
 */

use App\Jobs\Drip\SendDunningEmailJob;
use App\Listeners\PostStripeEventToDiscord;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Models\UserMailLog;
use App\Models\UserSetting;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Contracts\Http\Kernel as HttpKernel;
use Illuminate\Http\Request;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Facades\URL;
use Laravel\Cashier\Events\WebhookReceived;
use Stripe\ApiRequestor;
use Stripe\Exception\ApiErrorException;
use Stripe\HttpClient\ClientInterface;
use Stripe\Stripe;
use Stripe\Util\Util;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'app.debug' => false,
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
    'app.demo.email' => 'demo@whisper.money',
    'cache.default' => 'array',
    'cashier.secret' => 'sk_test_cross_check',
    'cashier.webhook.secret' => null,
    'cashier.currency' => 'eur',
    'services.discord.webhook_url' => 'https://discord.test/webhook',
    'subscriptions.enabled' => true,
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261223);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$announced = [];
Http::preventStrayRequests();
Http::fake(['https://discord.test/webhook' => function ($request) use (&$announced) {
    $announced[] = $request->data();

    return Http::response('', 204);
}]);

/** Stripe, answering whatever it is asked and recording it. */
$stripe = new class($pick, $maybe) implements ClientInterface
{
    /** @var list<array<string, mixed>> */
    public array $sent = [];

    public function __construct(private Closure $pick, private Closure $maybe) {}

    public function request($method, $absUrl, $headers, $params, $hasFile, $apiMode = 'v1', $maxNetworkRetries = null)
    {
        $path = parse_url($absUrl, PHP_URL_PATH);
        $named = [];
        foreach ($headers as $header) {
            [$name, $value] = explode(': ', $header, 2);
            $named[strtolower($name)] = $value;
        }
        $json = match (true) {
            ($this->maybe)(str_starts_with($path, '/v1/invoices/') ? 40 : 12) => null,
            str_starts_with($path, '/v1/customers/') => [
                'id' => basename($path),
                'object' => 'customer',
                'name' => ($this->pick)([null, '', ' Jane Doe ', 'José Ñúñez']),
                'email' => ($this->pick)([null, '', 'jane@example.com', ' jane@example.com']),
            ],
            $path === '/v1/invoice_payments' => ['object' => 'list', 'url' => $path, 'has_more' => false, 'data' => $this->payments()],
            str_starts_with($path, '/v1/invoices/') => ['id' => basename($path), 'object' => 'invoice', 'status' => ($this->pick)(['open', 'open', 'open', 'paid', 'void'])],
            str_starts_with($path, '/v1/subscriptions/') => ['id' => basename($path), 'object' => 'subscription', 'status' => ($this->pick)(['past_due', 'past_due', 'active', 'canceled']), 'items' => ['object' => 'list', 'data' => []]],
            default => null,
        };
        // The stand-in replaces the SDK's retries too, so a request it would retry never gets a 500.
        $refusals = $maxNetworkRetries > 0 ? [404, 401] : [404, 401, 500];
        $answer = $json === null
            ? ['status' => ($this->pick)($refusals), 'json' => ['error' => ['code' => 'resource_missing', 'message' => 'No such object']]]
            : ['status' => 200, 'json' => $json];
        $this->sent[] = [
            'method' => strtoupper($method),
            'path' => $path,
            'params' => (object) collect(Util::flattenParams($params))->mapWithKeys(fn (array $param): array => [$param[0] => (string) $param[1]])->all(),
            'authorization' => $named['authorization'],
            'version' => $named['stripe-version'],
            // The replay only sees the key a write sent more than once carries.
            'retries' => $method === 'post' && $maxNetworkRetries > 0 ? 1 : 0,
            'answer' => $answer,
        ];

        return [json_encode($answer['json']), $answer['status'], []];
    }

    /** @return list<array<string, mixed>> */
    public function payments(): array
    {
        return array_map(fn (int $number): array => [
            'id' => "inpay_{$number}",
            'object' => 'invoice_payment',
            'status' => ($this->pick)(['open', 'canceled', 'paid']),
            'payment' => ($this->maybe)(90) ? ['type' => 'payment_intent', 'payment_intent' => 'pi_'.mt_rand(1, 999)] : ['type' => 'charge', 'charge' => 'ch_1'],
        ], ($this->maybe)(20) ? [] : range(1, mt_rand(1, 3)));
    }
};
ApiRequestor::setHttpClient($stripe);

$tables = ['users', 'user_settings', 'subscriptions', 'subscription_items', 'failed_invoices', 'user_mail_logs', 'suppressed_email_addresses'];
$snapshot = function () use ($tables): array {
    $pdo = DB::getPdo();
    $sql = [];
    foreach ($tables as $table) {
        $rows = DB::table($table)->get();
        if ($rows->isEmpty()) {
            continue;
        }
        $generated = DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)
            ->where('extra', 'like', '%GENERATED%')->pluck('COLUMN_NAME')->all();
        $columns = array_values(array_diff(array_keys((array) $rows->first()), $generated));
        $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
            fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
            $columns,
        )).')');
        $sql[] = 'INSERT INTO `'.$table.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
    }

    return $sql;
};

$markdown = app(Markdown::class);
$mails = fn (): array => Mail::queued(Mailable::class)->map(fn (Mailable $mail): array => $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown): array {
    $envelope = $mail->envelope();

    return [
        'class' => $mail::class,
        'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
        'from' => [$envelope->from->address, $envelope->from->name],
        'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $envelope->replyTo),
        'subject' => $envelope->subject,
        'headers' => [],
        'html' => (string) $mail->render(),
        'text' => (string) $markdown->renderText($mail->content()->markdown, $mail->buildViewData()),
    ];
}))->values()->all();

$jobs = fn (): array => collect(Queue::pushedJobs())->flatten(1)->pluck('job')
    ->filter(fn (object $job): bool => $job instanceof SendDunningEmailJob)->values()->all();
$named = fn (SendDunningEmailJob $job): array => [
    'class' => $job::class,
    'user' => $job->user->id,
    'invoice' => $job->invoice->stripe_invoice_id,
    'step' => $job->step->value,
    'delay' => $job->delay instanceof DateTimeInterface ? (int) now()->diffInSeconds($job->delay) : (int) ($job->delay ?? 0),
    'queue' => $job->queue,
];

/** What a step left behind, over what it says itself. */
$effects = fn (string $userId): array => [
    'sent' => $stripe->sent,
    'pushed' => array_map($named, $jobs()),
    'mails' => $mails(),
    'invoices' => DB::table('failed_invoices')->orderBy('stripe_invoice_id')->get()
        ->map(fn (object $row): array => collect((array) $row)->except('id')->all())->all(),
    'logs' => UserMailLog::query()->where('user_id', $userId)->orderBy('email_type')->orderBy('email_identifier')->get()
        ->map(fn (UserMailLog $log): array => [
            'email_type' => $log->email_type->value,
            'email_identifier' => $log->email_identifier,
            'sent_at' => $log->sent_at?->format('Y-m-d H:i:s'),
        ])->all(),
];

$kernel = app(HttpKernel::class);
$day = 86400;
$price = fn (): array => $pick([
    ['unit_amount' => $pick([599, 5394, 1999]), 'currency' => $pick(['eur', 'usd', 'brl', 'jpy', 'cop']), 'recurring' => ['interval' => $pick(['month', 'year']), 'interval_count' => $pick([1, 1, 3])]],
    ['unit_amount' => null, 'currency' => 'eur', 'recurring' => ['interval' => 'month']],
    ['unit_amount' => 1200, 'currency' => 'gbp', 'recurring' => null],
    ['unit_amount' => 1234567, 'recurring' => ['interval' => 'week']],
]);

$scenarios = [];
for ($index = 0; $index < (int) ($argv[1] ?? 100); $index++) {
    DB::beginTransaction();
    Cache::flush();
    $start = Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59));
    Carbon::setTestNow($start);
    $locale = $pick(['en', 'es', 'es', 'fr', 'de', 'it', 'pt', null]);
    $isDemo = $maybe(4);
    $user = User::factory()->onboarded()->create([
        'name' => $pick(['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Émile :name']),
        'email' => $isDemo ? 'demo@whisper.money' : "reader{$index}@example.com",
        'stripe_id' => "cus_{$index}",
        'locale' => $locale,
        'format_locale' => $pick([null, 'en-US', 'es-ES', 'de-DE', 'pt-BR', 'en-GB']),
        'deleted_at' => $maybe(3) ? now() : null,
    ]);
    if ($maybe(5)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }
    if ($maybe(15)) {
        UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_marketing' => false]);
    }
    $subscriptionId = "sub_{$index}";
    $trialEnd = $maybe(50) ? now()->addSeconds(mt_rand(-2, 2) * $day + mt_rand(-900, 900)) : null;
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => $subscriptionId,
        'stripe_status' => $pick(['past_due', 'past_due', 'active', 'active', 'active', 'incomplete']),
        'stripe_price' => 'price_monthly',
        'quantity' => 1,
        'trial_ends_at' => $trialEnd,
    ]);
    $dripOn = $maybe(94);
    config(['mail.drip_emails_enabled' => $dripOn]);

    $steps = [];
    $pending = [];
    $payloads = [];
    $attempts = [];
    $rows = $snapshot();
    $run = function (array $step, Closure $act) use (&$steps, &$pending, $stripe, $effects, $jobs, $user): void {
        Queue::fake();
        Mail::fake();
        $stripe->sent = [];
        // Cashier's webhook handler sets it for the whole process, and a queue worker is another.
        Stripe::setMaxNetworkRetries(0);
        $said = $act();
        $steps[] = [...$step, 'now' => now()->toIso8601String(), 'said' => $said, ...$effects($user->id)];
        foreach ($jobs() as $job) {
            $delay = $job->delay instanceof DateTimeInterface ? $job->delay->getTimestamp() : now()->getTimestamp();
            $pending[] = ['due' => $delay, 'job' => serialize($job)];
        }
    };

    foreach (range(1, mt_rand(6, 11)) as $count) {
        // Stripe reports something.
        $type = $pick([
            ...array_fill(0, $count === 1 ? 20 : 6, 'invoice.payment_failed'),
            ...array_fill(0, 4, 'invoice.payment_action_required'),
            'invoice.paid', 'invoice.payment_succeeded', 'invoice.voided', 'invoice.marked_uncollectible', 'invoice.finalized',
            'customer.subscription.created', 'customer.subscription.updated', 'customer.subscription.updated', 'customer.subscription.deleted', 'charge.refunded',
        ]);
        $invoiceId = "in_{$index}_".$pick([1, 1, 1, 2]);
        $periodStart = $trialEnd !== null && $maybe(70) ? $trialEnd->getTimestamp() + $pick([0, 60, 86400, 86401, -86400]) : now()->getTimestamp();
        if (str_starts_with($type, 'invoice.')) {
            $attempts[$invoiceId] = ($attempts[$invoiceId] ?? 0) + ($type === 'invoice.payment_failed' ? 1 : 0);
            $yearly = $maybe(30);
            $reason = $pick([...array_fill(0, 8, 'subscription_cycle'), ...array_fill(0, 3, 'subscription_create'), 'manual', null]);
            $onSession = $maybe($reason === 'subscription_create' ? 60 : 25) ? ['is_on_session_checkout' => $pick(['1', 'true', '0', ''])] : [];
            $subscriptionShape = $pick(['parent', 'parent', 'parent', 'top', 'none']);
            $line = ['id' => 'il_1', 'object' => 'line_item', 'period' => ['start' => $periodStart, 'end' => $periodStart + ($yearly ? 365 : 30) * $day]];
            $object = [
                'id' => $maybe(99) ? $invoiceId : null,
                'object' => 'invoice',
                'customer' => $maybe(95) ? "cus_{$index}" : $pick(['cus_unknown', null]),
                'customer_email' => $pick([null, '', 'payer@example.com']),
                'number' => $pick([null, 'WMONEY-0904']),
                'amount_due' => $maybe(93) ? $pick([599, 5394, 123456]) : 0,
                'amount_paid' => $pick([0, 599, 5394]),
                'billing_reason' => $reason,
                'attempt_count' => $maybe(85) ? max(1, $attempts[$invoiceId]) : mt_rand(0, 4),
                'next_payment_attempt' => $maybe(80) ? now()->getTimestamp() + mt_rand(1, 5) * $day : null,
                'period_end' => $periodStart,
                'lines' => ['object' => 'list', 'data' => $maybe(95) ? [[...$line, ...$pick([
                    [], [], [],
                    ['price' => ['id' => 'price_1', 'recurring' => ['interval' => $yearly ? 'year' : 'month']]],
                    ['plan' => ['interval' => 'week']],
                    ['period' => ['start' => $periodStart, 'end' => $periodStart]],
                ])]] : []],
                'metadata' => $maybe(50) ? $onSession : [],
                'status_transitions' => ['finalized_at' => $maybe(80) ? now()->getTimestamp() - mt_rand(0, 6) * $day : null],
                ...($maybe(90) ? ['currency' => $pick(['eur', 'eur', 'eur', 'usd', 'brl', 'jpy'])] : []),
                ...($maybe(90) ? ['status' => $maybe(93) ? 'open' : $pick(['paid', 'void'])] : []),
                ...match ($subscriptionShape) {
                    'parent' => ['parent' => ['subscription_details' => ['subscription' => $maybe(96) ? $subscriptionId : 'sub_unknown', 'metadata' => $onSession]]],
                    'top' => ['subscription' => $subscriptionId],
                    'none' => $maybe(50) ? ['parent' => null] : ['subscription' => $subscriptionId],
                },
                ...$pick([
                    [], [], ['payment_intent' => 'pi_payload'], ['payment_intent' => ''], ['payment_intent' => ['id' => 'pi_expanded']],
                    ['payments' => ['data' => $stripe->payments()]],
                ]),
            ];
            $previous = [];
        } elseif (str_starts_with($type, 'customer.subscription.')) {
            $status = $type === 'customer.subscription.deleted' ? 'canceled' : $pick(['active', 'past_due', 'past_due', 'trialing', 'unpaid']);
            $object = [
                'id' => $subscriptionId,
                'object' => 'subscription',
                'customer' => $pick(["cus_{$index}", "cus_{$index}", "cus_{$index}", ' ', null]),
                'status' => $status,
                'cancel_at_period_end' => $maybe(25),
                'current_period_end' => $maybe(60) ? now()->getTimestamp() + mt_rand(1, 40) * $day : null,
                'trial_end' => $maybe(60) ? now()->getTimestamp() + mt_rand(-5, 14) * $day : null,
                'items' => ['object' => 'list', 'data' => [['id' => "si_{$index}", 'object' => 'subscription_item', 'quantity' => 1, 'price' => ['id' => 'price_monthly', 'product' => 'prod_pro', ...$price()]]]],
                'metadata' => [],
                ...($maybe(30) ? ['cancellation_details' => ['reason' => $pick([null, 'cancellation_requested', 'payment_failed'])]] : []),
            ];
            if ($object['cancel_at_period_end'] && $user->deleted_at !== null) {
                $object['cancel_at_period_end'] = false;
            }
            $previous = $pick([
                [], ['latest_invoice' => 'in_1'], ['cancel_at_period_end' => ! $object['cancel_at_period_end']],
                ['status' => $pick(['trialing', 'active', null])], ['items' => ['data' => [['price' => $price()]]]],
                ['plan' => ['amount' => 399, 'currency' => 'eur', 'interval' => 'month', 'interval_count' => 1]], ['plan' => null],
                ['status' => 'trialing', 'items' => ['data' => [['price' => $price()]]]],
            ]);
        } else {
            [$object, $previous] = [['id' => 'ch_1', 'object' => 'charge'], []];
        }
        $payload = [
            ...($maybe(97) ? ['id' => "evt_{$index}_{$count}"] : []),
            'object' => 'event',
            'type' => $type,
            'data' => ['object' => $object, ...($previous === [] ? [] : ['previous_attributes' => $previous])],
        ];
        $body = json_encode($payload, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
        // The same webhook again, late.
        if ($payloads !== [] && $maybe(15)) {
            $body = $pick($payloads);
        }
        $payloads[] = $body;

        $run(['kind' => 'webhook', 'body' => $body], function () use ($kernel, $body): int {
            $request = Request::create('/stripe/webhook', 'POST', [], [], [], ['CONTENT_TYPE' => 'application/json; charset=utf-8'], $body);
            $response = $kernel->handle($request);
            $kernel->terminate($request, $response);

            return $response->getStatusCode();
        });
        $run(['kind' => 'discord'], function () use ($body, &$announced): array {
            $announced = [];
            app(PostStripeEventToDiscord::class)->handle(new WebhookReceived(json_decode($body, true)));

            return $announced;
        });

        // Time goes by, and the subscription may change before the emails are due.
        Carbon::setTestNow(now()->addSeconds($pick([30, 600, 3600, $day, 2 * $day, 3 * $day, 5 * $day, 5 * $day, 12 * $day])));
        // Every other time Stripe is still retrying; now and then something else happened.
        $change = match (true) {
            $maybe(20) => $pick([
                ['stripe_status' => 'active', 'ends_at' => null], ['stripe_status' => 'active', 'ends_at' => now()->addDays(3)->toDateTimeString()],
                ['stripe_status' => 'incomplete', 'ends_at' => null], ['stripe_status' => 'past_due', 'ends_at' => now()->addDays(3)->toDateTimeString()],
                ['stripe_status' => 'past_due', 'ends_at' => now()->subDay()->toDateTimeString()],
            ]),
            $maybe(60) => ['stripe_status' => $pick(['past_due', 'past_due', 'active']), 'ends_at' => null],
            default => null,
        };
        if ($change !== null) {
            DB::table('subscriptions')->where('stripe_id', $subscriptionId)->update($change);
            $endsAt = $change['ends_at'] === null ? 'NULL' : "'{$change['ends_at']}'";
            $steps[] = ['kind' => 'change', 'now' => now()->toIso8601String(), 'sql' => ["UPDATE subscriptions SET stripe_status = '{$change['stripe_status']}', ends_at = {$endsAt} WHERE stripe_id = '{$subscriptionId}'"]];
        }
        $due = array_filter($pending, fn (array $entry): bool => $entry['due'] <= now()->getTimestamp());
        $pending = array_diff_key($pending, $due);
        foreach ($due as $entry) {
            $job = unserialize($entry['job']);
            $run(['kind' => 'job', 'job' => $named($job)], function () use ($job): bool {
                try {
                    app()->call([$job, 'handle']);
                } catch (ApiErrorException) {
                    return false;
                }

                return true;
            });
        }
        if ($maybe(45)) {
            $run(['kind' => 'command'], function (): string {
                Artisan::call('email:payment-failed-reminders');

                return Artisan::output();
            });
        }
    }

    $scenarios[] = ['user' => $user->id, 'drip' => $dripOn, 'sql' => $rows, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
