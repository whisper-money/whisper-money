<?php

/*
 * What PHP's `/admin` answers over random users, for `pages/admin/cross_check.rs`.
 *
 * Each case travels to a random time and makes random users: signed up across the two years
 * before it, some on a period's edges (midnight, exactly seven and fourteen days ago), some
 * soft-deleted, each with random days of activity. It adds newsletters in every status (some
 * scheduled before or after others, one with no time) and integration requests in every status
 * with random votes, some cast twice by the same user, some by an author who later deleted their
 * account. The admin then opens `/admin` (an Inertia visit, so the page comes back as JSON) with
 * a random query: no period, valid months, quarters and years, values that don't parse, an
 * unknown type, a repeated key, arrays before and after a value and padded values; and then a
 * random page of `/admin/users`. Recorded per case: the time, the rows, the queries, the statuses
 * and every prop of both pages but the shared ones. The admin's own visits are that day's
 * activity, on both sides.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/admin-overview-by-php.php \
 *         > rust/tests/fixtures/admin-overview-by-php.json
 */

use App\Http\Middleware\HandleInertiaRequests;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel as ConsoleKernel;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(ConsoleKernel::class)->bootstrap();

const ADMIN_EMAIL = 'admin@whisper.test';
const CASES = 80;

mt_srand(20261220);
config([
    'logging.default' => 'null',
    'cache.default' => 'array',
    'app.admin_email' => ADMIN_EMAIL,
]);

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;

/** A random period query around `$now`, valid or not. */
$query = function (CarbonImmutable $now) use ($pick): string {
    $year = $now->year + mt_rand(-2, 1);
    $month = sprintf('%04d-%02d', $year, mt_rand(1, 12));
    $quarter = sprintf('%04d-Q%d', $year, mt_rand(1, 4));

    return $pick([
        '',
        'period_type=month',
        'period_type=quarter',
        'period_type=year',
        "period_type=month&period={$month}",
        "period_type=month&period={$month}",
        "period_type=quarter&period={$quarter}",
        "period_type=quarter&period={$quarter}",
        "period_type=year&period={$year}",
        "period_type=year&period={$year}",
        "period={$month}",
        'period_type=month&period='.$now->format('Y-m'),
        'period_type=quarter&period='.$now->format('Y').'-Q'.$now->quarter,
        'period_type=year&period='.$now->format('Y'),
        "period_type=month&period={$year}-13",
        "period_type=month&period={$year}-1",
        "period_type=quarter&period={$month}",
        "period_type=quarter&period={$year}-Q5",
        "period_type=year&period={$month}",
        "period_type=week&period={$month}",
        "period_type=MONTH&period={$month}",
        "period_type=year&period=1999&period={$year}",
        "period_type=year&period[]={$year}",
        "period_type=year&period={$year}&period[]=1999",
        "period_type=year&period[]=1999&period={$year}",
        "period_type[]=year&period={$year}",
        'period_type=month&period='.rawurlencode("{$month}\n"),
        'period_type=year&period='.rawurlencode("{$year}\n"),
        'period_type=quarter&period='.rawurlencode("{$quarter}\n"),
        'period_type=month&period='.rawurlencode(" {$month}"),
    ]);
};

/** A sign-up time: anywhere in the two years before `$now`, or on an edge the page counts from. */
$signupAt = function (CarbonImmutable $now) use ($pick, $chance): CarbonImmutable {
    if ($chance(0.3)) {
        return $pick([
            $now->subDays(7),
            $now->subDays(7)->subSecond(),
            $now->subDays(14),
            $now->subDays(14)->subSecond(),
            $now->startOfDay(),
            $now->startOfDay()->subSecond(),
            $now->startOfMonth(),
            $now->startOfMonth()->subSecond(),
            $now->subMinutes(mt_rand(1, 600)),
        ]);
    }

    return $now->subSeconds(mt_rand(0, 2 * 366 * 86400));
};

$kernel = app(Kernel::class);
$cases = [];

for ($case = 0; $case < CASES; $case++) {
    DB::beginTransaction();
    // The page counts every user: start each case from none, undone with the rest.
    DB::table('user_active_days')->delete();
    DB::table('newsletters')->delete();
    DB::table('integration_requests')->delete();
    DB::table('users')->delete();

    $now = CarbonImmutable::create(mt_rand(2025, 2027), mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59), 'UTC');
    Carbon::setTestNow($now);
    CarbonImmutable::setTestNow($now);

    $users = [];
    $activeDays = [];
    $count = mt_rand(0, 45);
    for ($index = 0; $index <= $count; $index++) {
        $isAdmin = $index === 0;
        $createdAt = $signupAt($now);
        $user = User::factory()->create([
            'email' => $isAdmin ? ADMIN_EMAIL : 'user'.$index.'@whisper.test',
            'name' => 'User '.$index,
            'locale' => $pick(['es', 'en', null]),
            'currency_code' => $pick(['EUR', 'USD', 'GBP']),
            'created_at' => $createdAt,
            'updated_at' => $createdAt,
            'last_active_at' => $chance(0.6) ? $createdAt->addSeconds(mt_rand(0, max(0, $now->getTimestamp() - $createdAt->getTimestamp()))) : null,
        ]);
        if (! $isAdmin && $chance(0.12)) {
            $user->forceFill(['deleted_at' => $now->subDays(mt_rand(0, 60))])->saveQuietly();
        }

        $days = $chance(0.7) ? mt_rand(0, 25) : 0;
        $dates = [];
        for ($day = 0; $day < $days; $day++) {
            $dates[] = $now->subDays($pick([mt_rand(0, 40), mt_rand(0, 760)]))->toDateString();
        }
        foreach (array_unique($dates) as $date) {
            DB::table('user_active_days')->insert(['user_id' => $user->id, 'date' => $date]);
            $activeDays[] = ['user_id' => $user->id, 'date' => $date];
        }

        $fresh = DB::table('users')->where('id', $user->id)->first();
        $users[] = [
            'id' => $fresh->id,
            'name' => $fresh->name,
            'email' => $fresh->email,
            'locale' => $fresh->locale,
            'currency_code' => $fresh->currency_code,
            'created_at' => $fresh->created_at,
            'last_active_at' => $fresh->last_active_at,
            'deleted_at' => $fresh->deleted_at,
        ];
    }

    $newsletters = [];
    for ($index = mt_rand(0, 4); $index > 0; $index--) {
        $status = $pick(['draft', 'scheduled', 'scheduled', 'sending', 'sent']);
        $scheduledAt = match (true) {
            $status === 'scheduled' && $chance(0.85) => $now->addMinutes(mt_rand(-600, 20000))->startOfMinute(),
            $status === 'draft' && $chance(0.3) => $now->addMinutes(mt_rand(1, 5000))->startOfMinute(),
            default => null,
        };
        $id = (string) Str::orderedUuid();
        $row = [
            'id' => $id,
            'subject_es' => 'Asunto '.$index,
            'subject_en' => 'Subject '.$index,
            'body_es' => 'Hola',
            'body_en' => 'Hello',
            'sender' => 'hi',
            'status' => $status,
            'scheduled_at' => $scheduledAt?->format('Y-m-d H:i:s'),
            'created_at' => $now->subDays(mt_rand(0, 30))->format('Y-m-d H:i:s'),
            'updated_at' => $now->format('Y-m-d H:i:s'),
        ];
        DB::table('newsletters')->insert($row);
        $newsletters[] = $row;
    }

    $live = array_values(array_filter($users, fn (array $user): bool => $user['deleted_at'] === null));
    $integrationRequests = [];
    $votes = [];
    for ($index = mt_rand(0, 9); $index > 0; $index--) {
        $author = $pick($users);
        $row = [
            'id' => (string) Str::orderedUuid(),
            'user_id' => $author['id'],
            'name' => 'Bank '.$index,
            'url' => 'https://bank'.$index.'.test',
            'status' => $pick(['pending', 'pending', 'pending', 'approved', 'rejected', 'in_progress', 'completed']),
            'comment' => $chance(0.3) ? 'Noted' : null,
            'created_at' => $pick([$now->subHours(mt_rand(0, 2000)), $now->subDays(3)])->format('Y-m-d H:i:s'),
            'updated_at' => $now->format('Y-m-d H:i:s'),
        ];
        DB::table('integration_requests')->insert($row);
        $integrationRequests[] = $row;
        for ($vote = mt_rand(0, 4); $vote > 0 && $live !== []; $vote--) {
            $voteRow = [
                'id' => (string) Str::orderedUuid(),
                'integration_request_id' => $row['id'],
                'user_id' => $pick($live)['id'],
                'created_at' => $now->format('Y-m-d H:i:s'),
                'updated_at' => $now->format('Y-m-d H:i:s'),
            ];
            DB::table('integration_request_votes')->insert($voteRow);
            $votes[] = $voteRow;
        }
    }

    $admin = User::query()->where('email', ADMIN_EMAIL)->firstOrFail();
    $visit = function (string $uri) use ($kernel, $admin): array {
        app('auth')->forgetGuards();
        app('auth')->guard('web')->setUser($admin);
        app('auth')->shouldUse('web');
        $request = Request::create($uri, 'GET', [], [], [], [
            'HTTP_X_INERTIA' => 'true',
            'HTTP_X_INERTIA_VERSION' => (string) app(HandleInertiaRequests::class)->version(Request::create('/')),
            'HTTP_X_REQUESTED_WITH' => 'XMLHttpRequest',
        ]);
        $response = $kernel->handle($request);
        $kernel->terminate($request, $response);
        $page = json_decode((string) $response->getContent(), true);
        $shared = array_keys(app(HandleInertiaRequests::class)->share($request));

        return [
            'uri' => $uri,
            'status' => $response->getStatusCode(),
            'props' => $response->getStatusCode() === 200
                ? array_diff_key($page['props'] ?? [], array_flip([...$shared, 'errors', 'pendingIntegrationRequestCount']))
                : null,
        ];
    };

    $overview = $visit('/admin'.(($q = $query($now)) === '' ? '' : '?'.$q));
    $usersPage = $visit('/admin/users'.$pick(['', '?page=1', '?page=2', '?page=0', '?page=x', '?page=9']));

    $cases[] = [
        'now' => $now->toIso8601ZuluString(),
        'users' => $users,
        'active_days' => $activeDays,
        'newsletters' => $newsletters,
        'integration_requests' => $integrationRequests,
        'votes' => $votes,
        'visits' => [$overview, $usersPage],
    ];

    DB::rollBack();
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)."\n";
