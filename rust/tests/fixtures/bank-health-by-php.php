<?php

/*
 * What PHP's `banking:health` makes of random banks, for `console_commands/bank_health.rs`: one to six
 * banks (some sharing a name), each healthy, throttled, partly or wholly stalled, or only ever
 * rejected, with one to four users, some deleted, and their connections in any status, expired or
 * not, out of retries or not, deleted or not, with the runs `banking_sync_logs` kept of them. Each
 * scenario runs one to three commands, hours or days apart, with random options, so what one alerts
 * about is what the next leaves out.
 *
 * Recorded per command: the exit code, the output and the alert sent. `mails` holds the alert as PHP
 * renders it, and `ago` what `diffForHumans()` says of moments around units, months' ends and leap
 * days. No two banks share a slug without sharing a name: which one PHP keeps then is up to the order
 * MySQL returns the groups in.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/bank-health-by-php.php \
 *         > rust/tests/fixtures/bank-health-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Enums\BankingSyncLogStatus;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankHealthAlertEmail;
use App\Models\BankingConnection;
use App\Models\BankingSyncLog;
use App\Models\User;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);
$start = '2026-12-01 10:20:00';
Carbon::setTestNow($start);
Mail::fake();
$max = SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES;
$names = [['Openbank', 'ES'], ['openbank', 'ES'], ['Openbank', 'DE'], ['Banco Uno', 'ES'], ['Banco Uno', 'PT'], ['Banco "Dos" & $Hijos`\\', 'IT'], ['Ñandú Bank', 'FR'], ['Trade Republic', 'FR'], ['Renta 4 Banco', 'ES']];

$scenarios = [];
foreach (range(1, 220) as $number) {
    DB::beginTransaction();
    foreach (['banking_sync_logs', 'banking_connections'] as $table) {
        DB::table($table)->delete();
    }
    Cache::flush();
    $kinds = $maybe(15) ? ['stalled'] : ['healthy', 'throttled', 'degraded', 'stalled', 'stalled', 'rejected', 'rejected', 'drought', 'recovered', 'mixed', 'mixed', 'mixed'];

    $enableBanking = $maybe(96) ? 95 : 0;
    $users = [];
    $connectionIds = [];
    foreach ((array) array_rand($names, mt_rand(1, 6)) as $index) {
        [$name, $country] = $names[$index];
        $kind = $pick($kinds);
        $sessions = $kind === 'mixed' && $maybe(50) ? 0 : 95;
        foreach (range(1, $pick([1, 2, 2, 3, 4])) as $person) {
            $user = $users !== [] && $maybe(25) ? $pick(array_values($users)) : User::factory()->onboarded()->create(['email' => "health{$number}-{$index}-{$person}@example.com"]);
            $users[$user->id] = $user;
            foreach (range(1, $pick([1, 1, 1, 2])) as $ignored) {
                $state = $kind === 'mixed' || $maybe(5) ? $pick(['healthy', 'throttled', 'stalled', 'rejected', 'drought']) : $kind;
                if ($state === 'degraded') {
                    $state = $pick(['healthy', 'stalled']);
                }
                $rejected = $state === 'rejected';
                $synced = match ($state) {
                    'stalled' => $pick([null, now()->subDays(5), now()->subHours(48)->subSecond(), now()->subMonths(2)]),
                    'drought' => $pick([now()->subHours(3), now()->subHours(60)]),
                    'rejected' => null,
                    default => $pick([now(), now()->subMinutes(5), now()->subHours(7), now()->subHours(48)]),
                };
                $connection = BankingConnection::factory()->create([
                    'user_id' => $user->id, 'space_id' => $user->activeSpace()->id,
                    'aspsp_name' => $name, 'aspsp_country' => $country,
                    'provider' => $maybe($enableBanking) ? BankingProvider::EnableBanking : BankingProvider::Wise,
                    'status' => $rejected ? BankingConnectionStatus::Pending : ($maybe(80) ? BankingConnectionStatus::Active : $pick(BankingConnectionStatus::cases())),
                    'session_id' => $rejected ? null : ($maybe($sessions) ? 'session' : null),
                    'consecutive_sync_failures' => $pick([0, 0, 0, 0, $max - 1, $max]),
                    'valid_until' => $pick([null, now()->addDays(60), now()->addDays(60), now()->addDays(60), now()->subDay()]),
                    'last_synced_at' => $synced,
                    'rate_limited_until' => $state === 'throttled' ? $pick([now()->addHours(5), now()->subHours(20), now()->subHours(48)]) : null,
                    'deleted_at' => $rejected ? ($maybe(90) ? now()->subHour() : null) : ($maybe(6) ? now()->subHour() : null),
                ]);
                $connectionIds[] = $connection->id;
                if ($rejected || $maybe(25)) {
                    continue;
                }
                foreach (range(1, mt_rand(1, 8)) as $cycle) {
                    BankingSyncLog::create([
                        'banking_connection_id' => $connection->id,
                        'status' => match (true) {
                            $maybe(10) => BankingSyncLogStatus::Skipped,
                            $state === 'recovered' => $cycle === 1 ? BankingSyncLogStatus::Success : BankingSyncLogStatus::Failed,
                            $state === 'drought', $state === 'stalled', $state === 'throttled' => $maybe(96) || $cycle < 4 ? BankingSyncLogStatus::Failed : BankingSyncLogStatus::Success,
                            default => $maybe(85) ? BankingSyncLogStatus::Success : BankingSyncLogStatus::Failed,
                        },
                        'created_at' => now()->subHours($cycle * $pick([6, 6, 6, 24, 30])),
                    ]);
                }
            }
        }
    }
    foreach ($users as $user) {
        if ($maybe(7)) {
            $user->delete();
        }
    }
    $sql = array_values(array_filter([
        $insert('users', 'id', array_keys($users)),
        $insert('spaces', 'id', array_values(array_map(fn (User $user): string => $user->activeSpace()->id, $users))),
        $insert('space_user', 'user_id', array_keys($users)),
        $insert('banking_connections', 'id', $connectionIds),
        $insert('banking_sync_logs', 'banking_connection_id', $connectionIds),
    ]));

    $steps = [];
    foreach (range(1, $pick([1, 1, 2, 3])) as $ignored) {
        $arguments = [];
        if ($maybe(85)) {
            $arguments['--email'] = true;
        }
        foreach (['--repeat-after' => ['1', '2', '14', '0', 'x'], '--stale-hours' => ['1', '4', '72', '0', '-5', '99999999999'], '--history-days' => ['1', '14', '3', '', '30']] as $option => $values) {
            if ($maybe(25)) {
                $arguments[$option] = $pick($values);
            }
        }
        $recipients = $maybe(94) ? ['owner@example.com', 'other@example.com'] : [];
        config(['mail.report_recipients' => $recipients]);
        $before = Mail::sent(BankHealthAlertEmail::class)->count();
        $exit = Artisan::call('banking:health', $arguments);
        $steps[] = [
            'at' => now()->toIso8601ZuluString(), 'arguments' => (object) $arguments, 'recipients' => $recipients,
            'exit' => $exit, 'output' => Artisan::output(),
            'mails' => Mail::sent(BankHealthAlertEmail::class)->slice($before)->values()->map(fn (BankHealthAlertEmail $mail): array => [
                array_column($mail->to, 'address'),
                array_map(fn (array $bank): array => ['display_name' => $bank['display_name'], 'reason' => $bank['reason'], 'notify_command' => $bank['notify_command']], $mail->banks),
                $mail->repeatAfterDays, $mail->looksLikeProviderOutage,
            ])->all(),
        ];
        Carbon::setTestNow(now()->addHours($pick([1, 24, 47, 48, 24 * 7])));
    }
    Carbon::setTestNow($start);
    $scenarios[] = ['sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

$ago = [];
foreach (['2026-12-01 10:20:00', '2026-03-31 23:59:59', '2024-03-01 00:00:00', '2025-02-28 12:00:00'] as $now) {
    Carbon::setTestNow($now);
    foreach ([0, 1, 59, 60, 61, 3599, 3600, 86399, 86400, 7 * 86400 - 1, 7 * 86400, 27 * 86400, 28 * 86400, 29 * 86400, 30 * 86400, 31 * 86400, 59 * 86400, 60 * 86400, 61 * 86400, 365 * 86400, 366 * 86400, 800 * 86400] as $seconds) {
        foreach ([-$seconds, $seconds] as $offset) {
            $moment = now()->addSeconds($offset);
            $ago[] = [$now, $moment->toDateTimeString(), $moment->diffForHumans()];
        }
    }
    foreach (range(1, 150) as $ignored) {
        $moment = now()->addSeconds(mt_rand(-90 * 86400, 5 * 86400));
        $ago[] = [$now, $moment->toDateTimeString(), $moment->diffForHumans()];
    }
    foreach (range(1, 60) as $ignored) {
        $moment = now()->addSeconds(mt_rand(-1500, 1500) * 86400);
        $ago[] = [$now, $moment->toDateTimeString(), $moment->diffForHumans()];
    }
}
Carbon::setTestNow($start);

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
$markdown = app(Markdown::class);
$banks = [
    ['display_name' => 'Banco & Uno (ES)', 'reason' => 'All 2 of its 2 connection(s) have stopped.', 'notify_command' => 'php artisan banking:notify-outage "Banco & Uno" --country=ES'],
    ['display_name' => 'Bank "$HOME" (IT)', 'reason' => 'Never connected once: 3 authorization(s) rejected.', 'notify_command' => 'php artisan banking:notify-connect-failure "Bank \\"\\$HOME\\"" --country=IT'],
];
$mails = [];
foreach ([[1, 7, false], [2, 1, false], [2, 14, true]] as [$count, $days, $provider]) {
    $mail = new BankHealthAlertEmail(array_slice($banks, 0, $count), $days, $provider);
    $data = $mail->content()->with;
    $mails[] = [
        'banks' => $mail->banks, 'days' => $days, 'provider' => $provider, 'subject' => $mail->envelope()->subject,
        'html' => (string) $markdown->render('mail.bank-health-alert', $data), 'text' => (string) $markdown->renderText('mail.bank-health-alert', $data),
    ];
}

echo json_encode(['scenarios' => $scenarios, 'ago' => $ago, 'mails' => $mails], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n";
