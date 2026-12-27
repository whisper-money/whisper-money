<?php

/*
 * What PHP's AI categorization makes of random users, for `ai_categorization_parity.rs`. No
 * provider is reached: `Http::fake()` plays Gemini (through laravel/ai) and TypeSafe's Jev, giving
 * each request a random answer, and every request with its answer is recorded so Rust can be given
 * the same answer for the same bytes.
 *
 * Each group of users runs with its own configuration (chunk size, Jev ratio, with or without a
 * TypeSafe key). Each user has a random category tree (up to four levels, every type and cashflow
 * direction, names in several scripts, some deleted), a few rules of their own, and transactions
 * in several currencies whose descriptions carry merchants in several scripts, slashes and line
 * separators. Then a few steps: `AiCategorizer::run()` over a random handful of their transactions,
 * or `AiCategorizer::backfill()` over all they left uncategorized. The answers are as messy as a
 * model's can be: indexes off the catalog, as strings, floats or booleans, confidences off the
 * scale or as text, unknown or repeated refs, missing fields, failures (overloaded, rate-limited,
 * rejected, unreachable, unreadable). Each step's outcomes, the deferred retries it queued, the
 * requests it sent and the user's rules, transactions and corrections after it are recorded.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-categorization-by-php.php \
 *         > rust/tests/fixtures/ai-categorization-by-php.json
 */

use App\Enums\CategoryCashflowDirection;
use App\Enums\CategoryType;
use App\Enums\RuleOrigin;
use App\Jobs\RetryTransientAiCategorizationJob;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\AiCategorizer;
use App\Services\Ai\CategorizationOutcome;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as HttpRequest;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Lottery;
use Illuminate\Support\Sleep;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261214);
Carbon::setTestNow('2026-12-01 10:00:00');
Sleep::fake();
config([
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_categorization.provider' => 'gemini',
    'ai_categorization.model' => 'gemini-flash-latest',
    'services.typesafe.model' => 'jev-latest',
    'services.typesafe.concurrency' => 20,
]);

$groups = [
    ['batch' => 50, 'ratio' => 0.0, 'key' => null, 'users' => 20],
    ['batch' => 3, 'ratio' => 1.0, 'key' => 'fixture-key', 'users' => 15],
    ['batch' => 2, 'ratio' => 0.5, 'key' => 'fixture-key', 'users' => 15],
    ['batch' => 1, 'ratio' => 0.4, 'key' => null, 'users' => 10],
];

$merchants = [
    'Mercadona', 'MERCADONA', 'Café Ñandú', 'amazon.es/compras', 'Uber.com', 'ДИКСИ', '日本食堂', 'Ζαχαροπλαστείο',
    "O'Brien's Pub", 'MÜLLER Drogerie', 'Lidl', 'Netflix', 'spotify AB', 'Glovo*Order', 'el corte inglés',
    'Straße Bäckerei', 'Ｆｕｌｌ ＳＨＯＰ', 'Burger King #456', '7-Eleven', '🍕 Pizza Place', "Línea\u{2028}rara",
    'Tab\there', 'Quote "Shop"', 'Back\\slash', 'IKEA', 'Repsol', 'Shell 0042',
];
$generic = ['Transferencia', 'Bizum recibido', 'Comisión mantenimiento', 'Retirada cajero 20/05', 'Pago', 'Nómina', ''];
$names = [
    'Alimentación', 'Supermercado', 'Ocio', 'Café ☕', 'Restaurantes', 'Transporte público', 'Gasolina', 'Hogar',
    'Casa/Jardín', 'Ἀρχαῖα', 'Подписки', '食費', 'Salud', 'Ropa > Calzado', 'Regalos "especiales"', 'Viajes',
    'Nómina', 'Intereses', 'Ahorro', 'Inversiones', 'Mascotas 🐶', "Raro\u{2029}nombre", 'Impuestos', 'Seguros',
    'Una categoría con un nombre larguísimo para ver cómo viaja entera en el catálogo del modelo',
];
$currencies = ['EUR', 'EUR', 'EUR', 'USD', 'JPY', 'KWD', 'BTC'];

/** A value, or the key missing altogether. */
$missing = new stdClass;
$field = function (array &$entry, string $key, mixed $value) use ($missing): void {
    if ($value !== $missing) {
        $entry[$key] = $value;
    }
};

$interaction = fn (string $text): array => ['status' => 200, 'body' => json_encode([
    'id' => 'interaction',
    'status' => 'completed',
    'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
])];
$error = fn (int $status, string $name): array => ['status' => $status, 'body' => json_encode([
    'error' => ['code' => $status, 'message' => "The model answered {$name}.", 'status' => $name],
])];

/** A random answer from Gemini to the categorization prompt in `$body`. */
$geminiAnswer = function (string $body) use ($pick, $maybe, $missing, $field, $interaction, $error): array|string {
    $roll = mt_rand(1, 100);
    if ($roll <= 4) {
        return $error(503, 'UNAVAILABLE');
    }
    if ($roll <= 6) {
        return $error(429, 'RESOURCE_EXHAUSTED');
    }
    if ($roll <= 9) {
        return $error(400, 'INVALID_ARGUMENT');
    }
    if ($roll <= 11) {
        return 'connection';
    }
    if ($roll <= 13) {
        return $interaction('Sorry, I cannot help with that.');
    }
    if ($roll <= 14) {
        return ['status' => 200, 'body' => json_encode(['status' => 'failed', 'errors' => [['code' => 'INTERNAL', 'message' => 'boom']]])];
    }

    $payload = json_decode(json_decode($body, true)['input'][0]['content'][0]['text'], true);
    $refs = array_column($payload['transactions'], 'ref');
    $size = count($payload['categories']);
    $index = fn (): mixed => $maybe(75) ? mt_rand(0, $size - 1) : $pick([
        $size, $size + 7, -1, null, (string) mt_rand(0, $size - 1), mt_rand(0, $size - 1) + 0.6, 'abc', true, false, ' 1', '1e1', $missing,
    ]);
    $confidence = fn (): mixed => $pick([
        round(mt_rand(0, 1000) / 1000, 3), round(mt_rand(0, 1000) / 1000, 3), mt_rand(0, 1_000_000) / 1_000_000,
        0.7, 0.6999, 0.85, 0.8495, 0.9995, 1, 0, 1.0, 200, -0.2, 1.0001, '0.93', 'abc', null, true, '1e-1', $missing,
    ]);
    $merchant = fn (): mixed => $pick([true, false, true, false, true, '0', '', 'false', 'yes', 0, 1, null, 0.0, $missing]);

    $results = [];
    foreach ($refs as $ref) {
        if ($maybe(8)) {
            continue;
        }
        $entry = ['ref' => $maybe(3) ? strtoupper($ref) : $ref];
        $field($entry, 'category_index', $index());
        $field($entry, 'confidence', $confidence());
        $field($entry, 'merchant_unambiguous', $merchant());
        $results[] = $entry;
        if ($maybe(3)) {
            $results[] = [...$entry, 'confidence' => $confidence()];
        }
    }
    if ($maybe(5)) {
        $results[] = ['ref' => '00000000-0000-0000-0000-000000000000', 'category_index' => 0, 'confidence' => 0.99, 'merchant_unambiguous' => true];
    }
    shuffle($results);

    $answer = match (true) {
        $maybe(5) => ['results' => array_combine(array_map(fn (int $at): string => "r{$at}", array_keys($results)), $results)],
        $maybe(2) => ['answers' => $results],
        $maybe(1) => ['results' => 'none'],
        default => ['results' => $results],
    };

    return $interaction(json_encode($answer));
};

/** A random answer from Jev to the request in `$body`; a flaky Jev fails more often. */
$jevAnswer = function (string $body, bool $flaky) use ($pick, $maybe, $missing, $field): array|string {
    if ($maybe($flaky ? 12 : 1)) {
        return ['status' => $pick([429, 500, 502, 503, 529]), 'body' => json_encode(['error' => 'busy'])];
    }
    if ($flaky && $maybe(3)) {
        return 'connection';
    }
    if ($maybe($flaky ? 4 : 1)) {
        return ['status' => $pick([401, 404, 422]), 'body' => json_encode(['error' => 'rejected'])];
    }

    $keys = array_map('strval', array_keys(json_decode($body, true)['questions']['category']['criteria']));
    $category = ['type' => 'choice', 'choice' => $maybe(75) ? $pick($keys) : $pick(['99', 'abc', ' 3', '1e1', '2.5', 3, 'none', '-1', ''])];
    $field($category, 'confidence', $pick([
        round(mt_rand(0, 1000) / 1000, 3), mt_rand(0, 1_000_000) / 1_000_000, 0.7, 0.6999, 0.95, 1, 0, 1.5, -0.1, '0.8', $missing,
    ]));
    $noul = ['type' => 'noul'];
    $field($noul, 'noul', $pick([mt_rand(0, 1000) / 1000, mt_rand(0, 1000) / 1000, 0.5, 0.4999, '0.7', $missing]));

    return ['status' => 200, 'body' => json_encode([
        'model' => 'jev-latest',
        'answers' => ['category' => $category, 'merchant_unambiguous' => $noul],
        'usage' => [],
    ])];
};

$exchanges = [];
$flaky = false;
Http::swap(new HttpFactory(app('events')));
Http::preventStrayRequests();
Http::fake(function (HttpRequest $request) use (&$exchanges, &$flaky, $geminiAnswer, $jevAnswer) {
    $answer = str_starts_with($request->url(), 'https://gemini.test/')
        ? $geminiAnswer($request->body())
        : $jevAnswer($request->body(), $flaky);
    $exchanges[] = ['url' => $request->url(), 'body' => $request->body(), 'response' => $answer];

    return $answer === 'connection' ? Http::failedConnection() : Http::response($answer['body'], $answer['status']);
});

$snapshotSql = <<<'SQL'
SELECT CAST(JSON_OBJECT(
    'rules', (SELECT JSON_ARRAYAGG(JSON_OBJECT(
        'priority', priority, 'title', title, 'origin', origin, 'rules', rules_json,
        'category', action_category_id, 'deleted', deleted_at IS NOT NULL
    )) FROM automation_rules WHERE user_id = ?),
    'transactions', (SELECT JSON_ARRAYAGG(JSON_OBJECT(
        'id', t.id, 'category', t.category_id, 'source', t.category_source,
        'rule', (SELECT priority FROM automation_rules a WHERE a.id = t.categorized_by_rule_id),
        'confidence', t.ai_confidence, 'suggested', t.ai_suggested_category_id,
        'suggested_at', t.ai_suggested_category_at IS NOT NULL, 'model', t.ai_model
    )) FROM transactions t WHERE t.user_id = ?),
    'corrections', (SELECT COUNT(*) FROM category_corrections WHERE user_id = ?)
) AS CHAR) AS snapshot
SQL;

/** The user's rows after a step, rules by priority and transactions by id. */
$snapshot = function (string $userId) use ($snapshotSql): array {
    $state = json_decode(DB::selectOne($snapshotSql, [$userId, $userId, $userId])->snapshot, true);
    $state['rules'] ??= [];
    $state['transactions'] ??= [];
    usort($state['rules'], fn (array $left, array $right): int => $left['priority'] <=> $right['priority']);
    usort($state['transactions'], fn (array $left, array $right): int => strcmp($left['id'], $right['id']));

    return $state;
};

$outcomes = fn (array $outcomes): array => array_map(fn (CategorizationOutcome $outcome): array => [
    'ref' => $outcome->transaction->id,
    'category' => $outcome->categoryId,
    'confidence' => $outcome->confidence,
    'merchant_unambiguous' => $outcome->merchantUnambiguous,
    'applied' => $outcome->applied,
], $outcomes);

$fixture = ['snapshot_sql' => $snapshotSql, 'groups' => []];
foreach ($groups as $group) {
    config([
        'ai_categorization.group_batch_size' => $group['batch'],
        'ai_categorization.jev_ratio' => $group['ratio'],
        'services.typesafe.key' => $group['key'],
        'services.typesafe.enabled' => $group['key'] !== null,
    ]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        DB::beginTransaction();
        $flaky = $maybe(25);
        $draws = array_map(fn (): bool => $maybe((int) round($group['ratio'] * 100)), range(1, 300));
        Lottery::fix($draws);

        $user = User::factory()->create(['onboarded_at' => now()]);
        $spaceId = $user->activeSpace()->id;
        $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
        $account = Account::factory()->create($owned);

        $unused = $names;
        shuffle($unused);
        $categories = [];
        foreach (range(1, mt_rand(1, 4)) as $count) {
            $type = $pick(CategoryType::cases());
            $direction = $pick(CategoryCashflowDirection::cases());
            $parent = null;
            foreach (range(1, $pick([1, 1, 2, 3, 4])) as $depth) {
                foreach (range(1, $depth === 1 ? 1 : mt_rand(1, 2)) as $sibling) {
                    $made = Category::factory()->create([
                        ...$owned,
                        'type' => $type,
                        'cashflow_direction' => $maybe(80) ? $direction : $pick(CategoryCashflowDirection::cases()),
                        'name' => array_pop($unused) ?? 'Extra '.mt_rand(1, 9999),
                        'parent_id' => $parent?->id,
                        'deleted_at' => $maybe(5) ? now() : null,
                    ]);
                    $categories[] = $made;
                }
                $parent = $made;
            }
        }

        $transactionIds = [];
        foreach (range(1, mt_rand(3, 30)) as $count) {
            $merchant = $maybe(80) ? $pick($merchants) : null;
            $field = $merchant === null ? null : $pick(['creditor_name', 'debtor_name', null]);
            $transactionIds[] = Transaction::factory()->create([
                ...$owned,
                'account_id' => $account->id,
                'description' => $merchant === null ? $pick($generic) : $pick(['', 'COMPRA ', 'Bizum a ']).$merchant.$pick(['', ' 15/06', ' *1234']),
                ...($maybe(25) ? ['source_description' => $pick(['', '0', $pick($merchants).' 1234', $pick($generic)])] : []),
                'creditor_name' => $field === 'creditor_name' ? $merchant : ($maybe(5) ? '' : null),
                'debtor_name' => $field === 'debtor_name' ? $merchant : null,
                'amount' => $maybe(3) ? 0 : ($maybe(80) ? -1 : 1) * $pick([mt_rand(1, 99), mt_rand(100, 90_000), mt_rand(1, 3_000_000_000)]),
                'currency_code' => $pick($currencies),
                'transaction_date' => '2026-'.str_pad((string) mt_rand(1, 11), 2, '0', STR_PAD_LEFT).'-'.str_pad((string) mt_rand(1, 28), 2, '0', STR_PAD_LEFT),
                'category_id' => $maybe(20) ? $pick($categories)->id : null,
                'deleted_at' => $maybe(5) ? now() : null,
            ])->id;
        }
        // Rows the user renamed carry the text they arrived with; the backfill hasn't reached a few.
        DB::table('transactions')->whereIn('id', array_filter($transactionIds, fn (): bool => $maybe(10)))->update(['source_description' => null]);

        foreach (range(1, mt_rand(0, 2)) as $priority) {
            AutomationRule::query()->create([
                ...$owned,
                'title' => 'Mine '.$priority,
                'priority' => $priority,
                'origin' => RuleOrigin::User,
                'rules_json' => ['in' => [mb_strtolower(explode(' ', $pick($merchants))[0]), ['var' => 'description']]],
                'action_category_id' => $pick($categories)->id,
            ]);
        }

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$spaceId]),
            $insert('space_user', 'space_id', [$spaceId]),
            $insert('accounts', 'id', [$account->id]),
            $insert('categories', 'user_id', [$user->id]),
            $insert('transactions', 'id', $transactionIds),
            $insert('automation_rules', 'user_id', [$user->id]),
        ]));

        $steps = [];
        foreach (range(1, mt_rand(2, 5)) as $count) {
            $exchanges = [];
            if ($maybe(65)) {
                $live = Transaction::query()->where('user_id', $user->id)->pluck('id')->all();
                shuffle($live);
                $ids = array_slice($live, 0, mt_rand(1, min(8, count($live))));
                $chosen = Transaction::query()->whereIn('id', $ids)->get()->sortBy(fn (Transaction $transaction): int => array_search($transaction->id, $ids, true))->values();
                $step = ['op' => 'run', 'ids' => $ids, 'result' => $outcomes(app(AiCategorizer::class)->run($user, $chosen))];
            } else {
                $progress = [];
                $reached = app(AiCategorizer::class)->backfill($user, function (int $processed, int $total, int $applied) use (&$progress): void {
                    $progress[] = [$processed, $total, $applied];
                });
                $step = ['op' => 'backfill', 'result' => ['progress' => $progress, 'reached' => $reached]];
            }
            $step['retries'] = Queue::pushed(RetryTransientAiCategorizationJob::class, fn (RetryTransientAiCategorizationJob $job): bool => $job->user->id === $user->id)->count();
            $step['exchanges'] = $exchanges;
            $step['state'] = $snapshot($user->id);
            $steps[] = $step;
        }

        $scenarios[] = ['user' => $user->id, 'flaky' => $flaky, 'draws' => $draws, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true]), 'scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
