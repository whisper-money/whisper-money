<?php

/*
 * The onboarding drip campaign and the paywall follow-up as PHP runs them over random users, for
 * `drip_parity.rs`. Each scenario is a user (a tricky name, a language, onboarded or not, the
 * paywall seen or not, free, subscribed, paused, trialing or cancelled, real movements, only
 * onboarding estimates or none, "product news" off, a suppressed address, the shared demo account,
 * mail logs already there, a nudge in the last days) who signs up at a random instant. Then time
 * goes by: each job the sign-up queued runs when it is due, with the reader doing things in between
 * (finishing onboarding, importing, subscribing, switching the news off, getting deleted), then the
 * paywall follow-up's morning run and, now and then, `email:test-scheduled-drip`. Every step records
 * the tables as they were before it (so Rust starts from the same rows), what it queued (job, delay,
 * queue), the mails it sent (recipient, sender, reply-to, subject, headers, HTML and text) and the
 * mail logs it left. Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/drip-by-php.php > rust/tests/fixtures/drip-by-php.json
 */

use App\Enums\DripEmailType;
use App\Jobs\Drip\SendPromoCodeEmailJob;
use App\Models\Label;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserMailLog;
use App\Models\UserSetting;
use Illuminate\Auth\Events\Registered;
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
mt_srand(20261219);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

/**
 * The tables the drip reads, dumped whole before every step: each scenario starts empty and rolls
 * back. The accounts and categories its transactions point at are left out: nothing reads them.
 */
$tables = ['users', 'user_settings', 'subscriptions', 'subscription_items', 'spaces', 'space_user', 'labels',
    'transactions', 'label_transaction', 'user_mail_logs', 'suppressed_email_addresses'];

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
            $jobs[] = ['class' => $class, 'user' => $job->user->id, 'delay' => $delay, 'queue' => $entry['queue'] ?? $job->queue];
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
$seedUser = function (Carbon $signedUpAt) use ($pick, $maybe): User {
    $names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b', 'Back\\slash', 'Émile :name'];
    $attributes = [
        'name' => $pick($names),
        // The shared accounts, one in another case: the collation still matches it.
        'email' => $maybe(10) ? $pick(['demo@whisper.money', 'prensa@whisper.money', 'Demo@Whisper.money']) : 'reader'.mt_rand(1000, 99999).'@example.test',
        'locale' => $pick(['en', 'es', 'fr', null]),
        'created_at' => $signedUpAt,
        'updated_at' => $signedUpAt,
        'paywall_seen_at' => $maybe(65) ? $signedUpAt->copy()->addMinutes(mt_rand(5, 600)) : null,
        'onboarded_at' => $maybe(65) ? $signedUpAt->copy()->addMinutes(mt_rand(5, 2000)) : null,
        'trial_ends_at' => $maybe(10) ? $signedUpAt->copy()->addDays(mt_rand(-3, 20)) : null,
    ];
    $user = User::factory()->create($attributes);

    if ($maybe(25)) {
        UserSetting::factory()->for($user)->create(['notify_marketing' => $maybe(50)]);
    }
    if ($maybe(10)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }

    return $user;
};

$giveTransactions = function (User $user, string $kind): void {
    if ($kind === 'none') {
        return;
    }
    if ($kind === 'estimates' || $kind === 'both') {
        $label = Label::factory()->for($user)->estimate()->create();
        Transaction::factory()->for($user)->count(mt_rand(1, 3))->create()
            ->each(fn (Transaction $transaction) => $transaction->labels()->attach($label));
    }
    if ($kind === 'real' || $kind === 'both') {
        Transaction::factory()->for($user)->create();
    }
    if ($kind === 'deleted') {
        Transaction::factory()->for($user)->create()->delete();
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

/** Something the reader does between two steps. */
$changeSomething = function (User $user) use ($pick, $maybe, $giveTransactions, $subscribe): void {
    switch ($pick(['onboard', 'import', 'estimates', 'subscribe', 'news', 'nudge', 'delete', 'nothing', 'nothing'])) {
        case 'onboard':
            $user->forceFill(['onboarded_at' => now()->subMinutes(mt_rand(1, 300))])->saveQuietly();
            break;
        case 'import':
            $giveTransactions($user, 'real');
            break;
        case 'estimates':
            $giveTransactions($user, 'estimates');
            break;
        case 'subscribe':
            $subscribe($user, $pick(['active', 'paused', 'grace', 'ended']));
            break;
        case 'news':
            UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_marketing' => $maybe(40)]);
            break;
        case 'nudge':
            UserMailLog::query()->create([
                'user_id' => $user->id,
                'email_type' => $pick([DripEmailType::InactiveNoBank, DripEmailType::MonthlySummaryReminder, DripEmailType::InactiveBanked]),
                'email_identifier' => 'nudge-'.mt_rand(),
                'sent_at' => now()->subDays(mt_rand(0, 8)),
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

$scenarios = [];
foreach (range(1, 80) as $index) {
    DB::beginTransaction();
    $signedUpAt = Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59));
    Carbon::setTestNow($signedUpAt);
    $user = $seedUser($signedUpAt);
    // Most readers are drawn at random; some are made to fit an email, so every one gets sent.
    $archetype = $pick(['random', 'random', 'stuck at the paywall', 'importer', 'estimates only']);
    if ($archetype !== 'random') {
        $user->forceFill([
            'onboarded_at' => $signedUpAt->copy()->addMinutes(mt_rand(10, 600)),
            'paywall_seen_at' => $archetype === 'stuck at the paywall' || $maybe(50) ? $signedUpAt->copy()->addMinutes(mt_rand(5, 9)) : null,
        ])->saveQuietly();
    }
    $giveTransactions($user, match ($archetype) {
        'importer' => $pick(['real', 'both']),
        'estimates only' => 'estimates',
        'stuck at the paywall' => $pick(['none', 'real']),
        default => $pick(['none', 'none', 'estimates', 'real', 'both', 'deleted']),
    });
    if ($archetype === 'random' || $maybe(15)) {
        $subscribe($user, $pick(['none', 'none', 'none', 'active', 'trialing', 'grace', 'ended', 'paused', 'past_due']));
    }
    foreach (range(1, mt_rand(0, 2)) as $ignored) {
        if ($maybe(40)) {
            $type = $pick([DripEmailType::Welcome, DripEmailType::Feedback, DripEmailType::ImportHelp, DripEmailType::PaywallFollowUp, DripEmailType::InactiveNoBank]);
            // A one-per-user email logs its type as the identifier; a nudge, its episode.
            UserMailLog::query()->firstOrCreate([
                'user_id' => $user->id,
                'email_type' => $type,
                'email_identifier' => $type === DripEmailType::InactiveNoBank ? now()->subDays(8)->toDateString() : $type->value,
            ], ['sent_at' => now()->subDays(mt_rand(0, 8))]);
        }
    }
    $dripOn = $maybe(90);
    config(['mail.drip_emails_enabled' => $dripOn]);

    $steps = [];
    // Signing up.
    Queue::fake();
    Mail::fake();
    Notification::fake();
    $before = $snapshot();
    event(new Registered($user));
    $queued = $pushed();
    $steps[] = ['kind' => 'registered', 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $queued, 'mails' => [], 'logs' => $logs($user->id)];

    $toRun = collect(Queue::pushedJobs())->flatten(1)->pluck('job')
        ->sortBy(fn (object $job): int => $job->delay instanceof DateTimeInterface ? $job->delay->getTimestamp() : 0)->values();
    foreach ($toRun as $job) {
        Carbon::setTestNow($job->delay);
        if ($maybe(60)) {
            $changeSomething(User::withTrashed()->find($user->id) ?? $user);
        }
        Mail::fake();
        Queue::fake();
        $before = $snapshot();
        $runJob($job);
        $steps[] = ['kind' => 'job', 'job' => $job::class, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => $mails(), 'logs' => $logs($user->id)];
    }

    // The paywall follow-up's morning run, the day after onboarding or on another day.
    $onboardedAt = DB::table('users')->where('id', $user->id)->value('onboarded_at');
    $morning = ($onboardedAt && $maybe(85) ? Carbon::parse($onboardedAt)->addDay() : now()->addDays(mt_rand(0, 3)))
        ->setTimezone('Europe/Madrid')->setTime(10, 0)->utc();
    // Each step starts from the rows recorded before it, so the run may come before the last job.
    Carbon::setTestNow($morning);
    if ($maybe(30)) {
        $changeSomething(User::withTrashed()->find($user->id) ?? $user);
    }
    // Onboarded on a midnight edge: the first or last second of yesterday, or of the days around it.
    if ($maybe(35)) {
        $day = $morning->copy()->startOfDay()->subDays(mt_rand(0, 2));
        DB::table('users')->where('id', $user->id)->update(['onboarded_at' => $maybe(50) ? $day : $day->copy()->endOfDay()->startOfSecond()]);
    }
    Mail::fake();
    Queue::fake();
    $before = $snapshot();
    Artisan::call('email:paywall-follow-up');
    $paywallJobs = collect(Queue::pushedJobs())->flatten(1)->pluck('job');
    $steps[] = ['kind' => 'command', 'command' => 'email:paywall-follow-up', 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => [], 'logs' => $logs($user->id), 'output' => Artisan::output()];
    foreach ($paywallJobs as $job) {
        Mail::fake();
        Queue::fake();
        $before = $snapshot();
        $runJob($job);
        $steps[] = ['kind' => 'job', 'job' => $job::class, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => $mails(), 'logs' => $logs($user->id)];
    }

    // Trying the campaign by hand, now and then, with or without --force.
    if ($maybe(40)) {
        $force = $maybe(50);
        $email = $maybe(85) ? DB::table('users')->where('id', $user->id)->value('email') : 'nobody@example.test';
        Mail::fake();
        Queue::fake();
        $before = $snapshot();
        $exit = Artisan::call('email:test-scheduled-drip', ['email' => $email, '--force' => $force]);
        $steps[] = ['kind' => 'command', 'command' => 'email:test-scheduled-drip', 'email' => $email, 'force' => $force, 'exit' => $exit, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => [], 'logs' => $logs($user->id), 'output' => Artisan::output()];
        $promo = collect(Queue::pushedJobs())->flatten(1)->pluck('job')->first(fn (object $job): bool => $job::class === SendPromoCodeEmailJob::class);
        if ($promo) {
            Carbon::setTestNow($promo->delay);
            if ($maybe(50)) {
                $changeSomething(User::withTrashed()->find($user->id) ?? $user);
            }
            Mail::fake();
            Queue::fake();
            $before = $snapshot();
            $runJob($promo);
            $steps[] = ['kind' => 'job', 'job' => $promo::class, 'now' => now()->toIso8601String(), 'drip' => $dripOn, 'sql' => $before, 'pushed' => $pushed(), 'mails' => $mails(), 'logs' => $logs($user->id)];
        }
    }

    $scenarios[] = ['user' => $user->id, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
