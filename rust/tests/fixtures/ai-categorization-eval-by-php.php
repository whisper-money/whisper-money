<?php

/*
 * What PHP's `ai:categorization-eval` sends and writes for random ledgers, for
 * `ai_categorization_eval_parity.rs`. No provider is reached: `Http::fake()` plays Gemini (through
 * laravel/ai) and Jev, answering each request with a scripted reply, and every request is recorded
 * with its reply so Rust can be given the same reply for the same bytes.
 *
 * Each case builds a ledger: users with and without an active AI consent (revoked, an old version,
 * a deleted user), nested categories of both directions, and transactions categorized by hand,
 * by a rule or by the AI, some deleted, with empty or repeated descriptions, signed amounts in
 * several currencies and merchant names. It runs the command with random options (backends, seed,
 * one user, another Gemini model) and records the requests sent, the
 * exit code, the CSV the run wrote, the figures it printed (token counts and costs) and the errors it
 * warned of. The models
 * answer with right, wrong, missing, out-of-range and malformed results, billing random usage,
 * and sometimes fail (overloaded, unreachable, rejected).
 *
 * The sample and per-user caps never cut the sample here: `ORDER BY RAND(seed)` numbers the rows in
 * the order MySQL's plan reads them, which InnoDB's statistics steer, so which rows a cut keeps is
 * not reproducible even between two PHP runs. Without a cut the order is moot: the sample is sent
 * in id order.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-categorization-eval-by-php.php \
 *         > rust/tests/fixtures/ai-categorization-eval-by-php.json
 */

use App\Enums\CategoryCashflowDirection;
use App\Enums\CategorySource;
use App\Enums\CategoryType;
use App\Models\Account;
use App\Models\AiConsent;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Sleep;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261219);
$storage = sys_get_temp_dir().'/ai-eval-fixture-'.getmypid();
$app->useStoragePath($storage);
Sleep::fake();
config([
    'logging.default' => 'null',
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_categorization.provider' => 'gemini',
    'ai_categorization.model' => 'gemini-2.5-flash',
    'ai_categorization.group_batch_size' => 4,
    'services.typesafe.key' => 'fixture-key',
    'services.typesafe.enabled' => true,
    'services.typesafe.model' => 'jev-1.13.0',
]);
Http::preventStrayRequests();

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;
$uuid = fn (): string => sprintf('%08x-%04x-4%03x-a%03x-%012x', mt_rand(0, 0xFFFFFFFF), mt_rand(0, 0xFFFF), mt_rand(0, 0xFFF), mt_rand(0, 0xFFF), mt_rand(0, 0xFFFFFFFFFFFF));

/** A reply to a request: an answer for every ref it carries, a failed status, or `connection` for an unreachable host. */
$reply = function (string $url, string $body) use ($pick, $chance): array|string {
    if ($chance(0.06)) {
        return $pick([
            ['status' => 503, 'body' => json_encode(['error' => ['message' => 'overloaded']])],
            ['status' => 400, 'body' => json_encode(['error' => ['message' => 'bad']])],
            'connection',
        ]);
    }

    if (str_contains($url, 'typesafe')) {
        $state = json_decode($body, true);
        $choices = $state['questions']['category']['criteria'] ?? [];
        $choice = $choices === [] || $chance(0.1) ? 'none' : (string) $pick(array_keys($choices));

        return ['status' => 200, 'body' => json_encode([
            'model' => 'jev-1.13.0',
            'answers' => [
                'category' => ['type' => 'choice', 'choice' => $choice, 'confidence' => mt_rand(0, 100) / 100],
                'merchant_unambiguous' => ['type' => 'noul', 'noul' => mt_rand(0, 100) / 100],
            ],
            'usage' => ['input_tokens' => mt_rand(100, 5000), 'output_tokens' => mt_rand(0, 3)],
        ])];
    }

    $prompt = json_decode(json_decode($body, true)['input'][0]['content'][0]['text'] ?? '{}', true);
    $results = [];
    foreach ($prompt['transactions'] ?? [] as $transaction) {
        if ($chance(0.12)) {
            continue;
        }
        $results[] = array_filter([
            'ref' => $transaction['ref'],
            'category_index' => $chance(0.1) ? $pick([null, 999, -1]) : mt_rand(0, max(0, count($prompt['categories'] ?? []) - 1)),
            'confidence' => $chance(0.05) ? null : $pick([0.2, 0.5, 0.69, 0.7, 0.85, 0.9, 0.95, 0.99, 1.0]),
            'merchant_unambiguous' => $chance(0.5),
        ], fn ($value): bool => $value !== null);
    }
    $text = json_encode(['results' => $results]);
    $usage = ['total_input_tokens' => mt_rand(1000, 90000), 'total_output_tokens' => mt_rand(10, 900)];
    if ($chance(0.5)) {
        $usage['total_thought_tokens'] = mt_rand(0, 4000);
    }

    return ['status' => 200, 'body' => json_encode([
        'id' => 'interaction',
        'status' => 'completed',
        'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
        'usage' => $usage,
    ])];
};

$exchanges = [];
Http::fake(function ($request) use (&$exchanges, $reply) {
    $answer = $reply($request->url(), $request->body());
    $exchanges[] = ['url' => $request->url(), 'body' => $request->body(), 'reply' => $answer];
    if ($answer === 'connection') {
        return Http::failedConnection('cURL error 7: Failed to connect');
    }

    return Http::response($answer['body'], $answer['status']);
});

$descriptions = ['mercadona compra', 'burger king', 'netflix.com', 'nómina diciembre', 'transferencia a ana', 'café', 'amazon mktplace', 'repsol 1234', 'alquiler', ''];
$result = ['cases' => []];

for ($number = 0; $number < 40; $number++) {
    DB::beginTransaction();
    // `--gemini-model` sets the model for the rest of the process: each case starts from the default.
    config(['ai_categorization.model' => 'gemini-2.5-flash']);
    Carbon::setTestNow(Carbon::create(2026, 12, 1 + $number % 28, 10, $number, 0, 'UTC'));
    File::deleteDirectory($storage.'/app/private/ai-eval');

    $ledger = ['users' => [], 'categories' => [], 'transactions' => [], 'consents' => []];
    for ($u = 0, $count = mt_rand(1, 4); $u < $count; $u++) {
        $user = ['id' => $uuid(), 'email' => Str::lower(Str::random(10)).'@example.test', 'deleted' => $chance(0.07)];
        $ledger['users'][] = $user;
        User::factory()->create(['id' => $user['id'], 'email' => $user['email']]);

        $consent = $pick(['active', 'active', 'active', 'active', 'active', 'revoked', 'old', null]);
        if ($consent !== null) {
            $row = [
                'id' => $uuid(),
                'user_id' => $user['id'],
                'version' => $consent === 'old' ? 'legacy-0' : (string) config('ai_suggestions.consent_version'),
                'revoked' => $consent === 'revoked',
            ];
            $ledger['consents'][] = $row;
            AiConsent::factory()->create([
                'id' => $row['id'],
                'user_id' => $row['user_id'],
                'version' => $row['version'],
                'revoked_at' => $row['revoked'] ? now() : null,
            ]);
        }

        $categories = [];
        for ($c = 0, $many = mt_rand(1, 6); $c < $many; $c++) {
            $inflow = $chance(0.3);
            $category = [
                'id' => $uuid(),
                'user_id' => $user['id'],
                'name' => $pick(['Groceries', 'Restaurants', 'Salary', 'Rent', 'Fuel', 'Streaming', 'Café & bar', 'Ocio / cine']).' '.$c,
                'type' => ($inflow ? CategoryType::Income : CategoryType::Expense)->value,
                'cashflow_direction' => ($inflow ? CategoryCashflowDirection::Inflow : CategoryCashflowDirection::Outflow)->value,
                'parent_id' => $categories !== [] && $chance(0.25) ? $pick($categories)['id'] : null,
            ];
            $categories[] = $category;
            $ledger['categories'][] = $category;
            Category::factory()->create($category);
        }

        $account = Account::factory()->for(User::find($user['id']))->create();
        for ($t = 0, $many = mt_rand(0, 24); $t < $many; $t++) {
            $category = $pick($categories);
            $transaction = [
                'id' => $uuid(),
                'user_id' => $user['id'],
                'account_id' => $account->id,
                'category_id' => $chance(0.08) ? null : $category['id'],
                'category_source' => $pick([CategorySource::Manual, CategorySource::Manual, CategorySource::Manual, CategorySource::Rule, CategorySource::Ai])->value,
                'description' => $chance(0.2) ? $pick($descriptions) : $pick($descriptions).' '.mt_rand(1, 400),
                'source_description' => $chance(0.25) ? $pick($descriptions).' '.mt_rand(1, 400) : null,
                'amount' => $pick([-1, 1]) * mt_rand(1, 250000),
                'currency_code' => $pick(['EUR', 'EUR', 'USD', 'JPY', 'KWD']),
                'creditor_name' => $chance(0.3) ? 'Mercadona S.A.' : null,
                'debtor_name' => $chance(0.1) ? 'Ana' : null,
                'deleted' => $chance(0.08),
            ];
            $ledger['transactions'][] = $transaction;
            Transaction::factory()->create([
                ...array_diff_key($transaction, ['deleted' => true]),
                'deleted_at' => $transaction['deleted'] ? now() : null,
            ]);
        }
        if ($user['deleted']) {
            User::find($user['id'])->delete();
        }
    }

    $options = [
        '--backend' => $pick([['gemini'], ['jev'], [], ['jev', 'gemini']]),
        '--seed' => mt_rand(1, 1000000),
        '--sample' => $pick([300, 100]),
        '--per-user' => $pick([30, 50]),
    ];
    if ($chance(0.2)) {
        $options['--user'] = $pick($ledger['users'])[$pick(['id', 'email'])];
    }
    if ($chance(0.2)) {
        $options['--gemini-model'] = 'gemini-2.5-flash-lite';
    }

    $exchanges = [];
    $exit = Artisan::call('ai:categorization-eval', [...$options, '--no-interaction' => true]);
    $output = Artisan::output();
    $csv = collect(File::glob($storage.'/app/private/ai-eval/*.csv'))->map(fn (string $path): string => File::get($path))->first();
    preg_match_all('/\$[0-9]+\.[0-9]{4}|[0-9][0-9,]* \/ [0-9][0-9,]*(?= *[│|])/u', $output, $figures);
    preg_match_all('/(?:gemini|jev): [0-9]+× .*$/mu', $output, $errors);

    $result['cases'][] = [
        'now' => now()->format('Y-m-d\TH:i:s\Z'),
        'ledger' => $ledger,
        'options' => $options,
        'exchanges' => $exchanges,
        'exit' => $exit,
        'csv' => $csv,
        'figures' => $figures[0],
        'errors' => $errors[0],
    ];

    DB::rollBack();
}

File::deleteDirectory($storage);

echo json_encode($result, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";
