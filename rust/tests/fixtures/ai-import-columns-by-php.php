<?php

/*
 * What PHP answers random calls to `POST /api/import/column-suggestions` with, for
 * `ai_import_columns_parity.rs`. No provider is reached: `Http::fake()` plays TypeSafe's Jev,
 * giving each request a random answer, and every request with its answer is recorded so Rust can
 * be given the same answer for the same bytes.
 *
 * Each group of users runs with its own configuration (confidence bar, attempts, the gate's
 * switches). Each user, with an account or two (one deleted) and another user's account at hand,
 * sends a few files' layouts through the HTTP kernel: headers in several scripts, repeated, blank
 * or missing, shapes of every kind, an account of theirs or not, and now and then a layout sent
 * again (served from the cache). A share of the calls is malformed: unknown kinds, a broker file,
 * columns keyed by name, too many, oversized, non-string, cell values slipped in, fields beyond the
 * three accepted (in the body or the query string). Jev's answers are as messy as a model's can
 * be: choices off the file, as numbers or text, confidences off the scale or missing, answers
 * that aren't an object, unreadable bodies, and failures (rate-limited, overloaded, rejected,
 * unreachable). Each call's status and JSON, and the requests it sent, are recorded. Regenerate
 * from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-import-columns-by-php.php \
 *         > rust/tests/fixtures/ai-import-columns-by-php.json
 */

use App\Models\Account;
use App\Models\User;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as HttpRequest;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Sleep;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261215);
Carbon::setTestNow('2026-12-01 10:00:00');
Sleep::fake();
config([
    'app.debug' => false,
    'cache.default' => 'array',
    'subscriptions.enabled' => false,
    'services.typesafe.key' => 'fixture-key',
    'services.typesafe.enabled' => true,
    'services.typesafe.model' => 'jev-latest',
]);

$groups = [
    ['min_confidence' => 0.5, 'attempts' => 2, 'enabled' => true, 'users' => 40],
    ['min_confidence' => 0.8, 'attempts' => 3, 'enabled' => true, 'users' => 30],
    ['min_confidence' => 0.0, 'attempts' => 1, 'enabled' => true, 'users' => 30],
    ['min_confidence' => 0.5, 'attempts' => 2, 'enabled' => false, 'users' => 5],
];

$headers = [
    'Fecha', 'Fecha operación', 'Fecha valor', 'F. Valor', 'Concepto', 'Descripción', 'Importe', 'Importe (€)', 'Saldo',
    'Divisa', 'Moneda', 'Beneficiario', 'Ordenante', 'Tipo', 'Af Bij', 'Date', 'Booking date', 'Description', 'Amount',
    'Balance', 'Currency', 'Payee', 'Payer', 'Debit/Credit', 'Notes', 'Referencia', 'Дата', 'Сумма', '日付', '金額',
    'Ημερομηνία', 'Valor "neto"', 'Saldo/disponible', 'Back\\slash', '💶 Importe', 'Market value', 'Invested', 'Value',
];
$shapes = [
    'date (dd/mm/yyyy)', 'date (yyyy-mm-dd)', 'date (mm/dd/yyyy), value date', 'text, avg 24 chars, distinct values',
    'text, avg 12 chars, mostly distinct values', 'text, 2 distinct values', 'number, 2 decimals, mixed signs',
    'number, 2 decimals, all positive', 'number, 0 decimals, all negative', 'currency code', 'empty', 'mixed',
];

/** A value, or the key missing altogether. */
$missing = new stdClass;
$field = function (array &$entry, string $key, mixed $value) use ($missing): void {
    if ($value !== $missing) {
        $entry[$key] = $value;
    }
};

/** A layout's columns, as the client sends them, now and then malformed. */
$columnsFor = function (bool $messy) use ($pick, $maybe, $headers, $shapes, $missing, $field): mixed {
    if ($messy && $maybe(10)) {
        return $pick([[], 'Fecha,Importe', 7, null, array_fill(0, 61, ['header' => 'A', 'shape' => 'text']), $missing]);
    }
    $columns = [];
    foreach (range(1, mt_rand(1, 10)) as $count) {
        if ($messy && $maybe(4)) {
            $columns[] = $pick([null, 'Fecha', [], ['Fecha', 'date']]);

            continue;
        }
        $column = [];
        $field($column, 'header', $maybe(85) ? $pick($headers) : $pick([
            '', '   ', null, ' Fecha ', str_repeat('h', 120), ...($messy ? [str_repeat('h', 121), ['x'], 5, true, $missing] : []),
        ]));
        $field($column, 'shape', $maybe(95) ? $pick($shapes) : $pick([
            ' date (yyyy-mm-dd) ', str_repeat('s', 120), ...($messy ? ['', null, str_repeat('s', 121), 12, ['text'], $missing] : []),
        ]));
        if ($messy && $maybe(5)) {
            $column['sample'] = $pick(['Mercadona', '-12.40']);
        }
        $columns[] = $column;
    }
    if ($messy && $maybe(8)) {
        return array_combine(array_map(fn (int $at): string => "c{$at}", array_keys($columns)), $columns);
    }

    return $columns;
};

/** A random answer from Jev to the column question in `$body`; a flaky Jev fails more often. */
$jevAnswer = function (string $body, bool $flaky) use ($pick, $maybe, $missing, $field): array|string {
    if ($maybe($flaky ? 25 : 2)) {
        return ['status' => $pick([429, 500, 502, 503, 529]), 'body' => json_encode(['error' => 'busy'])];
    }
    if ($maybe($flaky ? 8 : 1)) {
        return 'connection';
    }
    if ($maybe($flaky ? 6 : 1)) {
        return ['status' => $pick([401, 404, 422]), 'body' => json_encode(['error' => 'rejected'])];
    }
    if ($maybe(2)) {
        return ['status' => 200, 'body' => $pick(['oops', '', 'null', '[]'])];
    }

    $questions = json_decode($body, true)['questions'];
    $width = count(json_decode($body, true)['state']['columns']);
    $answers = [];
    foreach (array_keys($questions) as $name) {
        if ($maybe(8)) {
            continue;
        }
        if ($maybe(3)) {
            $answers[$name] = $pick(['0', 'none', 3, null, []]);

            continue;
        }
        $answer = [];
        $field($answer, 'choice', $maybe(75)
            ? $pick([(string) mt_rand(0, $width - 1), (string) mt_rand(0, $width - 1), 'none'])
            : $pick([(string) ($width + 2), '-1', ' 1', '1 ', '1.7', 1, 0.0, 'abc', '', 'None', null, true, $missing]));
        $field($answer, 'confidence', $pick([
            round(mt_rand(0, 1000) / 1000, 3), round(mt_rand(0, 1000) / 1000, 3), mt_rand(0, 1_000_000) / 1_000_000,
            0.5, 0.4999, 0.8, 0.7999, 1, 0, 1.0, 1.5, -0.2, '0.93', '1e-1', 'abc', null, true, [], $missing,
        ]));
        $answers[$name] = $answer;
    }

    $shaped = match (true) {
        $maybe(3) => ['model' => 'jev-latest'],
        $maybe(2) => ['answers' => 'oops'],
        $maybe(2) => ['answers' => array_values($answers)],
        default => ['model' => 'jev-latest', 'answers' => $answers, 'usage' => []],
    };

    return ['status' => 200, 'body' => json_encode($shaped)];
};

$exchanges = [];
$flaky = false;
Http::swap(new HttpFactory(app('events')));
Http::preventStrayRequests();
Http::fake(function (HttpRequest $request) use (&$exchanges, &$flaky, $jevAnswer) {
    $answer = $jevAnswer($request->body(), $flaky);
    $exchanges[] = ['url' => $request->url(), 'body' => $request->body(), 'response' => $answer];

    return $answer === 'connection' ? Http::failedConnection() : Http::response($answer['body'], $answer['status']);
});

$kernel = app(Kernel::class);
/** One call through the HTTP kernel as `$user`: its status and JSON. */
$call = function (User $user, string $uri, array $body) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    $request = Request::create($uri, 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
    ], json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);

    return ['status' => $response->getStatusCode(), 'json' => json_decode($response->getContent(), true)];
};

DB::beginTransaction();
$stranger = User::factory()->create();
$strangerAccount = Account::factory()->create(['user_id' => $stranger->id]);
$fixture = ['sql' => array_values(array_filter([
    $insert('users', 'id', [$stranger->id]),
    $insert('spaces', 'id', [$stranger->activeSpace()->id]),
    $insert('space_user', 'space_id', [$stranger->activeSpace()->id]),
    $insert('accounts', 'id', [$strangerAccount->id]),
])), 'groups' => []];
$counts = ['calls' => 0, 'malformed' => 0];

foreach ($groups as $group) {
    config([
        'ai_import_mapping.min_confidence' => $group['min_confidence'],
        'ai_import_mapping.attempts' => $group['attempts'],
        'ai_import_mapping.enabled' => $group['enabled'],
        'ai_import_mapping.free_users_enabled' => true,
    ]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        DB::beginTransaction();
        $flaky = $maybe(25);
        $user = User::factory()->create(['onboarded_at' => now()]);
        $owned = ['user_id' => $user->id, 'space_id' => $user->activeSpace()->id];
        $account = Account::factory()->create($owned);
        $deleted = Account::factory()->create([...$owned, 'deleted_at' => now()]);

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$owned['space_id']]),
            $insert('space_user', 'space_id', [$owned['space_id']]),
            $insert('accounts', 'user_id', [$user->id]),
        ]));

        $steps = [];
        $sent = [];
        foreach (range(1, mt_rand(2, 8)) as $count) {
            $exchanges = [];
            $messy = $maybe(30);
            if ($sent !== [] && $maybe(20)) {
                $body = $pick($sent);
            } else {
                $body = [];
                $field($body, 'kind', ! $messy || $maybe(70) ? $pick(['transaction', 'transaction', 'balance']) : $pick([
                    'broker', 'loan', 'Transaction', '', null, 5, ['transaction'], $missing,
                ]));
                $field($body, 'columns', $columnsFor($messy));
                if ($maybe(30)) {
                    $field($body, 'account_id', $maybe(70) ? $account->id : $pick([
                        strtoupper($account->id), $deleted->id, $strangerAccount->id, (string) Str::uuid(), 'not-a-uuid', null, '', 7,
                    ]));
                }
                if ($messy && $maybe(10)) {
                    $body[$pick(['rows', 'sample', 'account'])] = [['Mercadona', '-12.40']];
                }
                $sent[] = $body;
            }
            $uri = $messy && $maybe(5) ? '/api/import/column-suggestions?debug=1&rows[]=x' : '/api/import/column-suggestions';

            $response = $call($user, $uri, $body);
            $counts['calls']++;
            $counts['malformed'] += $response['status'] === 422 ? 1 : 0;
            $steps[] = ['uri' => $uri, 'body' => $body, 'response' => $response, 'exchanges' => $exchanges];
        }

        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true]), 'scenarios' => $scenarios];
}

DB::rollBack();
fwrite(STDERR, json_encode($counts)."\n");
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
