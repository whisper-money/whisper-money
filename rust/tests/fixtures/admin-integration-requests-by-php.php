<?php

/*
 * What PHP's `/admin/integration-requests` pages answer over random requests, for
 * `pages/admin/integration_requests.rs`.
 *
 * Each case makes a few users (some of them later deleted) and integration requests in every
 * status, with or without a comment, voted for by random users, some more than once. The admin
 * then sends a random `PATCH /admin/integration-requests/{id}` as JSON: a status the enum has or
 * not (blank, unknown, a number, a list, missing), a comment or not (blank, padded, too long, a
 * list, a number), to a request that exists or not. Then the admin opens the page. Recorded per
 * case: the time, the rows, the body, the target, the status, the errors, where it redirected, the
 * target's row afterwards and the page's `integrationRequests`.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/admin-integration-requests-by-php.php \
 *         > rust/tests/fixtures/admin-integration-requests-by-php.json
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
const CASES = 250;
const STATUSES = ['pending', 'approved', 'in_progress', 'rejected', 'not_doable', 'done'];

mt_srand(20261222);
config([
    'logging.default' => 'null',
    'cache.default' => 'array',
    'app.admin_email' => ADMIN_EMAIL,
]);

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;

$comment = fn (): mixed => $pick([
    null, '', '   ', 'The bank has no open banking API.', "  Padded reason \n", 'Ñandú: sin API pública.',
    str_repeat('a', 1000), str_repeat('a', 1001), str_repeat('é', 1000), str_repeat('é', 1001), ['x'], 42,
]);

$kernel = app(Kernel::class);
$version = (string) app(HandleInertiaRequests::class)->version(Request::create('/'));
$cases = [];

for ($case = 0; $case < CASES; $case++) {
    DB::beginTransaction();
    DB::table('integration_requests')->delete();
    DB::table('users')->delete();

    $now = CarbonImmutable::create(mt_rand(2025, 2027), mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59), 'UTC');
    Carbon::setTestNow($now);
    CarbonImmutable::setTestNow($now);

    $users = [];
    for ($index = 0; $index <= mt_rand(1, 6); $index++) {
        $createdAt = $now->subDays(mt_rand(1, 400));
        $user = User::factory()->create([
            'email' => $index === 0 ? ADMIN_EMAIL : 'user'.$index.'@whisper.test',
            'name' => 'User '.$index,
            // The admin reads English: Laravel's own rule messages are English-only in the Rust
            // port, so this compares every message whole. The translated one the app adds is
            // tested in Spanish in `integration_requests.rs`.
            'locale' => $index === 0 ? 'en' : $pick(['es', 'en']),
            'currency_code' => 'EUR',
            'created_at' => $createdAt,
            'updated_at' => $createdAt,
            'last_active_at' => null,
        ]);
        if ($index > 0 && $chance(0.15)) {
            $user->delete();
        }
        $fresh = User::withTrashed()->findOrFail($user->id);
        $users[] = [
            'id' => $fresh->id,
            'name' => $fresh->name,
            'email' => $fresh->email,
            'locale' => $fresh->locale,
            'currency_code' => $fresh->currency_code,
            'created_at' => $fresh->created_at->format('Y-m-d H:i:s'),
            'last_active_at' => null,
            'deleted_at' => $fresh->deleted_at?->format('Y-m-d H:i:s'),
        ];
    }

    $requests = [];
    $votes = [];
    for ($index = mt_rand(0, 6); $index > 0; $index--) {
        $status = $pick(STATUSES);
        $at = $pick([$now->subHours(mt_rand(1, 3000)), $now->subDays(2)])->format('Y-m-d H:i:s');
        $row = [
            'id' => (string) Str::orderedUuid(),
            'user_id' => $pick($users)['id'],
            'name' => 'Bank '.$index,
            'url' => 'https://bank'.$index.'.test',
            'status' => $status,
            'comment' => $chance(0.4) ? 'Earlier note '.$index : null,
            'created_at' => $at,
            'updated_at' => $at,
        ];
        DB::table('integration_requests')->insert($row);
        $requests[] = $row;
        for ($vote = mt_rand(0, 4); $vote > 0; $vote--) {
            $voteRow = [
                'id' => (string) Str::orderedUuid(),
                'integration_request_id' => $row['id'],
                'user_id' => $pick($users)['id'],
                'created_at' => $at,
                'updated_at' => $at,
            ];
            DB::table('integration_request_votes')->insert($voteRow);
            $votes[] = $voteRow;
        }
    }

    $target = $requests !== [] && $chance(0.85) ? $pick($requests)['id'] : $pick([(string) Str::uuid(), 'not-a-uuid']);
    $body = [];
    if ($chance(0.92)) {
        $body['status'] = $chance(0.85) ? $pick(STATUSES) : $pick(['', 'shipped', 'NotDoable', 7, ['done'], null]);
    }
    if ($chance(0.7)) {
        $body['comment'] = $comment();
    }

    // The clock moves on, so a saved change shows in `updated_at`.
    $later = $now->addMinutes(5);
    Carbon::setTestNow($later);
    CarbonImmutable::setTestNow($later);

    $admin = User::query()->where('email', ADMIN_EMAIL)->firstOrFail();
    $send = function (Request $request) use ($kernel, $admin) {
        app('auth')->forgetGuards();
        app('auth')->guard('web')->setUser($admin);
        app('auth')->shouldUse('web');
        $response = $kernel->handle($request);
        $kernel->terminate($request, $response);

        return $response;
    };

    $referer = $pick([null, 'http://localhost/admin', 'http://localhost/admin/integration-requests']);
    $response = $send(Request::create("/admin/integration-requests/{$target}", 'PATCH', [], [], [], array_filter([
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
        'HTTP_REFERER' => $referer,
    ]), json_encode($body)));
    $status = $response->getStatusCode();

    $page = $send(Request::create('/admin/integration-requests', 'GET', [], [], [], [
        'HTTP_X_INERTIA' => 'true',
        'HTTP_X_INERTIA_VERSION' => $version,
        'HTTP_X_REQUESTED_WITH' => 'XMLHttpRequest',
    ]));
    $after = DB::table('integration_requests')->where('id', $target)->first();

    $cases[] = [
        'now' => $now->toIso8601ZuluString(),
        'later' => $later->toIso8601ZuluString(),
        'users' => $users,
        'integration_requests' => $requests,
        'votes' => $votes,
        'target' => $target,
        'body' => $body,
        'referer' => $referer,
        'status' => $status,
        'location' => $response->headers->get('Location'),
        'errors' => $status === 422 ? json_decode((string) $response->getContent(), true)['errors'] : null,
        'after' => $after === null ? null : ['status' => $after->status, 'comment' => $after->comment, 'updated_at' => $after->updated_at],
        'page' => json_decode((string) $page->getContent(), true)['props']['integrationRequests'] ?? null,
    ];
    DB::rollBack();
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
