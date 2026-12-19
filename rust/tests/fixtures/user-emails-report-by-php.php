<?php

/*
 * `email:user-emails-report` as PHP runs it over random sets of users, for the `user_emails_report`
 * module of `mail.rs`: none, a few or a few dozen, some deleted, addresses a CSV has to quote, at a
 * random instant, with the owners configured or not. Each case records the users table as it was,
 * the command's output and exit code, and the mail it sent (recipients, sender, subject, HTML,
 * text, the CSV and its name). Regenerate from the repository root, against a migrated scratch
 * database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/user-emails-report-by-php.php > rust/tests/fixtures/user-emails-report-by-php.json
 */

use App\Mail\UserEmailsReportEmail;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

/** As `config/mail.php` reads `REPORT_RECIPIENTS`; Rust's test sets the same string. */
const RECIPIENTS = ' owner-one@example.com , ,owner-two@example.com';

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
mt_srand(20261219);
$pick = fn (array $from) => $from[array_rand($from)];

$snapshot = function (): array {
    $pdo = DB::getPdo();
    $rows = DB::table('users')->get();
    if ($rows->isEmpty()) {
        return [];
    }
    $columns = array_keys((array) $rows->first());
    $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
        fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
        $columns,
    )).')');

    return ['INSERT INTO `users` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ')];
};

$markdown = app(Markdown::class);
$cases = [];
for ($index = 0; $index < 60; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $now = Carbon::parse('2026-01-01 08:00:00')->addMinutes(mt_rand(0, 60 * 24 * 365));
    Carbon::setTestNow($now);
    $configured = $index % 10 !== 9;
    config(['mail.report_recipients' => $configured
        ? array_values(array_filter(array_map('trim', explode(',', RECIPIENTS))))
        : []]);

    $count = $pick([0, 1, 2, 5, 12, 40]);
    for ($number = 0; $number < $count; $number++) {
        $user = User::factory()->create([
            'email' => $pick(['reader', 'o\'neil', 'first.last+tag', 'UPPER', 'x']).$number.'.'.mt_rand(100, 999).'@'.$pick(['example.test', 'Example.TEST', 'mail.example.test']),
            'created_at' => $now->copy()->subMinutes(mt_rand(1, 500000)),
        ]);
        if (mt_rand(1, 100) <= 15) {
            $user->delete();
        }
    }

    $case = ['now' => $now->toIso8601ZuluString('microsecond'), 'configured' => $configured, 'sql' => $snapshot()];
    Mail::fake();
    $case['exit'] = Artisan::call('email:user-emails-report');
    $case['output'] = Artisan::output();
    $case['mails'] = Mail::sent(UserEmailsReportEmail::class)->map(function (UserEmailsReportEmail $mail) use ($markdown): array {
        $envelope = $mail->envelope();

        return [
            'to' => array_map(fn (array $to): string => $to['address'], $mail->to),
            'subject' => $envelope->subject,
            'html' => (string) $mail->render(),
            'text' => (string) $markdown->renderText('mail.user-emails-report', $mail->buildViewData()),
            'csv' => $mail->csv,
            'file_name' => $mail->fileName,
        ];
    })->values()->all();
    $cases[] = $case;
    DB::rollBack();
}

echo json_encode($cases, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
