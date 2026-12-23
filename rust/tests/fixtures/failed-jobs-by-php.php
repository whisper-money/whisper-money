<?php

/*
 * What PHP's `queue:failed`, `queue:retry`, `queue:forget` and `queue:flush` do over random
 * `failed_jobs` rows, for `console_commands/failed_jobs.rs`.
 *
 * Each case fills the table with jobs that failed on either backend (PHP's payloads, Rust's, and
 * ones neither wrote) and runs one command with random ids, queue or hours. `queue:retry` only
 * meets Rust's, as Rust's command refuses the rest. Recorded per case: the rows, the command, its
 * exit code and output, the uuids left and the jobs queued.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/failed-jobs-by-php.php \
 *         > rust/tests/fixtures/failed-jobs-by-php.json
 */

use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;

putenv('COLUMNS=80');
require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

const NOW = '2026-12-23 12:00:00';
const CASES = 300;

mt_srand(20261223);
config(['queue.default' => 'database', 'queue.failed.driver' => 'database-uuids', 'logging.default' => 'null']);
Carbon::setTestNow(NOW);

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$uuid = fn (): string => sprintf('01a2a%03x-%04x-7%03x-8%03x-%012x', mt_rand(0, 0xFFF), mt_rand(0, 0xFFFF), mt_rand(0, 0xFFF), mt_rand(0, 0xFFF), mt_rand());
$queues = ['default', 'emails', 'budgets', 'ai'];

// A Rust payload whose `job` names it: PHP doesn't know the `display_name` of the others.
$rust = fn (string $id): string => json_encode([
    'version' => 1,
    'id' => $id,
    'job' => $pick(['app::jobs::SyncBankingConnectionJob', 'app::jobs::budgets::AssignTransactionToBudgets', 'app::jobs::GenerateAiConsentCategorizationJob']),
    'data' => ['user_id' => $uuid(), 'note' => $pick(['a/b', 'ñandú', '"quoted"'])],
    'dispatched_at' => 1798000000 + mt_rand(0, 9999),
]);
$php = function (string $id) use ($pick): string {
    $class = $pick(['App\\Jobs\\SyncBankingConnectionJob', 'App\\Mail\\WelcomeEmail']);
    $payload = [
        'uuid' => $id,
        'displayName' => $class,
        'job' => 'Illuminate\\Queue\\CallQueuedHandler@call',
        'maxTries' => null,
        'data' => ['commandName' => $class, 'command' => 'O:'.strlen($class).':"'.$class.'":0:{}'],
        'attempts' => 0,
    ];

    return match (mt_rand(0, 5)) {
        0 => json_encode(array_diff_key($payload, ['displayName' => 1])),
        1 => json_encode(['displayName' => ''] + $payload),
        2 => json_encode(['uuid' => $id, 'job' => 'App\\Legacy@handle', 'data' => ['id' => 7]]),
        3 => $pick(['not json', '[]', '{"uuid":"x"}', 'null']),
        default => json_encode($payload),
    };
};

$cases = [];
for ($index = 0; $index < CASES; $index++) {
    DB::beginTransaction();
    DB::table('failed_jobs')->delete();
    DB::table('jobs')->delete();

    $command = ['queue:failed', 'queue:retry', 'queue:forget', 'queue:flush'][$index % 4];
    $rows = [];
    for ($count = mt_rand(0, 6); $count > 0; $count--) {
        $id = $uuid();
        $rows[] = [
            'uuid' => $id,
            'connection' => 'database',
            'queue' => $pick($queues),
            'payload' => $command === 'queue:retry' || mt_rand(0, 1) ? $rust($id) : $php($id),
            'exception' => "the bank didn't answer",
            'failed_at' => Carbon::parse(NOW)->subMinutes($pick([0, 59, 60, 61, 120, 1440, 4000]))->toDateTimeString(),
        ];
    }
    DB::table('failed_jobs')->insert($rows);

    $ids = [];
    for ($count = mt_rand(1, 4); $count > 0; $count--) {
        $ids[] = $rows !== [] && mt_rand(0, 3) ? $pick($rows)['uuid'] : $pick([$uuid(), '7', '0', 'all']);
    }
    $queue = $pick([null, null, null, '0', ...$queues]);
    $options = $queue === null ? [] : ["--queue={$queue}"];
    $arguments = match ($command) {
        'queue:failed' => [...$options, ...$pick([[], ['--json']])],
        'queue:retry' => [...$pick([[], ['all'], $ids, $ids]), ...$options],
        'queue:forget' => $ids,
        'queue:flush' => [...$pick([[], ['--hours=0'], ['--hours=1'], ['--hours=24']]), ...$options],
    };

    $line = implode(' ', [$command, ...$arguments]);
    $exit = Artisan::call($line);
    $cases[] = [
        'rows' => $rows,
        'command' => $line,
        'exit' => $exit,
        'output' => Artisan::output(),
        'left' => DB::table('failed_jobs')->orderBy('id')->pluck('uuid')->all(),
        'jobs' => DB::table('jobs')->orderBy('id')
            ->get(['queue', 'payload', 'attempts', 'reserved_at', 'available_at', 'created_at'])->all(),
    ];
    DB::rollBack();
}

echo json_encode(['now' => NOW, 'cases' => $cases], JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR), "\n";
