<?php

/*
 * What PHP queues for random bank connections, for `banking_sync_sweep_parity.rs`: one to three
 * users (maybe deleted, maybe on a paused plan) holding two to seven connections of any provider, in
 * any status, out of retries or not, with a consent valid, lapsing or lapsed, backing off or not,
 * synced just now, a few hours ago or never, maybe deleted. Each step is either the scheduled sweep
 * (`SyncAllBankingConnectionsJob`, full or not) or `banking:sync` with random `--user`,
 * `--connection`, `--sync` and `--full` options (real, unknown, empty or "0" values, ids that
 * aren't UUIDs). The unique locks a step takes stay for the next steps, as in production.
 *
 * Recorded per step: the command's exit code and output lines, and the jobs it pushed (the sweep
 * itself, and each connection's sync with its full flag and trigger).
 *
 * `--sync` only appears where nothing matches the filters (its guard paths): with matches it runs
 * the sync job, which PHP's `Queue::fake()` records instead of running, while Rust's
 * `dispatch_sync` always runs it. That run is `banking-sync-job-by-php.php`'s.
 *
 * Nothing reaches a provider: no step runs a sync, and every outbound request gets a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-sweep-by-php.php \
 *         > rust/tests/fixtures/banking-sync-sweep-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Jobs\SyncAllBankingConnectionsJob;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;
use Symfony\Component\Console\Output\BufferedOutput;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261220);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['subscriptions.enabled' => true]);
Http::fake(['*' => Http::response([], 404)]);
Queue::fake();

$subscribe = function (User $user, string $plan): void {
    $base = ['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_test'];
    match ($plan) {
        'active' => $user->subscriptions()->create($base + ['stripe_status' => 'active']),
        'paused' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'pause_starts_at' => now()->subDay(), 'pause_resumes_at' => now()->addMonth()]),
        'pause_ahead' => $user->subscriptions()->create($base + ['stripe_status' => 'active', 'pause_starts_at' => now()->addDay(), 'pause_resumes_at' => now()->addMonth()]),
        default => null,
    };
};

/** The jobs pushed since the counts in `$seen`, which it moves on. */
$pushedSince = function (array &$seen): array {
    $syncs = Queue::pushed(SyncBankingConnectionJob::class)->values();
    $sweeps = Queue::pushed(SyncAllBankingConnectionsJob::class)->values();
    $new = [
        'syncs' => $syncs->slice($seen['syncs'])
            ->map(fn (SyncBankingConnectionJob $job): array => [$job->bankingConnection->id, $job->fullSync, $job->trigger->value])
            ->sortBy(fn (array $job): string => $job[0])->values()->all(),
        'sweeps' => $sweeps->slice($seen['sweeps'])->map(fn (SyncAllBankingConnectionsJob $job): bool => $job->fullSync)->values()->all(),
    ];
    $seen = ['syncs' => $syncs->count(), 'sweeps' => $sweeps->count()];

    return $new;
};

/** The connections `banking:sync` would pick for these filters, to keep `--sync` off them. */
$matching = function (?string $email, ?string $connectionId): int {
    $query = BankingConnection::query()->eligibleForScheduledSync();
    if ($connectionId) {
        $query->where('id', $connectionId);
    }
    if ($email) {
        $user = User::query()->where('email', $email)->first();
        if (! $user) {
            return 0;
        }
        $query->where('user_id', $user->id);
    }

    return $query->count();
};

$providers = BankingProvider::cases();
$statuses = BankingConnectionStatus::cases();
$maxRetries = SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES;
$scenarios = [];

for ($number = 1; $number <= 300; $number++) {
    DB::beginTransaction();
    DB::table('banking_connections')->delete();

    $users = [];
    foreach (range(1, $pick([1, 2, 2, 3])) as $index) {
        $user = User::factory()->onboarded()->create(['email' => "sweep{$number}-{$index}@example.com"]);
        $subscribe($user, $pick(['none', 'none', 'active', 'paused', 'paused', 'pause_ahead']));
        $users[] = $user;
    }

    $connections = [];
    foreach (range(1, mt_rand(2, 7)) as $index) {
        $user = $pick($users);
        $connections[] = BankingConnection::factory()->create([
            'user_id' => $user->id,
            'space_id' => $user->activeSpace()->id,
            'provider' => $maybe(60) ? BankingProvider::EnableBanking : $pick($providers),
            'status' => $pick([...$statuses, BankingConnectionStatus::Active, BankingConnectionStatus::Active, BankingConnectionStatus::Error]),
            'consecutive_sync_failures' => $pick([0, 0, 1, $maxRetries - 1, $maxRetries, $maxRetries + 1]),
            'valid_until' => $pick([null, now()->addDays(60), now()->addDays(60), now()->addMinute(), now(), now()->subMinute(), now()->subDay()]),
            'last_synced_at' => $pick([null, now()->subMinute(), now()->subMinutes(179), now()->subHours(3), now()->subMinutes(181), now()->subHours(6), now()->subDays(2)]),
            'rate_limited_until' => $pick([null, null, null, null, now()->subMinute(), now(), now()->addHour()]),
            'deleted_at' => $maybe(8) ? now()->subDay() : null,
        ]);
    }
    foreach ($users as $user) {
        if ($maybe(8)) {
            $user->delete();
        }
    }

    $userIds = array_map(fn (User $user): string => $user->id, $users);
    $connectionIds = array_map(fn (BankingConnection $connection): string => $connection->id, $connections);
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('spaces', 'id', array_map(fn (User $user): string => $user->activeSpace()->id, $users)),
        $insert('space_user', 'user_id', $userIds),
        $insert('subscriptions', 'user_id', $userIds),
        $insert('banking_connections', 'id', $connectionIds),
    ]));

    $seen = ['syncs' => count(Queue::pushed(SyncBankingConnectionJob::class)), 'sweeps' => count(Queue::pushed(SyncAllBankingConnectionsJob::class))];
    $steps = [];
    foreach (range(1, $pick([1, 1, 2, 3])) as $count) {
        if ($maybe(35)) {
            $step = ['kind' => 'sweep', 'full' => $maybe(30)];
            (new SyncAllBankingConnectionsJob($step['full']))->handle();
            $step['pushed'] = $pushedSince($seen);
            $steps[] = $step;

            continue;
        }

        $email = $pick([null, null, $pick($users)->email, $pick($users)->email, 'nobody@example.com', '', '0']);
        $connectionId = $pick([null, null, null, $pick($connectionIds), $pick($connectionIds), (string) Str::uuid(), 'not-a-uuid', '0']);
        $sync = $maybe(20) && ($email === null && $connectionId === null || $matching($email, $connectionId) === 0);
        $full = $maybe(30);
        $arguments = array_filter([
            '--user' => $email,
            '--connection' => $connectionId,
            '--sync' => $sync,
            '--full' => $full,
        ], fn (mixed $value): bool => $value !== null && $value !== false);
        $output = new BufferedOutput;
        $exit = Artisan::call('banking:sync', $arguments, $output);
        $steps[] = [
            'kind' => 'command',
            'arguments' => $arguments,
            'exit' => $exit,
            'output' => array_values(array_filter(array_map('trim', explode("\n", $output->fetch())))),
            'pushed' => $pushedSince($seen),
        ];
    }

    $scenarios[] = ['sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
