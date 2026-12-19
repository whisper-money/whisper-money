<?php

/*
 * The bell as PHP's `NotificationFeed` writes it, over random readers, for the `cross_check`
 * module of `notification_center.rs`. Each reader reads in English, Spanish or French and has a
 * few reports and a dozen rows at most of every kind the bell knows (a monthly report, a medal, the
 * medals' welcome, a monthly savings goal, a forecast alert) and one it doesn't, with the data PHP
 * stores and the gaps and odd values an older row may carry, some read already. A stranger has
 * rows of their own. Each case records the tables as they were, the bell and the full page, then
 * what one of the reader's actions did: opening a row of theirs (or the stranger's), marking all
 * read, or nothing; where it led, which rows ended up read, and which reports were put away.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/notification-feed-by-php.php > rust/tests/fixtures/notification-feed-by-php.json
 */

use App\Models\MonthlySummary;
use App\Models\User;
use App\Services\Achievements\Catalog;
use App\Services\Notifications\NotificationFeed;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\URL;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

/** The tables a case starts from, in the order they can be inserted. */
const TABLES = ['users', 'user_settings', 'spaces', 'space_user', 'monthly_summaries', 'notifications'];

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261220);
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

$keys = app(Catalog::class)->all()->keys()->all();
$month = fn (): string => sprintf('%04d-%02d', mt_rand(2025, 2027), mt_rand(1, 12));

/** The data of one row of `$type`, with the gaps an older row may have. */
$data = function (string $type, array $summaryIds) use ($pick, $maybe, $keys, $month): array {
    // Only what PHP reads with a default: a report row without its id or period, or a goal row
    // without its goal, is a 500 on both sides and never written.
    $drop = fn (array $data, array $optional): array => $maybe(20)
        ? array_diff_key($data, [$optional[array_rand($optional)] => true])
        : $data;

    return match ($type) {
        'App\Notifications\MonthlySummaryReady' => $drop([
            'summary_id' => $summaryIds !== [] && $maybe(80) ? $pick($summaryIds) : (string) Str::uuid7(),
            'period' => $month(),
            'headline' => $pick(['You saved 12% of what came in.', 'Spending was up on eating out.', null, '']),
        ], ['headline']),
        'App\Notifications\AchievementUnlocked' => [
            'achievement_id' => (string) Str::uuid7(),
            'key' => $maybe(90) ? $pick($keys) : 'retired.9',
            ...($maybe(85) ? ['currency_code' => $pick(['EUR', 'USD', 'MXN', 'COP', 'GBP', 'JPY', null])] : []),
        ],
        'App\Notifications\AchievementsWelcome' => $maybe(90) ? ['count' => $pick([1, 2, 3, 7])] : [],
        'App\Notifications\MonthlySavingsGoalClosed' => $drop([
            'savings_goal_id' => (string) Str::uuid7(),
            'goal_name' => $pick(['Emergency fund', 'Japan trip', 'Coche & "seguro"']),
            'month' => $month(),
            'saved' => mt_rand(0, 90000),
            'target' => 30000,
            'difference' => $pick([0, 1000, -6000, 125, -1]),
            'met' => $pick([true, false, 1, 0]),
            'streak' => $pick([0, 1, 2, 5]),
            'currency_code' => $pick(['EUR', 'USD', 'COP', null]),
        ], ['goal_name', 'month', 'difference', 'met', 'streak', 'currency_code']),
        'App\Notifications\ForecastAlertRaised' => $drop([
            'alert_ids' => [(string) Str::uuid7()],
            'month' => $month(),
        ], ['month']),
        default => [],
    };
};

$types = [
    'App\Notifications\MonthlySummaryReady',
    'App\Notifications\AchievementUnlocked',
    'App\Notifications\AchievementsWelcome',
    'App\Notifications\MonthlySavingsGoalClosed',
    'App\Notifications\ForecastAlertRaised',
    'App\Notifications\SomethingRetired',
];

/** Rows for `$user`, each a second apart so newest-first has one answer. */
$ring = function (User $user, int $count, array $summaryIds, Carbon $now) use ($types, $pick, $maybe, $data): void {
    $seconds = collect(range(1, 400000))->random(max($count, 1))->all();
    for ($index = 0; $index < $count; $index++) {
        $type = $pick($types);
        $createdAt = $now->copy()->subSeconds((int) $seconds[$index]);
        DB::table('notifications')->insert([
            'id' => (string) Str::uuid7(),
            'type' => $type,
            'notifiable_type' => User::class,
            'notifiable_id' => $user->id,
            'data' => json_encode($data($type, $summaryIds)),
            'read_at' => $maybe(30) ? $createdAt->copy()->addMinutes(5) : null,
            'created_at' => $createdAt,
            'updated_at' => $createdAt,
        ]);
    }
};

$feed = app(NotificationFeed::class);
$cases = [];
for ($index = 0; $index < 150; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    // A fraction of a second, which a timestamp column drops rather than rounds.
    $now = Carbon::parse('2026-01-01 08:00:00')
        ->addSeconds(mt_rand(0, 60 * 60 * 24 * 365))
        ->addMicroseconds(mt_rand(0, 999999));
    Carbon::setTestNow($now);
    $language = $pick(['en', 'es', 'fr']);

    $user = User::factory()->onboarded()->create([
        'locale' => $language,
        'currency_code' => $pick(['EUR', 'USD', 'MXN', 'GBP']),
    ]);
    $space = $user->activeSpace();
    $summaryIds = [];
    $reports = mt_rand(0, 3);
    for ($number = 1; $number <= $reports; $number++) {
        $summary = MonthlySummary::factory()->sent()->create([
            'user_id' => $user->id,
            'space_id' => $space->id,
            'period' => sprintf('2025-%02d', $number),
            'dismissed_at' => $maybe(25) ? $now->copy()->subDay() : null,
        ]);
        $summaryIds[] = $summary->id;
    }
    $stranger = User::factory()->onboarded()->create(['locale' => 'en']);
    $ring($user, $pick([0, 1, 3, 6, 7, 12]), $summaryIds, $now);
    $ring($stranger, mt_rand(0, 2), [], $now);

    $case = [
        'now' => $now->toIso8601ZuluString('microsecond'),
        'user' => $user->id,
        'language' => $language,
        'sql' => $snapshot(),
    ];

    app()->setLocale($language);
    $case['bell'] = $feed->forBell($user);
    $case['page'] = $feed->page($user);

    $own = $user->notifications()->pluck('id')->all();
    $strangers = $stranger->notifications()->pluck('id')->all();
    $action = $pick(['open', 'open', 'open', 'read_all', 'none']);
    if ($action === 'open' && $own === [] && $strangers === []) {
        $action = 'none';
    }
    $case['action'] = ['kind' => $action];
    if ($action === 'open') {
        $id = $strangers !== [] && ($own === [] || $maybe(15)) ? $pick($strangers) : $pick($own);
        $row = $user->notifications()->find($id);
        $case['action']['id'] = $id;
        $case['action']['result'] = $row === null
            ? 404
            : ($feed->open($row) ?? route('notifications.list'));
    } elseif ($action === 'read_all') {
        $feed->markAllRead($user);
        $case['action']['result'] = 204;
    }

    $case['read'] = DB::table('notifications')->whereNotNull('read_at')->orderBy('id')
        ->get(['id', 'read_at', 'updated_at'])
        ->map(fn (object $row): array => [$row->id, $row->read_at, $row->updated_at])->all();
    $case['dismissed'] = MonthlySummary::query()->whereNotNull('dismissed_at')->orderBy('id')
        ->get(['id', 'dismissed_at'])
        ->map(fn (MonthlySummary $summary): array => [$summary->id, $summary->dismissed_at->format('Y-m-d H:i:s')])->all();
    $cases[] = $case;
    DB::rollBack();
}

echo json_encode($cases, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES);
