<?php

/*
 * The day's medal email as PHP sends it over random readers, for `achievements_email_parity.rs`.
 * Each scenario is a reader (a tricky name, a language, a region, a currency with or without a
 * ladder, on the paid plan or not, achievement emails on, off or never set, a suppressed address)
 * with a few medals. Then time goes by, an hour to a few days at a time, and each step is one of:
 *
 * - `job`: `SendAchievementsEmailJob` runs for some of the medals, now and then with one that is
 *   gone, while the faked browser draws the cards or fails to;
 * - `visit`: a visit run crosses a rung and `Awarder::awardVisitRuns()` records it, queueing the
 *   job or not.
 *
 * Between steps the reader may switch the emails off or on, lose a medal or get their address
 * suppressed. Every step records the tables as they were before it, so Rust starts from the same
 * rows, and what it did: the jobs queued (with the keys of the medals they name), the mails queued
 * (recipient, sender, subject, the unsubscribe headers, the pictures they carry, HTML and text), the
 * mail logs, the medals and the cards on the disk. Regenerate from the repository root, against a migrated scratch
 * database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/achievements-email-by-php.php > rust/tests/fixtures/achievements-email-by-php.json
 */

use App\Jobs\Drip\SendAchievementsEmailJob;
use App\Mail\Drip\AchievementsEmail;
use App\Models\Achievement;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Models\UserMailLog;
use App\Models\UserSetting;
use App\Services\Achievements\Awarder;
use App\Services\Achievements\CardRenderer;
use App\Services\Achievements\Catalog;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Process\PendingProcess;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Process;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Facades\Storage;
use Illuminate\Support\Facades\URL;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'subscriptions.enabled' => true,
    'mail.drip_emails_enabled' => true,
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261219);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

/** The tables a step reads or writes, dumped whole before it: each scenario starts empty and rolls back. */
$tables = ['users', 'user_settings', 'suppressed_email_addresses', 'subscriptions', 'subscription_items', 'spaces',
    'space_user', 'achievements', 'user_mail_logs'];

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

/** The medals, as keys and the day each was earned. */
$medals = fn (string $userId): array => Achievement::query()->where('user_id', $userId)->orderBy('key')->get()
    ->map(fn (Achievement $achievement): array => [$achievement->key, $achievement->achieved_on->toDateString()])->all();

/** What the queue fake holds: the jobs, with the keys of the medals they name. */
$pushed = function (): array {
    $jobs = [];
    foreach (Queue::pushed(SendAchievementsEmailJob::class) as $job) {
        $keys = Achievement::query()->whereIn('id', $job->achievementIds)->orderBy('key')->pluck('key')->all();
        $jobs[] = ['user' => $job->user->id, 'medals' => $keys, 'queue' => $job->queue];
    }

    return $jobs;
};

$markdown = app(Markdown::class);
$mails = function () use ($markdown): array {
    $sent = [];
    foreach (Mail::queued(AchievementsEmail::class) as $mail) {
        $sent[] = $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown): array {
            $headers = $mail->headers()->text;
            $envelope = $mail->envelope();
            $content = $mail->content();
            $html = (string) $mail->render();
            ksort($headers);

            return [
                'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
                'from' => [$envelope->from->address, $envelope->from->name],
                'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $envelope->replyTo),
                'subject' => $envelope->subject,
                'headers' => $headers,
                'pictures' => array_map(fn ($attachment): array => [$attachment->as, $attachment->mime], $mail->attachments()),
                'queue' => $mail->queue,
                'html' => $html,
                'text' => (string) $markdown->renderText($content->markdown, $mail->buildViewData()),
            ];
        });
    }

    return $sent;
};

$browser = function (bool $works): void {
    Process::fake($works
        ? function (PendingProcess $process) {
            foreach (json_decode((string) file_get_contents((string) last($process->command)), true) as $job) {
                file_put_contents($job['png'], 'png');
            }

            return Process::result('');
        }
        : fn () => Process::result(exitCode: 1, errorOutput: 'no browser'));
};

$keys = app(Catalog::class)->all()->keys()->reject(fn (string $key): bool => str_starts_with($key, 'visit'))->values()->all();

$seedUser = function () use ($pick, $maybe): User {
    $names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b', 'Émile :name'];
    $user = User::factory()->onboarded()->create([
        'name' => $pick($names),
        'email' => 'reader'.mt_rand(1000, 99999).'@example.test',
        'locale' => $pick(['en', 'es', 'en', null]),
        'format_locale' => $pick([null, null, 'es-ES', 'en-US', 'de-DE', 'en-GB']),
        'currency_code' => $pick(['EUR', 'EUR', 'USD', 'GBP', 'MXN', 'JPY']),
    ]);

    if ($maybe(50)) {
        UserSetting::factory()->for($user)->create(['notify_achievements' => $maybe(75), 'notify_marketing' => $maybe(50)]);
    }
    if ($maybe(8)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }
    $base = ['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_test'];
    match ($pick(['none', 'none', 'active', 'paused', 'ended'])) {
        'active' => $user->subscriptions()->create($base + ['stripe_status' => 'active']),
        'paused' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'pause_starts_at' => now()->subDay(), 'pause_resumes_at' => now()->addMonth()]),
        'ended' => $user->subscriptions()->create($base + ['stripe_status' => 'canceled', 'ends_at' => now()->subDays(3)]),
        default => null,
    };

    return $user;
};

$earn = function (User $user, int $count) use ($keys): void {
    $held = $user->achievements()->pluck('key')->all();
    foreach (collect($keys)->diff($held)->shuffle(mt_rand())->take($count) as $key) {
        Achievement::factory()->key($key)->create([
            'user_id' => $user->id,
            'space_id' => $user->activeSpace()->id,
            'achieved_on' => now()->subDays(mt_rand(0, 700))->toDateString(),
            'currency_code' => $user->currency_code,
        ]);
    }
};

$changeSomething = function (User $user) use ($pick, $earn): void {
    $change = $pick(['off', 'on', 'lose', 'earn', 'suppress', 'nothing', 'nothing', 'nothing']);
    switch ($change) {
        case 'off':
        case 'on':
            UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['notify_achievements' => $change === 'on']);
            break;
        case 'lose':
            $user->achievements()->inRandomOrder()->first()?->delete();
            break;
        case 'earn':
            $earn($user, mt_rand(1, 3));
            break;
        case 'suppress':
            if (! SuppressedEmailAddress::query()->where('email', $user->email)->exists()) {
                SuppressedEmailAddress::factory()->create(['email' => $user->email]);
            }
            break;
    }
};

$scenarios = [];
for ($index = 0; $index < 150; $index++) {
    DB::beginTransaction();
    Storage::fake(CardRenderer::DISK);
    fake()->unique(true);
    $now = Carbon::parse('2026-03-01 00:00:00')->addMinutes(mt_rand(0, 60 * 24 * 300));
    Carbon::setTestNow($now);

    $user = $seedUser();
    $earn($user, mt_rand(0, 6));
    $steps = [];

    for ($number = 0, $total = mt_rand(2, 6); $number < $total; $number++) {
        if ($number > 0) {
            $changeSomething($user);
            $now = $now->copy()->addMinutes($pick([30, 90, 600, 1440, 2880, 4320]));
            Carbon::setTestNow($now);
        }
        $user = User::query()->findOrFail($user->id);
        $step = ['now' => $now->toIso8601ZuluString('microsecond'), 'sql' => $snapshot()];
        $works = mt_rand(1, 100) > 15;
        $step['browser'] = $works;
        $browser($works);
        Queue::fake();
        Mail::fake();
        Notification::fake();

        if (mt_rand(1, 100) <= 30) {
            // A run long enough for a rung, dated to today's visit.
            $run = $pick([3, 7, 14, 30, 60, 100, 200, 365]);
            $user->forceFill(['longest_visit_streak' => $run, 'visit_streak' => $run, 'last_active_at' => $now])->saveQuietly();
            $step['sql'] = $snapshot();
            $step['kind'] = 'visit';
            app(Awarder::class)->awardVisitRuns($user->fresh());
        } else {
            $ids = $user->achievements()->pluck('id')->shuffle(mt_rand())->take(mt_rand(0, 6))->all();
            if (mt_rand(1, 100) <= 10) {
                $ids[] = (string) Str::uuid();
            }
            $step['kind'] = 'job';
            $step['ids'] = array_values($ids);
            app()->call([new SendAchievementsEmailJob($user, array_values($ids)), 'handle']);
        }

        $step['pushed'] = $pushed();
        $step['mails'] = $mails();
        $step['logs'] = $logs($user->id);
        $step['medals'] = $medals($user->id);
        // Their names carry the language, the region, the amount and the badge each was drawn with.
        $step['cards'] = collect(Storage::disk(CardRenderer::DISK)->allFiles())->sort()->values()->all();
        $steps[] = $step;
    }

    $scenarios[] = ['user' => $user->id, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
