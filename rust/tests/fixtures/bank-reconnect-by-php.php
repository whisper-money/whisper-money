<?php

/*
 * The reminders to reconnect a broken bank as PHP runs them over random users, for
 * `bank_reconnect_parity.rs`. Each scenario is a few users (a tricky name, a language, free,
 * subscribed or paused, a suppressed address, a shared account, deleted) with bank connections of
 * any provider that broke around the reminders' days, some still being retried, some replaced by a
 * fresh connection, some left halfway through a reconnect, some reminded already. The daily
 * `email:bank-reconnect` or the one-off backfill runs, dry or not; each job it queued then runs, with
 * the reader fixing or disconnecting a bank first now and then. Every step records the tables as they
 * were before it, what it queued, the mails it sent, the mail logs it left and what it printed.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/bank-reconnect-by-php.php \
 *         > rust/tests/fixtures/bank-reconnect-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\DripEmailType;
use App\Jobs\Drip\SendBankReconnectEmailJob;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Models\UserMailLog;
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
mt_srand(20261223);
fake()->seed(20261223);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$tables = ['users', 'user_settings', 'subscriptions', 'spaces', 'space_user', 'banking_connections', 'user_mail_logs', 'suppressed_email_addresses'];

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

$logs = fn (): array => UserMailLog::query()->get()
    ->map(fn (UserMailLog $log): array => [$log->user_id, $log->email_type->value, $log->email_identifier, $log->sent_at?->format('Y-m-d H:i:s')])
    ->sortBy(fn (array $log): string => implode('|', $log))->values()->all();

$pushed = fn (): array => Queue::pushed(SendBankReconnectEmailJob::class)
    ->map(fn (SendBankReconnectEmailJob $job): array => [
        'user' => $job->user->id,
        'steps' => collect($job->stepsByConnection)->sortKeys()->all(),
        'queue' => $job->queue,
    ])->all();

$markdown = app(Markdown::class);
$mails = fn (): array => Mail::queued(Mailable::class)->map(fn (Mailable $mail): array => $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown): array {
    $envelope = $mail->envelope();
    $html = $mail->render();

    return [
        'class' => $mail::class,
        'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
        'from' => [$envelope->from->address, $envelope->from->name],
        'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $envelope->replyTo),
        'subject' => $envelope->subject,
        'headers' => method_exists($mail, 'headers') ? $mail->headers()->text : [],
        'html' => (string) $html,
        'text' => (string) $markdown->renderText($mail->content()->markdown, $mail->buildViewData()),
    ];
}))->all();

$seedUser = function () use ($pick, $maybe): User {
    $user = User::factory()->create([
        'name' => $pick(['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'Émile :name :provider']),
        'email' => $maybe(6) ? $pick(['demo@whisper.money', 'Prensa@Whisper.money']) : 'reader'.mt_rand(1000, 9999999).'@example.test',
        'locale' => $pick(['en', 'es', 'fr', null]),
        'trial_ends_at' => $maybe(10) ? now()->addDays(5) : null,
    ]);
    $base = ['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_test'];
    match ($pick(['active', 'active', 'active', 'active', 'trialing', 'trialing', 'none', 'ended', 'paused', 'past_due'])) {
        'active' => $user->subscriptions()->create($base + ['stripe_status' => 'active']),
        'trialing' => $user->subscriptions()->create($base + ['stripe_status' => 'trialing', 'trial_ends_at' => now()->addDays(5)]),
        'ended' => $user->subscriptions()->create($base + ['stripe_status' => 'canceled', 'ends_at' => now()->subDays(3)]),
        'paused' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'pause_starts_at' => now()->subDay(), 'pause_resumes_at' => now()->addMonth()]),
        'past_due' => $user->subscriptions()->create($base + ['stripe_status' => 'past_due']),
        'none' => null,
    };
    if ($maybe(5)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }

    return $user;
};

$breakBank = function (User $user, string $bank) use ($pick, $maybe): void {
    $factory = BankingConnection::factory()->for($user);
    $factory = match ($pick(['enable', 'enable', 'enable', 'wise', 'indexa'])) {
        'wise' => $factory->wise(),
        'indexa' => $factory->indexaCapital(),
        default => $factory,
    };
    // Around both steps and the end of their windows, to the second now and then.
    $brokenAt = $maybe(25)
        ? now()->subDays($pick([3, 10, 17]))->addSeconds(mt_rand(-1, 1))
        : now()->subMinutes(mt_rand(2 * 1440, $pick([12, 20, 60]) * 1440));
    $state = $pick(['expired', 'expired', 'expired', 'revoked', 'errored', 'retrying', 'pending', 'fresh pending', 'active']);
    $connection = $factory->create([
        'aspsp_name' => $bank,
        'status' => match ($state) {
            'expired' => BankingConnectionStatus::Expired,
            'revoked' => BankingConnectionStatus::Revoked,
            'errored', 'retrying' => BankingConnectionStatus::Error,
            'pending', 'fresh pending' => BankingConnectionStatus::Pending,
            'active' => BankingConnectionStatus::Active,
        },
        'consecutive_sync_failures' => match ($state) {
            'errored' => mt_rand(3, 5),
            'retrying' => mt_rand(1, 2),
            default => 0,
        },
        'error_message' => $state === 'errored' && $maybe(50) ? 'Bank said no' : null,
        'valid_until' => $maybe(80) ? $brokenAt : now()->addDays(20),
    ]);
    // Past the model's own bookkeeping: a clock never started, or a reconnect left some time ago.
    DB::table('banking_connections')->where('id', $connection->id)->update([
        'broken_at' => $state === 'active' || $maybe(5) ? null : $brokenAt,
        'updated_at' => $state === 'fresh pending' ? now()->subMinutes(mt_rand(0, 5)) : now()->subMinutes(mt_rand(6, 5000)),
        'deleted_at' => $maybe(6) ? now()->subDay() : null,
        // Encrypted with PHP's key, which Rust's tests don't have.
        'api_token' => null,
        'api_secret' => null,
    ]);
    if ($maybe(12)) {
        $replacement = BankingConnection::factory()->for($user)->create(['aspsp_name' => $pick([$bank, mb_strtolower($bank)])]);
        if ($maybe(25)) {
            $replacement->delete();
        }
    }
    $connection->refresh();
    if ($maybe(25) && $connection->broken_at !== null) {
        UserMailLog::query()->create([
            'user_id' => $user->id,
            'email_type' => DripEmailType::BankReconnect,
            'email_identifier' => SendBankReconnectEmailJob::identifierFor($connection, $pick([3, 10])),
            'sent_at' => now()->subDays(1),
        ]);
    }
};

/** What the reader does between the queueing and the send. */
$changeSomething = function (User $user) use ($pick): void {
    $connections = BankingConnection::query()->where('user_id', $user->id)->get();
    match ($pick(['reconnect one', 'reconnect all', 'disconnect one', 'start one', 'cancel', 'suppress'])) {
        'reconnect one' => $connections->first()?->update(['status' => BankingConnectionStatus::Active]),
        'reconnect all' => $connections->each->update(['status' => BankingConnectionStatus::Active]),
        'disconnect one' => $connections->first()?->delete(),
        'start one' => $connections->first()?->update(['status' => BankingConnectionStatus::Pending]),
        'cancel' => $user->subscriptions()->update(['stripe_status' => 'canceled', 'ends_at' => now()->subMinute()]),
        'suppress' => SuppressedEmailAddress::query()->firstOrCreate(['email' => $user->email], SuppressedEmailAddress::factory()->raw(['email' => $user->email])),
    };
};

$scenarios = [];
foreach (range(1, 90) as $index) {
    DB::beginTransaction();
    Carbon::setTestNow(Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28), 9, 52, mt_rand(0, 59), 'Europe/Madrid')->utc());
    foreach (range(1, mt_rand(1, 3)) as $ignored) {
        $user = $seedUser();
        $banks = ['BBVA', 'Banco Santander', 'Crédit Agricole', 'N26 & Co', 'Revolut <Ltd>', 'ING'];
        shuffle($banks);
        foreach (array_slice($banks, 0, mt_rand(1, 3)) as $bank) {
            $breakBank($user, $bank);
        }
        if ($maybe(5)) {
            $user->forceFill(['deleted_at' => now()])->saveQuietly();
        }
    }
    $dripOn = $maybe(95);
    config(['mail.drip_emails_enabled' => $dripOn]);

    $steps = [];
    $command = $pick(['email:bank-reconnect', 'email:bank-reconnect', 'email:bank-reconnect-backfill']);
    $lines = $command === 'email:bank-reconnect' ? [$command, $command] : [$command.' --dry-run', $command, $command];
    foreach ($lines as $line) {
        Mail::fake();
        Queue::fake();
        Notification::fake();
        $before = $snapshot();
        Artisan::call($line);
        $jobs = Queue::pushed(SendBankReconnectEmailJob::class);
        $steps[] = ['command' => $line, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before,
            'pushed' => $pushed(), 'mails' => [], 'logs' => $logs(), 'output' => Artisan::output()];
        foreach ($jobs as $job) {
            if ($maybe(25)) {
                $changeSomething($job->user);
            }
            Mail::fake();
            Queue::fake();
            $before = $snapshot();
            app()->call([unserialize(serialize($job)), 'handle']);
            $steps[] = ['command' => null, 'user' => $job->user->id, 'steps' => $job->stepsByConnection,
                'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before,
                'pushed' => $pushed(), 'mails' => $mails(), 'logs' => $logs(), 'output' => null];
        }
    }
    // A step that starts from the rows of the one before it records none.
    foreach (array_reverse(array_keys($steps)) as $at) {
        if ($at > 0 && $steps[$at]['sql'] === $steps[$at - 1]['sql']) {
            $steps[$at]['sql'] = null;
        }
    }
    $scenarios[] = $steps;
    DB::rollBack();
}

echo json_encode($scenarios, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
