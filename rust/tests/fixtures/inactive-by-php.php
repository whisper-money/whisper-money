<?php

/*
 * The inactive readers' emails and the bank consent warning as PHP runs them over random users,
 * for `inactive_parity.rs`. Each scenario is a user (a tricky name, a language, a timezone, a
 * currency, onboarded or not, no bank, bank connections of any provider, status, consent window
 * or soft-deleted, free, on a generic trial or on any kind of plan, the reminder or the news
 * switched off, a suppressed address, a shared account, mail logs and nudges already there, bank
 * rows synced before and after the last visit, split, deleted or uncategorized, and spending this
 * month and last) whose last visit falls around a week or two before a random morning. That
 * morning the scheduler runs `email:inactive-no-bank` (09:45 Madrid), `email:inactive-banked`
 * (09:47) and `email:connection-expiring` (09:50); each job one of them queued then runs, with the
 * reader doing something first now and then (coming back, connecting or dropping a bank, renewing
 * the consent, switching the reminder off, cancelling, a sync), and a command may run again the
 * same morning. Every step records the tables as they were before it (so Rust starts from the same
 * rows), what it queued (job, episode or connection, queue), the mails it sent (recipient, sender,
 * reply-to, subject, headers, HTML and text), the mail logs it left and the command's output;
 * a step that starts from the same rows as the one before it records `null` instead.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/inactive-by-php.php > rust/tests/fixtures/inactive-by-php.json
 */

use App\Enums\DripEmailType;
use App\Enums\TransactionSource;
use App\Jobs\Drip\SendInactiveNoBankEmailJob;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\Category;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserMailLog;
use App\Models\UserSetting;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'subscriptions.enabled' => true,
    'mail.drip_emails_enabled' => true,
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
    'app.demo.email' => 'demo@whisper.money',
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
Http::fake(['*' => Http::response([], 404)]);
mt_srand(20261220);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

/** The tables these emails read, dumped whole before every step: each scenario starts empty and rolls back. */
$tables = ['users', 'user_settings', 'subscriptions', 'subscription_items', 'spaces', 'space_user', 'banking_connections',
    'accounts', 'categories', 'transactions', 'user_mail_logs', 'suppressed_email_addresses'];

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

$logs = fn (string $userId): array => UserMailLog::query()->where('user_id', $userId)
    ->orderBy('email_type')->orderBy('email_identifier')->get()
    ->map(fn (UserMailLog $log): array => [
        'email_type' => $log->email_type->value,
        'email_identifier' => $log->email_identifier,
        'sent_at' => $log->sent_at?->format('Y-m-d H:i:s'),
    ])->all();

/** What the queue fake holds, in push order: class, the delay in seconds from now, the queue. */
$pushed = function (): array {
    $jobs = [];
    foreach (Queue::pushedJobs() as $class => $entries) {
        foreach ($entries as $entry) {
            $job = $entry['job'];
            $delay = $job->delay instanceof DateTimeInterface ? (int) now()->diffInSeconds($job->delay) : (int) ($job->delay ?? 0);
            $jobs[] = ['class' => $class, 'user' => $job->user->id, 'dormant_on' => $job->dormantOn ?? null,
                'connection' => isset($job->bankingConnection) ? $job->bankingConnection->id : null,
                'delay' => $delay, 'queue' => $entry['queue'] ?? $job->queue];
        }
    }

    return $jobs;
};

$markdown = app(Markdown::class);
$mails = function () use ($markdown): array {
    $sent = [];
    foreach (Mail::queued(Mailable::class) as $mail) {
        /** @var Mailable $mail */
        $sent[] = $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown): array {
            $headers = method_exists($mail, 'headers') ? $mail->headers()->text : [];
            $envelope = $mail->envelope();
            $content = $mail->content();
            $html = $mail->render();
            ksort($headers);

            return [
                'class' => $mail::class,
                'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
                'from' => [$envelope->from->address, $envelope->from->name],
                'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $envelope->replyTo),
                'subject' => $envelope->subject,
                'headers' => $headers,
                'html' => (string) $html,
                'text' => (string) $markdown->renderText($content->markdown, $mail->buildViewData()),
            ];
        });
    }

    return $sent;
};

/** A user as a scenario wants them, written in the empty tables. */
$seedUser = function (Carbon $lastActiveAt) use ($pick, $maybe): User {
    $names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b', 'Back\\slash', 'Émile :name'];
    $createdAt = $lastActiveAt->copy()->subDays(mt_rand(1, 400));
    $user = User::factory()->create([
        'name' => $pick($names),
        // The shared accounts, one in another case: the collation still matches it.
        'email' => $maybe(8) ? $pick(['demo@whisper.money', 'prensa@whisper.money', 'Prensa@Whisper.money']) : 'reader'.mt_rand(1000, 99999).'@Example.test',
        'locale' => $pick(['en', 'es', 'fr', null]),
        'timezone' => $pick([null, 'UTC', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland', 'Not/AZone']),
        'currency_code' => $pick(['EUR', 'USD']),
        'created_at' => $createdAt,
        'updated_at' => $createdAt,
        'onboarded_at' => $maybe(90) ? $createdAt->copy()->addMinutes(mt_rand(5, 600)) : null,
        'last_active_at' => $maybe(95) ? $lastActiveAt : null,
        'trial_ends_at' => $maybe(10) ? $lastActiveAt->copy()->addDays(mt_rand(5, 30)) : null,
        // Some left before the morning came.
        'deleted_at' => $maybe(5) ? $lastActiveAt->copy()->addDay() : null,
    ]);

    if ($maybe(40)) {
        UserSetting::factory()->for($user)->create(['notify_marketing' => $maybe(70), 'notify_on_inactive_no_bank' => $maybe(70)]);
    }
    if ($maybe(8)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }

    return $user;
};

/** A bank connection, mostly an Enable Banking one whose consent runs out around the coming week. */
$connectBank = function (User $user) use ($pick, $maybe): BankingConnection {
    $factory = BankingConnection::factory()->for($user);
    $factory = match ($pick(['enable', 'enable', 'enable', 'enable', 'wise', 'expired', 'revoked', 'pending'])) {
        'wise' => $factory->wise(),
        'expired' => $factory->expired(),
        'revoked' => $factory->revoked(),
        'pending' => $factory->pending(),
        default => $factory,
    };
    $validUntil = match ($pick(['window', 'window', 'window', 'edge', 'far', 'past', 'none'])) {
        'window' => now()->addMinutes(mt_rand(1, 7 * 24 * 60 - 1)),
        'edge' => now()->addDays(7)->addSeconds(mt_rand(-2, 2)),
        'far' => now()->addDays(mt_rand(8, 90)),
        'past' => now()->subMinutes(mt_rand(1, 3000)),
        'none' => null,
    };
    $connection = $factory->create(['valid_until' => $validUntil, 'aspsp_name' => $pick(['BBVA', 'Banco Santander', 'Crédit Agricole', 'N26 & Co', 'Revolut <Ltd>'])]);
    if ($maybe(10)) {
        $connection->delete();
    }

    return $connection;
};

/** Rows: synced in before and after the last visit, some split, deleted or uncategorized, and spending this month and last. */
$giveTransactions = function (User $user, ?Carbon $lastActiveAt) use ($pick, $maybe): void {
    $account = Account::factory()->for($user)->create(['currency_code' => $user->currency_code]);
    $categories = Category::factory()->for($user)->count(2)->create(['type' => 'expense'])
        ->push(Category::factory()->for($user)->create());
    $since = $lastActiveAt ?? now()->subDays(14);
    // Now and then every row of this month has its twin in the last one: spending about the same.
    $mirrored = $maybe(40);
    foreach (range(1, mt_rand(0, 16)) as $ignored) {
        $createdAt = $maybe(70) ? $since->copy()->addMinutes(mt_rand(0, 14 * 24 * 60)) : $since->copy()->subMinutes(mt_rand(1, 3000));
        if ($createdAt->greaterThan(now())) {
            $createdAt = now()->subMinute();
        }
        $local = now($user->localTimezone());
        $day = $pick(['this month', 'last month', 'last month', 'earlier']);
        $date = match ($day) {
            'this month' => $local->copy()->startOfMonth()->addDays(mt_rand(0, max(0, $local->day - 1))),
            'last month' => $local->copy()->subMonthNoOverflow()->startOfMonth()->addDays(mt_rand(0, 30)),
            default => $local->copy()->subMonths(3),
        };
        $transaction = Transaction::factory()->for($user)->create([
            'account_id' => $account->id,
            'category_id' => $maybe(70) ? $pick($categories->all())->id : null,
            'currency_code' => $user->currency_code,
            // Short, so the fixture stays small: nothing here reads them.
            'description' => 'Row '.mt_rand(1, 999),
            'notes' => null,
            'amount' => $maybe(80) ? -mt_rand(100, 90000) : mt_rand(100, 90000),
            'transaction_date' => $date->toDateString(),
            'source' => $pick([TransactionSource::EnableBanking, TransactionSource::EnableBanking, TransactionSource::Wise, TransactionSource::ManuallyCreated, TransactionSource::Imported]),
            'created_at' => $createdAt,
            'updated_at' => $createdAt,
        ]);
        if ($mirrored && $day !== 'earlier') {
            $twin = $day === 'this month' ? $date->copy()->subMonthNoOverflow() : $local->copy()->startOfMonth()->addDays(mt_rand(0, max(0, $local->day - 1)));
            $transaction->replicate()->fill(['transaction_date' => $twin->toDateString(), 'amount' => $transaction->amount + $pick([0, 0, -1, 1])])->save();
        }
        if ($maybe(8)) {
            Transaction::factory()->for($user)->create([
                'account_id' => $account->id, 'currency_code' => $user->currency_code, 'split_parent_id' => $transaction->id,
                'description' => 'Split '.mt_rand(1, 999), 'notes' => null,
                'amount' => -mt_rand(100, 5000), 'transaction_date' => $transaction->transaction_date, 'category_id' => null,
                'source' => TransactionSource::EnableBanking, 'created_at' => $createdAt, 'updated_at' => $createdAt,
            ]);
        }
        if ($maybe(8)) {
            $transaction->delete();
        }
    }
};

$subscribe = function (User $user, string $plan): void {
    $base = ['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_test'];
    match ($plan) {
        'active' => $user->subscriptions()->create($base + ['stripe_status' => 'active']),
        'trialing' => $user->subscriptions()->create($base + ['stripe_status' => 'trialing', 'trial_ends_at' => now()->addDays(5)]),
        'grace' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'ends_at' => now()->addDays(3)]),
        'ended' => $user->subscriptions()->create($base + ['stripe_status' => 'canceled', 'ends_at' => now()->subDays(3)]),
        'paused' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'pause_starts_at' => now()->subDay(), 'pause_resumes_at' => now()->addMonth()]),
        'past_due' => $user->subscriptions()->create($base + ['stripe_status' => 'past_due']),
        default => null,
    };
};

/** Something the reader does between the queueing and the send. */
$changeSomething = function (User $user) use ($pick, $maybe, $connectBank): void {
    switch ($pick(['come back', 'connect', 'disconnect', 'renew', 'reminder', 'news', 'cancel', 'sync', 'nudge', 'delete', 'nothing', 'nothing'])) {
        case 'come back':
            $user->forceFill(['last_active_at' => now()->subMinutes(mt_rand(0, 20))])->saveQuietly();
            break;
        case 'connect':
            $connectBank($user);
            break;
        case 'disconnect':
            BankingConnection::query()->where('user_id', $user->id)->get()->each->delete();
            break;
        case 'renew':
            BankingConnection::query()->where('user_id', $user->id)->update(['valid_until' => now()->addDays(90)]);
            break;
        case 'reminder':
            UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_on_inactive_no_bank' => $maybe(30)]);
            break;
        case 'news':
            UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_marketing' => $maybe(30)]);
            break;
        case 'cancel':
            $user->subscriptions()->update(['stripe_status' => 'canceled', 'ends_at' => now()->subMinute()]);
            break;
        case 'sync':
            Transaction::factory()->for($user)->create([
                'account_id' => Account::factory()->for($user)->create(['currency_code' => $user->currency_code])->id,
                'currency_code' => $user->currency_code, 'category_id' => null, 'amount' => -mt_rand(100, 9000),
                'transaction_date' => now()->toDateString(), 'source' => TransactionSource::EnableBanking,
            ]);
            break;
        case 'nudge':
            UserMailLog::query()->create([
                'user_id' => $user->id,
                'email_type' => $pick([DripEmailType::MonthlySummaryReminder, DripEmailType::InactiveNoBank, DripEmailType::InactiveBanked]),
                'email_identifier' => 'nudge-'.mt_rand(),
                'sent_at' => now()->subDays(mt_rand(0, 7)),
            ]);
            break;
        case 'delete':
            if ($maybe(30)) {
                $user->forceFill(['deleted_at' => now()])->saveQuietly();
            }
            break;
    }
};

/** Runs one queued job as the worker would: models read again, then `handle()`. */
$runJob = function (object $job): void {
    $restored = unserialize(serialize($job));
    app()->call([$restored, 'handle']);
};

$commands = [
    ['email:inactive-no-bank', 45],
    ['email:inactive-banked', 47],
    ['email:connection-expiring', 50],
];

$scenarios = [];
foreach (range(1, 200) as $index) {
    DB::beginTransaction();
    // A morning in 2026, and a last visit a week or two before it, give or take a day.
    // Mostly late enough in the month for the spending comparison, the 31st included.
    $morning = Carbon::create(2026, mt_rand(1, 12), 1, 9, 40, 0, 'Europe/Madrid');
    // The 6th to the 8th often, around the first day the comparison is made.
    $morning = $morning->setDay($maybe(25) ? mt_rand(6, 8) : ($maybe(75) ? mt_rand(9, $morning->daysInMonth) : mt_rand(1, 5)))->utc();
    $archetype = $pick(['no bank', 'no bank', 'banked', 'banked', 'banked', 'expiring', 'random']);
    $daysAway = match ($archetype) {
        'no bank' => 7,
        'banked' => 14,
        'expiring' => mt_rand(0, 3),
        default => $pick([6, 7, 8, 13, 14, 15]),
    };
    // Any time of that day, its first and last second included.
    $lastDay = $morning->copy()->subDays($daysAway)->startOfDay();
    $lastActiveAt = match ($pick(['any', 'any', 'start', 'end'])) {
        'start' => $lastDay,
        'end' => $lastDay->copy()->endOfDay()->startOfSecond(),
        default => $lastDay->copy()->addSeconds(mt_rand(0, 86399)),
    };
    Carbon::setTestNow($lastActiveAt);
    $user = $seedUser($lastActiveAt);
    Carbon::setTestNow($morning);
    $banks = match ($archetype) {
        'no bank' => $maybe(15) ? 1 : 0,
        'banked', 'expiring' => mt_rand(1, 2),
        default => mt_rand(0, 2),
    };
    for ($connected = 0; $connected < $banks; $connected++) {
        $connectBank($user);
    }
    $giveTransactions($user, $user->last_active_at);
    $subscribe($user, $archetype === 'banked' && $maybe(70)
        ? $pick(['active', 'trialing'])
        : $pick(['none', 'none', 'active', 'trialing', 'grace', 'ended', 'paused', 'past_due']));
    if ($maybe(30)) {
        $dormantOn = $lastDay->toDateString();
        $type = $pick([DripEmailType::InactiveNoBank, DripEmailType::InactiveBanked, DripEmailType::MonthlySummaryReminder, DripEmailType::ConnectionExpiring]);
        UserMailLog::query()->firstOrCreate([
            'user_id' => $user->id,
            'email_type' => $type,
            // The same episode, an earlier one, or a nudge with its own key.
            'email_identifier' => $maybe(50) ? $dormantOn : $morning->copy()->subDays(mt_rand(15, 60))->toDateString(),
        ], ['sent_at' => $morning->copy()->subDays(mt_rand(0, 9))]);
    }
    $dripOn = $maybe(92);
    config(['mail.drip_emails_enabled' => $dripOn]);

    $steps = [];
    foreach ($commands as [$command, $minute]) {
        Carbon::setTestNow($morning->copy()->setTimezone('Europe/Madrid')->setTime(9, $minute)->utc());
        foreach (range(1, $maybe(20) ? 2 : 1) as $ignored) {
            Mail::fake();
            Queue::fake();
            Notification::fake();
            $before = $snapshot();
            Artisan::call($command);
            $jobs = collect(Queue::pushedJobs())->flatten(1)->pluck('job');
            $steps[] = ['kind' => 'command', 'command' => $command, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => [], 'logs' => $logs($user->id), 'output' => Artisan::output()];
            foreach ($jobs as $job) {
                if ($maybe(35)) {
                    $changeSomething(User::withTrashed()->find($user->id) ?? $user);
                }
                // Connecting a bank is what the no-bank email asks for, so readers often do.
                if ($job instanceof SendInactiveNoBankEmailJob && $maybe(25)) {
                    $connectBank($user);
                }
                Mail::fake();
                Queue::fake();
                $before = $snapshot();
                $runJob($job);
                $steps[] = ['kind' => 'job', 'job' => $job::class, 'dormant_on' => $job->dormantOn ?? null,
                    'connection' => isset($job->bankingConnection) ? $job->bankingConnection->id : null,
                    'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => $mails(), 'logs' => $logs($user->id)];
            }
        }
    }

    // A step whose rows are the previous step's records none: the fixture stays a manageable size.
    foreach (array_reverse(array_keys($steps)) as $at) {
        if ($at > 0 && $steps[$at]['sql'] === $steps[$at - 1]['sql']) {
            $steps[$at]['sql'] = null;
        }
    }
    $scenarios[] = ['user' => $user->id, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
