<?php

/*
 * The emails PHP sends about a trial that ends, a yearly plan that renews, a pause that is over and a
 * subscription that is gone, for `billing_emails_parity.rs`. Each scenario is a user (a tricky name, a
 * language, a region, a timezone, the demo account, a suppressed address, product news off, a deleted
 * account) with a subscription in some state and some of everything the emails count. Stripe's webhooks
 * arrive, twice or with fields missing or in the shapes of older API versions; the two commands run; the
 * emails that queues run when they are due; and the subscription changes in between.
 *
 * Recorded: the rows each scenario starts from and, per step, what it says itself, every request sent to
 * Stripe with the answer it got, and the jobs, mails and mail logs it leaves. Stripe is never reached: a
 * stand-in replaces the SDK's HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/billing-emails-by-php.php \
 *         > rust/tests/fixtures/billing-emails-by-php.json
 *
 * A number after the script's name asks for that many scenarios instead of the 150 kept.
 */

use App\Jobs\Drip\SendAnnualRenewalEmailJob;
use App\Jobs\Drip\SendDripEmailJob;
use App\Jobs\Drip\SendSubscriptionResumingEmailJob;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\BankingConnection;
use App\Models\Budget;
use App\Models\Category;
use App\Models\Label;
use App\Models\SavingsGoal;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserMailLog;
use App\Models\UserSetting;
use App\Services\Subscriptions\SubscribedPlan;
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
    'services.discord.webhook_url' => null,
    'subscriptions.enabled' => true,
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261224);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;
Http::preventStrayRequests();

/** Stripe, answering whatever it is asked and recording it. */
$stripe = new class($pick, $maybe) implements ClientInterface
{
    /** @var list<array<string, mixed>> */
    public array $sent = [];

    public function __construct(private Closure $pick, private Closure $maybe) {}

    public function request($method, $absUrl, $headers, $params, $hasFile, $apiMode = 'v1', $maxNetworkRetries = null)
    {
        $path = parse_url($absUrl, PHP_URL_PATH);
        parse_str((string) parse_url($absUrl, PHP_URL_QUERY), $query);
        $params = [...$query, ...$params];
        $named = [];
        foreach ($headers as $header) {
            [$name, $value] = explode(': ', $header, 2);
            $named[strtolower($name)] = $value;
        }
        $json = match (true) {
            ($this->maybe)(8) => null,
            $path === '/v1/invoices/create_preview' => ['id' => 'upcoming_in_1', 'object' => 'invoice', 'customer' => $params['customer'], 'amount_due' => ($this->pick)([599, 359, 5394, 1234567, 0]), 'currency' => ($this->pick)(['eur', 'eur', 'usd', 'gbp', 'jpy', 'brl', 'cop'])],
            $path === '/v1/invoices' => $this->invoices($params),
            $path === '/v1/subscriptions' => ['object' => 'list', 'url' => $path, 'has_more' => ($this->maybe)(50), 'data' => ($this->maybe)(8) ? [] : [[
                'id' => 'sub_gone', 'object' => 'subscription', 'status' => 'canceled',
                ...($this->pick)([
                    ['cancellation_details' => null], ['cancellation_details' => ['reason' => null]],
                    ['cancellation_details' => ['reason' => 'cancellation_requested']], ['cancellation_details' => ['reason' => 'cancellation_requested']],
                    ['cancellation_details' => ['reason' => 'cancellation_requested']], ['cancellation_details' => ['reason' => 'payment_failed']],
                    ['cancellation_details' => ['reason' => 'payment_disputed']],
                ]),
            ]]],
            $path === '/v1/prices' => ['object' => 'list', 'url' => $path, 'has_more' => false, 'data' => array_map(
                fn (string $key): array => ['id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key],
                array_values($params['lookup_keys'] ?? []),
            )],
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
            'retries' => 0,
            'answer' => $answer,
        ];

        return [json_encode($answer['json']), $answer['status'], []];
    }

    /**
     * Up to three pages, where any may hold the first invoice that took money, or none does.
     *
     * @param  array<string, mixed>  $params
     * @return array<string, mixed>
     */
    private function invoices(array $params): array
    {
        $page = isset($params['starting_after']) ? (int) explode('_', $params['starting_after'])[1] + 1 : 1;
        $paid = ($this->maybe)(65);
        $data = ($this->maybe)(10) ? [] : array_map(fn (int $number): array => [
            'id' => "in_{$page}_{$number}",
            'object' => 'invoice',
            'amount_paid' => $paid && $number === 2 ? 599 : 0,
        ], range(1, $paid ? 2 : mt_rand(1, 2)));

        return ['object' => 'list', 'url' => '/v1/invoices', 'has_more' => $data !== [] && $page < 3 && ($this->maybe)(40), 'data' => $data];
    }
};
ApiRequestor::setHttpClient($stripe);

$tables = [
    'users', 'user_settings', 'subscriptions', 'subscription_items', 'user_mail_logs', 'suppressed_email_addresses', 'spaces', 'space_user',
    'banks', 'banking_connections', 'accounts', 'categories', 'transactions', 'automation_rules', 'budgets', 'labels', 'label_transaction', 'savings_goals', 'achievements',
];
$snapshot = function () use ($tables): array {
    $pdo = DB::getPdo();
    $sql = ['SET FOREIGN_KEY_CHECKS=0'];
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

    return [...$sql, 'SET FOREIGN_KEY_CHECKS=1'];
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
        'headers' => method_exists($mail, 'headers') ? $mail->headers()->text : [],
        'html' => (string) $mail->render(),
        'text' => (string) $markdown->renderText($mail->content()->markdown, $mail->buildViewData()),
    ];
}))->values()->all();

$jobs = fn (): array => collect(Queue::pushedJobs())->flatten(1)->pluck('job')
    ->filter(fn (object $job): bool => $job instanceof SendDripEmailJob)->values()->all();
$named = fn (SendDripEmailJob $job): array => [
    'class' => $job::class,
    'user' => $job->user->id,
    'at' => match (true) {
        $job instanceof SendAnnualRenewalEmailJob => $job->renewsAt->getTimestamp(),
        $job instanceof SendSubscriptionResumingEmailJob => $job->resumesAt->getTimestamp(),
        default => ($job->trialEndsAt ?? null)?->getTimestamp(),
    },
    'amount' => $job->amountInCents ?? null,
    'currency' => $job->currency ?? null,
    'subscription' => $job instanceof SendSubscriptionResumingEmailJob ? $job->subscription->stripe_id : null,
    'delay' => $job->delay instanceof DateTimeInterface ? (int) now()->diffInSeconds($job->delay) : (int) ($job->delay ?? 0),
    'queue' => $job->queue,
];

$kernel = app(HttpKernel::class);
$plans = Closure::bind(fn (): array => iterator_to_array($this->candidatePlans(), false), app(SubscribedPlan::class), SubscribedPlan::class);
$keys = array_column($plans(), 'stripe_lookup_key');
$day = 86400;

$scenarios = [];
for ($index = 0; $index < (int) ($argv[1] ?? 150); $index++) {
    DB::beginTransaction();
    Cache::flush();
    fake()->unique(true);
    $start = $maybe(6) ? Carbon::create(2028, 2, 26, mt_rand(0, 23), 30) : Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59));
    Carbon::setTestNow($start);
    $isDemo = $maybe(7);
    $email = $isDemo ? 'demo@whisper.money' : "reader{$index}@example.com";
    $user = User::factory()->onboarded()->create([
        'name' => $pick(['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Émile :date']),
        'email' => $email,
        'stripe_id' => $maybe(96) ? "cus_{$index}" : null,
        'locale' => $pick(['en', 'es', 'es', 'fr', null]),
        'format_locale' => $pick([null, 'en-US', 'es-ES', 'de-DE', 'pt-BR', 'en-GB']),
        'timezone' => $pick([null, 'UTC', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland', 'Mars/Phobos']),
        'deleted_at' => $maybe(3) ? now() : null,
        'trial_extended_at' => $maybe(20) ? now()->subYear() : null,
    ]);
    if ($maybe(5)) {
        SuppressedEmailAddress::factory()->create(['email' => $email]);
    }
    if ($maybe(20)) {
        UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_marketing' => false]);
    }
    if ($maybe(5)) {
        UserMailLog::query()->create(['user_id' => $user->id, 'email_type' => 'subscription_cancelled', 'email_identifier' => 'subscription_cancelled', 'sent_at' => now()->subYear()]);
    }

    $kind = $pick(['trial', 'trial', 'trial', 'yearly', 'yearly', 'yearly', 'paused', 'gone', 'gone']);
    // Some of everything the emails count.
    $ages = $kind === 'trial' && $maybe(75) ? [0, 1, 5, 20] : [0, 1, 20, 300, 358, 364, 365, 366, 400];
    $created = fn (): array => ['created_at' => now()->subDays($pick($ages)), 'user_id' => $user->id];
    if ($maybe(80)) {
        $accounts = Account::factory()->count(mt_rand(1, 3))->create(['user_id' => $user->id]);
        $accounts->each(fn (Account $account) => $maybe(20) && $account->forceFill(['archived_at' => now()])->saveQuietly());
        $category = Category::factory()->create(['user_id' => $user->id]);
        $synced = $maybe(80);
        $sorted = $maybe(65);
        $estimate = Label::factory()->estimate()->create(['user_id' => $user->id]);
        foreach ($maybe(85) ? range(1, $pick([1, 3, 5, 9])) : [] as $number) {
            $transaction = Transaction::withoutEvents(fn () => Transaction::factory()->create([
                ...$created(),
                'account_id' => $accounts->random()->id,
                'category_id' => $sorted && $maybe(60) ? $category->id : null,
                'source' => $synced ? $pick(['enablebanking', 'enablebanking', 'wise', 'manually_created']) : $pick(['manually_created', 'imported']),
                'deleted_at' => $maybe(10) ? now() : null,
            ]));
            if ($maybe(15)) {
                $transaction->labels()->attach($estimate);
            }
        }
        foreach ($maybe(50) ? range(1, mt_rand(1, 2)) : [] as $number) {
            BankingConnection::factory()->create(['user_id' => $user->id, 'status' => $pick(['active', 'active', 'expired', 'error'])]);
        }
        AutomationRule::factory()->count(mt_rand(0, 2))->create(['user_id' => $user->id]);
        foreach ($maybe(50) ? range(1, 2) : [] as $number) {
            Budget::withoutEvents(fn () => Budget::factory()->create(['user_id' => $user->id, 'archived_at' => $maybe(30) ? now() : null]));
            SavingsGoal::withoutEvents(fn () => SavingsGoal::factory()->create(['user_id' => $user->id, 'archived_at' => $maybe(30) ? now() : null]));
        }
        foreach ($maybe(50) ? range(1, mt_rand(1, 3)) : [] as $number) {
            $user->achievements()->create(['key' => "milestone_{$number}", 'achieved_on' => now()->subMonths($pick([0, 5, 11, 12, 13]))->startOfMonth()]);
        }
    }

    $subscriptionId = "sub_{$index}";
    $trialEnd = $kind === 'trial' ? now()->addDays(3)->addMinutes(mt_rand(-90, 90)) : null;
    $resumesAt = now()->addSeconds($pick([1, 2, 3, 3, 4]) * $day + $pick([-60, 0, 60]));
    $state = match ($kind) {
        'trial' => ['stripe_status' => 'trialing', 'trial_ends_at' => $trialEnd, 'ends_at' => $maybe(50) ? $trialEnd : null],
        'paused' => ['stripe_status' => $maybe(92) ? 'active' : 'past_due', 'pause_starts_at' => now()->subMonth(), 'pause_resumes_at' => $maybe(94) ? $resumesAt : null, 'ends_at' => $maybe(8) ? now()->addMonth() : null],
        default => ['stripe_status' => $maybe(85) ? 'active' : 'past_due', 'ends_at' => $maybe(12) ? now()->addDays(20) : null],
    };
    if ($maybe(95)) {
        $user->subscriptions()->create([
            'type' => 'default', 'stripe_id' => $subscriptionId, 'quantity' => 1,
            'stripe_price' => $maybe(90) ? 'price_'.$pick($keys) : 'price_unknown',
            'created_at' => now()->subDays($pick([12, 12, 400])),
            ...$state,
        ]);
    }
    $dripOn = $maybe(94);
    config(['mail.drip_emails_enabled' => $dripOn]);

    $renewsAt = now()->addDays(7)->addMinutes(mt_rand(-600, 600))->getTimestamp();
    $steps = [];
    $pending = [];
    $payloads = [];
    $rows = $snapshot();
    $run = function (array $step, Closure $act) use (&$steps, &$pending, $stripe, $jobs, $named, $mails, $user): void {
        Queue::fake();
        Mail::fake();
        $stripe->sent = [];
        // Cashier's webhook handler sets it for the whole process, and a queue worker is another.
        Stripe::setMaxNetworkRetries(0);
        $said = $act();
        $steps[] = [
            ...$step,
            'now' => now()->toIso8601String(),
            'said' => $said,
            'sent' => $stripe->sent,
            'pushed' => array_map($named, $jobs()),
            'mails' => $mails(),
            'logs' => UserMailLog::query()->where('user_id', $user->id)->orderBy('email_type')->orderBy('email_identifier')->get()
                ->map(fn (UserMailLog $log): array => ['email_type' => $log->email_type->value, 'email_identifier' => $log->email_identifier, 'sent_at' => $log->sent_at?->format('Y-m-d H:i:s')])->all(),
        ];
        foreach ($jobs() as $job) {
            $pending[] = ['due' => $job->delay instanceof DateTimeInterface ? $job->delay->getTimestamp() : now()->getTimestamp(), 'job' => serialize($job)];
        }
    };

    foreach (range(1, mt_rand(2, 4)) as $count) {
        $type = match (true) {
            // PHP answers an update about a deleted account with a 500, in a listener these emails have no part in.
            $maybe(8) => $pick([$user->deleted_at === null ? 'customer.subscription.updated' : 'charge.refunded', 'invoice.upcoming', 'customer.subscription.trial_will_end', 'charge.refunded']),
            $kind === 'trial' => 'customer.subscription.trial_will_end',
            $kind === 'yearly' => 'invoice.upcoming',
            $kind === 'gone' => 'customer.subscription.deleted',
            default => null,
        };
        if ($type !== null) {
            $customer = $maybe(94) ? "cus_{$index}" : $pick(['cus_unknown', null, '', 7]);
            $price = ['id' => 'price_1', 'currency' => $pick(['eur', 'eur', 'usd', 'gbp', 'jpy', 'brl', 'cop']), 'unit_amount' => $pick([599, 5394, 1234567, 599, 0, null])];
            if ($type === 'invoice.upcoming') {
                // The next year's.
                if ($count > 1 && $maybe(30)) {
                    $renewsAt += 365 * $day;
                }
                $line = fn (int $days, int $start): array => ['id' => 'il', 'object' => 'line_item', 'period' => ['start' => $start, 'end' => $start + $days * $day]];
                $object = [
                    'object' => 'invoice',
                    'customer' => $customer,
                    'amount_due' => $maybe(92) ? $pick([5394, 599, 1234567]) : $pick([0, -100]),
                    ...($maybe(94) ? ['currency' => $price['currency']] : []),
                    ...$pick([
                        ['parent' => ['subscription_details' => ['subscription' => $maybe(94) ? $subscriptionId : 'sub_other']]],
                        ['parent' => ['subscription_details' => ['subscription' => $subscriptionId]]],
                        ['subscription' => $subscriptionId], ['subscription' => null],
                    ]),
                    'lines' => ['data' => $pick([
                        [$line(365, $renewsAt)], [$line(365, $renewsAt)], [$line(366, $renewsAt)], [$line(10, now()->getTimestamp()), $line(365, $renewsAt)],
                        [[...$line(30, $renewsAt), 'price' => ['recurring' => ['interval' => 'year']]]], [[...$line(30, $renewsAt), 'plan' => ['interval' => 'year']]],
                        [[...$line(365, $renewsAt), 'price' => ['recurring' => ['interval' => 'month']]]], [$line(30, $renewsAt)], [],
                        [['plan' => ['interval' => 'year']]],
                    ])],
                ];
            } else {
                $deleted = $type === 'customer.subscription.deleted';
                // A later trial.
                if ($count > 1 && $trialEnd !== null && $maybe(25)) {
                    $trialEnd = $trialEnd->copy()->addDays(20);
                }
                $cancels = ! $deleted && ($state['ends_at'] ?? null) !== null ? $maybe(90) : $maybe(10);
                $object = [
                    'id' => $subscriptionId,
                    'object' => 'subscription',
                    'customer' => $customer,
                    'status' => $deleted ? 'canceled' : ($state['stripe_status'] ?? 'active'),
                    'cancel_at_period_end' => $user->deleted_at === null && $cancels,
                    'current_period_end' => $trialEnd?->getTimestamp(),
                    ...($maybe(94) ? ['trial_end' => $trialEnd?->getTimestamp() ?? now()->addDays(3)->getTimestamp()] : []),
                    'items' => ['object' => 'list', 'data' => $deleted || $type === 'customer.subscription.updated' || $maybe(80) ? [['id' => "si_{$index}", 'object' => 'subscription_item', 'quantity' => 1, 'price' => [...$price, 'product' => 'prod_pro']]] : []],
                    'metadata' => [],
                    ...($maybe(60) ? ['plan' => ['amount' => $pick([399, 0]), ...($maybe(70) ? ['currency' => 'usd'] : [])]] : []),
                ];
            }
            $body = json_encode(['object' => 'event', 'type' => $type, 'data' => ['object' => $object], ...($maybe(94) ? ['id' => "evt_{$index}_{$count}"] : [])], JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
            // The same webhook again.
            if ($payloads !== [] && $maybe(35)) {
                $body = $pick($payloads);
            }
            $payloads[] = $body;
            $run(['kind' => 'webhook', 'body' => $body], function () use ($kernel, $body): int {
                $request = Request::create('/stripe/webhook', 'POST', [], [], [], ['CONTENT_TYPE' => 'application/json; charset=utf-8'], $body);
                $response = $kernel->handle($request);
                $kernel->terminate($request, $response);

                return $response->getStatusCode();
            });
        }
        if ($kind === 'paused' || $maybe(5)) {
            $run(['kind' => 'command', 'command' => 'email:subscription-resuming'], function (): string {
                Artisan::call('email:subscription-resuming');

                return Artisan::output();
            });
        }

        // Time goes by, and the subscription may change before the emails are due.
        Carbon::setTestNow(now()->addSeconds($pick([30, 30, 3600, 3601, 7200, 7201, $day, 2 * $day])));
        if ($maybe(25)) {
            $change = $pick([
                ['ends_at' => null], ['stripe_status' => 'active', 'ends_at' => null], ['stripe_status' => 'canceled', 'ends_at' => now()->subMinute()->toDateTimeString()],
                ['ends_at' => now()->addDays(3)->toDateTimeString()], ['pause_starts_at' => null, 'pause_resumes_at' => null],
                ['pause_resumes_at' => now()->addDays(2)->toDateTimeString()],
            ]);
            DB::table('subscriptions')->where('stripe_id', $subscriptionId)->update($change);
            $set = collect($change)->map(fn (?string $value, string $column): string => $column.' = '.($value === null ? 'NULL' : "'{$value}'"))->implode(', ');
            $steps[] = ['kind' => 'change', 'now' => now()->toIso8601String(), 'sql' => ["UPDATE subscriptions SET {$set} WHERE stripe_id = '{$subscriptionId}'"]];
        }
        if ($maybe($kind === 'gone' ? 55 : 5)) {
            $emails = collect([$email, $email, strtoupper($email), 'nobody@example.com', 'not an email', ''])->shuffle()->take(mt_rand(1, 4))->implode($pick([',', ' , ']));
            $run(['kind' => 'command', 'command' => 'email:subscription-cancelled', 'emails' => $emails], function () use ($emails): string {
                Artisan::call('email:subscription-cancelled', ['emails' => $emails]);

                return Artisan::output();
            });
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
    }

    $scenarios[] = ['user' => $user->id, 'drip' => $dripOn, 'sql' => $rows, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
