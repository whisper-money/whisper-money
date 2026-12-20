<?php

/*
 * A newsletter's trip to its readers as PHP's `NewsletterService` and `SendNewsletterJob` make it,
 * over random audiences, for the `send_cross_check` module of `newsletters.rs`. Each case has a
 * handful of users: some deleted, some with marketing off (with or without a settings row), some
 * suppressed under another casing of their address, the shared demo and press accounts and the
 * reviewer's, readers of every locale; and a newsletter that is sending (or already sent), maybe
 * with copies a stalled run wrote. Each case records the tables as they were and the audience per
 * language, then the fan-out (the copies and the jobs queued), then, after some readers left,
 * opted out or bounced, what each queued job sent and the copies and the newsletter it left.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/newsletter-sends-by-php.php > rust/tests/fixtures/newsletter-sends-by-php.json
 */

use App\Enums\NewsletterStatus;
use App\Jobs\SendNewsletterJob;
use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

/** The tables a case starts from, in the order they can be inserted. */
const TABLES = ['users', 'user_settings', 'suppressed_email_addresses', 'newsletters', 'newsletter_recipients'];

config([
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
    'app.demo.email' => 'demo@whisper.money',
    'app.press.email' => 'prensa@whisper.money',
    'app.review.email' => 'openai-review@whisper.money',
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
Carbon::setTestNow('2026-12-20 12:00:00');
mt_srand(20261222);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$snapshot = function (): array {
    $pdo = DB::getPdo();
    $statements = [];
    foreach (TABLES as $table) {
        $rows = DB::table($table)->get();
        if ($rows->isEmpty()) {
            continue;
        }
        $columns = array_keys((array) $rows->first());
        $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
            fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
            $columns,
        )).')');
        $statements[] = "INSERT INTO `{$table}` (`".implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
    }

    return $statements;
};

$wipe = function (): void {
    DB::statement('SET FOREIGN_KEY_CHECKS=0');
    foreach (TABLES as $table) {
        DB::table($table)->delete();
    }
    DB::statement('SET FOREIGN_KEY_CHECKS=1');
};

/** An address in a casing of its own, so the suppression list must match it case-insensitively. */
$casing = fn (string $email): string => $maybe(30) ? strtoupper($email[0]).substr($email, 1) : $email;

$timestamp = fn (?Carbon $at): ?string => $at?->format('Y-m-d H:i:s');

$cases = [];
foreach (range(1, 60) as $index) {
    $wipe();
    $now = Carbon::now();

    $shared = ['demo@whisper.money', 'prensa@whisper.money', 'openai-review@whisper.money', 'Demo@Whisper.money'];
    shuffle($shared);
    $users = collect(range(1, mt_rand(2, 9)))->map(function (int $number) use ($index, $pick, $maybe, $casing, $now, &$shared): User {
        // A shared account at most once a case: `Demo@` and `demo@` are the same address to MySQL.
        $email = $shared !== [] && $maybe(8) ? array_pop($shared) : $casing("reader{$index}x{$number}@example.com");
        if (strtolower($email) === 'demo@whisper.money') {
            $shared = array_values(array_filter($shared, fn (string $other): bool => strtolower($other) !== 'demo@whisper.money'));
        }

        return User::factory()->create([
            'id' => sprintf('11111111-%04d-4000-8000-%012d', $index, $number),
            'name' => $pick(['Ana', 'José Ñúñez', '', 'Tom']),
            'email' => $email,
            // Fixed where the factory draws from a source no seed reaches, so the file regenerates as is.
            'password' => '$2y$12$abcdefghijklmnopqrstuuGCBkqCrMLmeUD84Lb4RLBDxCa8vGUxy',
            'remember_token' => null,
            'two_factor_secret' => null,
            'two_factor_recovery_codes' => null,
            'two_factor_confirmed_at' => null,
            'locale' => $pick(['es', 'en', 'fr', null, 'ES', 'pt']),
            'deleted_at' => $maybe(12) ? $now->copy()->subDay() : null,
        ]);
    });

    foreach ($users as $number => $user) {
        if ($maybe(60)) {
            DB::table('user_settings')->where('user_id', $user->id)->delete();
            DB::table('user_settings')->insert([
                'id' => sprintf('33333333-%04d-4000-8000-%012d', $index, $number),
                'user_id' => $user->id,
                'notify_marketing' => $maybe(75),
                'created_at' => $now,
                'updated_at' => $now,
            ]);
        }
        if ($maybe(12)) {
            DB::table('suppressed_email_addresses')->insert([
                'id' => sprintf('44444444-%04d-4000-8000-%012d', $index, $number),
                'email' => strtolower($user->email),
                'reason' => $pick(['bounce', 'complaint']),
                'suppressed_at' => $now,
                'created_at' => $now,
                'updated_at' => $now,
            ]);
        }
    }

    $newsletter = Newsletter::factory()->create([
        'id' => sprintf('00000000-%04d-4000-8000-000000000001', $index),
        'subject_es' => 'Novedades, {name}',
        'subject_en' => 'News for you, {name}',
        'status' => $maybe(90) ? NewsletterStatus::Sending : $pick([NewsletterStatus::Sent, NewsletterStatus::Scheduled]),
        'sender' => $pick(['hi', 'no_reply', 'victor']),
    ]);

    // A stalled run wrote some copies already, some sent, some queued.
    if ($maybe(25)) {
        $stalled = $users->keys()->sortBy(fn (): int => mt_rand())->take(2)->all();
        foreach ($users->only($stalled) as $number => $user) {
            DB::table('newsletter_recipients')->insert([
                'id' => sprintf('22222222-%04d-4000-8000-%012d', $index, $number),
                'newsletter_id' => $newsletter->id,
                'user_id' => $user->id,
                'locale' => $pick(['es', 'en']),
                'status' => $pick(['queued', 'sent', 'skipped']),
                'open_count' => 0,
                'created_at' => $now->copy()->subHour(),
                'updated_at' => $now->copy()->subHour(),
            ]);
        }
    }

    $before = $snapshot();
    $service = app(NewsletterService::class);
    $audience = $service->audienceCountByLocale();

    Queue::fake();
    $service->dispatch($newsletter->fresh());
    $queued = Queue::pushed(SendNewsletterJob::class)
        ->map(fn (SendNewsletterJob $job): string => $job->recipientId)
        ->sort()
        ->values()
        ->all();

    // Between the fan-out and the sends: a reader leaves, opts out or bounces.
    $afterwards = [];
    foreach (NewsletterRecipient::query()->orderBy('user_id')->get() as $recipient) {
        if (! $maybe(20)) {
            continue;
        }
        $id = DB::getPdo()->quote($recipient->user_id);
        $stamp = DB::getPdo()->quote($now->format('Y-m-d H:i:s'));
        $afterwards[] = match ($pick(['leave', 'opt_out', 'bounce'])) {
            'leave' => "UPDATE users SET deleted_at = {$stamp} WHERE id = {$id}",
            'opt_out' => "INSERT INTO user_settings (id, user_id, notify_marketing, created_at, updated_at) VALUES ('".sprintf('55555555-%04d-4000-8000-%012d', $index, count($afterwards))."', {$id}, 0, {$stamp}, {$stamp}) ON DUPLICATE KEY UPDATE notify_marketing = 0",
            'bounce' => "INSERT IGNORE INTO suppressed_email_addresses (id, email, reason, suppressed_at, created_at, updated_at) SELECT '".sprintf('66666666-%04d-4000-8000-%012d', $index, count($afterwards))."', LOWER(email), 'bounce', {$stamp}, {$stamp}, {$stamp} FROM users WHERE id = {$id}",
        };
    }
    foreach ($afterwards as $statement) {
        DB::statement($statement);
    }

    Mail::fake();
    foreach ($queued as $recipientId) {
        (new SendNewsletterJob($recipientId))->handle();
    }
    $mails = Mail::sent(NewsletterMail::class)
        ->map(fn (NewsletterMail $mail): array => [
            'to' => collect($mail->to)->map(fn (array $to): array => [$to['address'], $to['name']])->all(),
            'locale' => $mail->locale,
            'subject' => $mail->envelope()->subject,
            'reader' => $mail->recipient?->user_id,
        ])
        ->sortBy(fn (array $mail): string => $mail['reader'] ?? '')
        ->values()
        ->all();

    $fresh = $newsletter->fresh();
    $cases[] = [
        'before' => $before,
        'afterwards' => $afterwards,
        'newsletter' => $newsletter->id,
        'audience' => $audience,
        'queued' => count($queued),
        'recipients' => NewsletterRecipient::query()->orderBy('user_id')->get()
            ->map(fn (NewsletterRecipient $recipient): array => [
                'user_id' => $recipient->user_id,
                'locale' => $recipient->locale,
                'status' => $recipient->status->value,
                'sent_at' => $timestamp($recipient->sent_at),
                'queued' => in_array($recipient->id, $queued, true),
            ])
            ->all(),
        'mails' => $mails,
        'status' => $fresh->status->value,
        'sent_at' => $timestamp($fresh->sent_at),
    ];
}
$wipe();

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
