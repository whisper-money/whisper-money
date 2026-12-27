<?php

/*
 * What PHP's `stats:stuck-cohort-report` prints, posts and saves, for
 * `console_commands/stuck_cohort.rs`.
 *
 * Each case builds a random population at a random moment: users who did or didn't finish
 * onboarding, some of them deleted, each with no banking connection, a live one or a deleted one, and subscriptions in
 * any status, canceled ones ending before or after now. Earlier snapshots may exist, today's too.
 * Then the command runs with or without --no-discord, with a dedicated webhook, the default one or
 * none, and Discord faked.
 *
 * Recorded per case: the moment, the population, the snapshots before, the webhooks, the option,
 * the exit code, the output, the request Discord got and the snapshots after. Rust builds the same
 * population from the same description, so ids never need to match.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/stuck-cohort-by-php.php \
 *         > rust/tests/fixtures/stuck-cohort-by-php.json
 */

use App\Models\BankingConnection;
use App\Models\StuckCohortSnapshot;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

const CASES = 120;
const STATUSES = ['active', 'trialing', 'past_due', 'canceled', 'canceled', 'incomplete', 'incomplete_expired', 'unpaid', 'paused'];

mt_srand(20261221);

$pick = fn (array $values): mixed => $values[array_rand($values)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;
/** `range(1, $n)`, empty for 0 where PHP's `range(1, 0)` counts down. */
$times = fn (int $count): array => $count > 0 ? range(1, $count) : [];

$cases = [];

for ($case = 0; $case < CASES; $case++) {
    DB::table('subscriptions')->delete();
    DB::table('banking_connections')->delete();
    DB::table('stuck_cohort_snapshots')->delete();
    DB::table('users')->delete();

    $now = Carbon::create(2026, 1, 1, 0, 0, 0, 'UTC')
        ->addSeconds(mt_rand(0, 2 * 365 * 86400));
    Carbon::setTestNow($now);
    CarbonImmutable::setTestNow($now);

    $population = [];
    foreach ($times(mt_rand(0, 14)) as $ignored) {
        $person = [
            'onboarded' => $chance(0.8),
            'deleted' => $chance(0.15),
            'connections' => array_map(fn (): bool => $chance(0.3), $times($pick([0, 0, 1, 1, 2]))),
            'subscriptions' => [],
        ];
        foreach ($times($pick([0, 0, 0, 1, 1, 2])) as $ignored) {
            $status = $pick(STATUSES);
            $person['subscriptions'][] = [
                'stripe_status' => $status,
                // Ending a second either side of now is the edge that counts.
                'ends_at' => match (true) {
                    $chance(0.3) => null,
                    $chance(0.2) => $now->copy()->addSeconds($pick([-1, 0, 1]))->toDateTimeString(),
                    default => $now->copy()->addDays(mt_rand(-30, 30))->toDateTimeString(),
                },
            ];
        }
        $population[] = $person;
    }

    $snapshots = [];
    foreach ($times($pick([0, 0, 1, 2, 3])) as $ignored) {
        $onboarded = mt_rand(0, 50);
        $stuck = mt_rand(0, $onboarded);
        $snapshots[] = [
            'date' => $now->copy()->subDays($pick([0, 1, 7, 7, 14, mt_rand(1, 90)]))->toDateString(),
            'onboarded_count' => $onboarded,
            'stuck_count' => $stuck,
            'stuck_pct' => $onboarded > 0 ? round($stuck / $onboarded * 100, 2) : 0.0,
        ];
    }
    $snapshots = array_values(collect($snapshots)->keyBy('date')->all());

    foreach ($population as $person) {
        $user = $person['onboarded']
            ? User::factory()->onboarded()->create()
            : User::factory()->notOnboarded()->create();
        if ($person['deleted']) {
            $user->delete();
        }
        foreach ($person['connections'] as $deleted) {
            $connection = BankingConnection::factory()->for($user)->create();
            if ($deleted) {
                $connection->delete();
            }
        }
        foreach ($person['subscriptions'] as $subscription) {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(12),
                'stripe_price' => 'price_test',
                ...$subscription,
            ]);
        }
    }
    foreach ($snapshots as $snapshot) {
        StuckCohortSnapshot::query()->create($snapshot);
    }

    $webhooks = $pick([
        ['ai' => 'https://discord.test/hook', 'default' => 'https://discord.test/default'],
        ['ai' => null, 'default' => 'https://discord.test/default'],
        ['ai' => '', 'default' => 'https://discord.test/default'],
        ['ai' => null, 'default' => null],
    ]);
    config([
        'services.discord.ai_cohort_webhook_url' => $webhooks['ai'],
        'services.discord.webhook_url' => $webhooks['default'],
    ]);
    $noDiscord = $chance(0.3);

    Http::fake(['discord.test/*' => Http::response('', 204)]);
    $exit = Artisan::call('stats:stuck-cohort-report', $noDiscord ? ['--no-discord' => true] : []);
    $output = Artisan::output();
    $sent = Http::recorded()->map(fn (array $pair): array => [
        'url' => $pair[0]->url(),
        'body' => json_decode($pair[0]->body(), true),
    ])->values()->all();

    $cases[] = [
        'now' => $now->toDateTimeString(),
        'population' => $population,
        'snapshots' => $snapshots,
        'webhooks' => $webhooks,
        'no_discord' => $noDiscord,
        'exit' => $exit,
        'output' => $output,
        'sent' => $sent,
        'after' => StuckCohortSnapshot::query()->orderBy('date')->get()
            ->map(fn (StuckCohortSnapshot $snapshot): array => [
                'date' => $snapshot->date->toDateString(),
                'onboarded_count' => $snapshot->onboarded_count,
                'stuck_count' => $snapshot->stuck_count,
                'stuck_pct' => number_format((float) $snapshot->stuck_pct, 2, '.', ''),
            ])->all(),
    ];
}

DB::table('subscriptions')->delete();
DB::table('banking_connections')->delete();
DB::table('stuck_cohort_snapshots')->delete();
DB::table('users')->delete();

echo json_encode($cases, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)."\n";
