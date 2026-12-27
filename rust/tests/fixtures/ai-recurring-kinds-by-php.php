<?php

/*
 * What PHP's `RecurringChargeKindClassifier` makes of random users' recurring charges, for
 * `ai_recurring_kinds_parity.rs`. The users are the scenarios of `forecast-recurring-by-php.json`
 * (charges of every rhythm, transfers, income, some already classified by the user or the AI),
 * replayed from their rows. No provider is reached: `Http::fake()` plays TypeSafe's Jev, giving
 * each request a random answer (the same one to the same bytes within a run, so the order the pool
 * sends them in doesn't matter), and every request with its answer is recorded so Rust can be given
 * the same answer for the same bytes. The answers are as messy as a model's can be: choices off the
 * list, confidences off the scale, as text or missing, answers that aren't an object, unreadable
 * bodies, and failures (rate-limited, overloaded, rejected, unreachable). Each user is classified
 * on each day of the scenario under each confidence bar, the AI's earlier answers now and then
 * forgotten first; each run's count, requests and the kinds
 * stored after it are recorded. Regenerate from the repository root, against a migrated scratch
 * database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-recurring-kinds-by-php.php \
 *         > rust/tests/fixtures/ai-recurring-kinds-by-php.json
 */

use App\Models\User;
use App\Services\Ai\RecurringChargeKindClassifier;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as HttpRequest;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261217);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;
config([
    'services.typesafe.key' => 'fixture-key',
    'services.typesafe.enabled' => true,
    'services.typesafe.model' => 'jev-latest',
    'services.typesafe.concurrency' => 20,
]);

$groups = [['confidence' => 0.7], ['confidence' => 0.4], ['confidence' => 0.9], ['confidence' => 0.0]];

/** A value, or the key missing altogether. */
$missing = new stdClass;

/** A random answer from Jev to a kind question; a flaky Jev fails more often. */
$jevAnswer = function (bool $flaky) use ($pick, $maybe, $missing): array|string {
    if ($maybe($flaky ? 20 : 2)) {
        return ['status' => $pick([429, 500, 502, 503, 529]), 'body' => json_encode(['error' => 'busy'])];
    }
    if ($maybe($flaky ? 6 : 1)) {
        return 'connection';
    }
    if ($maybe($flaky ? 6 : 1)) {
        return ['status' => $pick([401, 404, 422]), 'body' => json_encode(['error' => 'rejected'])];
    }
    if ($maybe(2)) {
        return ['status' => 200, 'body' => $pick(['oops', '', 'null', '[]'])];
    }

    $answer = [];
    $choice = $maybe(80) ? $pick(['subscription', 'subscription', 'fixed', 'fixed', 'unsure']) : $pick([
        'Subscription', 'fixed ', '', 'none', 0, null, true, $missing,
    ]);
    if ($choice !== $missing) {
        $answer['choice'] = $choice;
    }
    $confidence = $pick([
        round(mt_rand(0, 1000) / 1000, 3), round(mt_rand(0, 1000) / 1000, 3), mt_rand(0, 1_000_000) / 1_000_000,
        0.7, 0.6999, 0.4, 0.3999, 1, 0, 1.5, -0.2, '0.93', '1e-1', 'abc', null, true, $missing,
    ]);
    if ($confidence !== $missing) {
        $answer['confidence'] = $confidence;
    }
    $shaped = match (true) {
        $maybe(3) => ['model' => 'jev-latest'],
        $maybe(2) => ['answers' => ['kind' => $pick(['fixed', 3, null])]],
        default => ['model' => 'jev-latest', 'answers' => ['kind' => $answer], 'usage' => []],
    };

    return ['status' => 200, 'body' => json_encode($shaped)];
};

$exchanges = [];
$answered = [];
$flaky = false;
Http::swap(new HttpFactory(app('events')));
Http::preventStrayRequests();
Http::fake(function (HttpRequest $request) use (&$exchanges, &$answered, &$flaky, $jevAnswer) {
    $answer = $answered[$request->body()] ??= $jevAnswer($flaky);
    $exchanges[] = ['url' => $request->url(), 'body' => $request->body(), 'response' => $answer];

    return $answer === 'connection' ? Http::failedConnection() : Http::response($answer['body'], $answer['status']);
});

$kinds = fn (string $userId): array => DB::table('forecast_recurring_kinds')->where('user_id', $userId)
    ->orderBy('charge_key')->get(['space_id', 'charge_key', 'kind', 'source'])
    ->map(fn (object $row): array => (array) $row)->all();

$scenarios = json_decode(file_get_contents(__DIR__.'/forecast-recurring-by-php.json'), true);
$fixture = ['groups' => []];
foreach ($groups as $group) {
    config(['ai_categorization.recurring_kind_confidence' => $group['confidence']]);
    $runs = [];
    foreach ($scenarios as $index => $scenario) {
        // Another group's run of the same user kept their charges.
        Cache::flush();
        DB::beginTransaction();
        DB::unprepared('SET FOREIGN_KEY_CHECKS=0;'.implode(';', $scenario['sql']).';SET FOREIGN_KEY_CHECKS=1;');
        $flaky = $maybe(25);
        $steps = [];
        foreach ($scenario['days'] as $day) {
            Carbon::setTestNow($day['now']);
            // Now and then the AI's answers are forgotten, so their charges are asked about again.
            $forget = $maybe(60);
            if ($forget) {
                DB::table('forecast_recurring_kinds')->where('user_id', $scenario['user'])->where('source', 'ai')->delete();
            }
            $exchanges = [];
            $answered = [];
            $count = app(RecurringChargeKindClassifier::class)->classify(User::query()->findOrFail($scenario['user']), $scenario['space']);
            $steps[] = ['now' => $day['now'], 'forget' => $forget, 'count' => $count, 'exchanges' => $exchanges, 'kinds' => $kinds($scenario['user'])];
        }
        $runs[] = ['scenario' => $index, 'steps' => $steps];
        DB::rollBack();
    }
    $fixture['groups'][] = [...$group, 'runs' => $runs];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
