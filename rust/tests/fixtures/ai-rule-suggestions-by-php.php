<?php

/*
 * What PHP's AI rule suggestions make of random users, for `ai_rule_suggestions_parity.rs`. No
 * provider is reached: `Http::fake()` plays Gemini (through laravel/ai), giving each request a
 * random answer, and every request with its answer is recorded so Rust can be given the same answer
 * for the same bytes.
 *
 * Each group of users runs with its own configuration (group sizes, batch size, confidence floor,
 * over-broad and noise fractions). Each user has a random category tree (every type, names in
 * several scripts, some deleted) and transactions from a small pool of merchants, so that they
 * group: creditors, debtors or descriptions only, in several scripts and cases, with digits,
 * references, month names and stray whitespace; some categorized, some deleted, some estimates.
 * Earlier runs of theirs, completed or not and of any age, hold off a new one or don't. Then a few
 * steps: the availability (count, eligibility, throttle), the groups and category options the
 * aggregator builds, or a whole `GenerateRuleSuggestions::run()`. The model's answers are as messy
 * as a model's can be: tokens cased, padded, too short, absent from every transaction or in all of
 * them; unknown fields and operators; categories unknown, of the wrong direction or new, with
 * blank, padded or too long names; confidences off the scale or as text; failures (overloaded,
 * rejected, unreachable, unreadable), and on some runs every one of them. Each run's row and its suggestions are recorded.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-rule-suggestions-by-php.php \
 *         > rust/tests/fixtures/ai-rule-suggestions-by-php.json
 */

use App\Enums\CategoryCashflowDirection;
use App\Enums\CategoryType;
use App\Enums\SuggestionRunStatus;
use App\Models\Account;
use App\Models\Category;
use App\Models\Label;
use App\Models\SuggestionRun;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\GenerateRuleSuggestions;
use App\Services\Ai\RuleSuggestionAggregator;
use App\Services\Ai\RuleSuggestionAvailability;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as HttpRequest;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261215);
Carbon::setTestNow('2026-12-01 10:00:00');
config([
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_suggestions.provider' => 'gemini',
    'ai_suggestions.model' => 'gemini-flash-latest',
]);

$groups = [
    ['min_group_count' => 2, 'max_groups_sent' => 500, 'group_batch_size' => 50, 'confidence_floor' => 0.3, 'overbroad_fraction' => 0.4, 'noise_token_fraction' => 0.02, 'eligibility_min_transactions' => 40, 'throttle_days' => 30, 'users' => 20],
    ['min_group_count' => 3, 'max_groups_sent' => 5, 'group_batch_size' => 2, 'confidence_floor' => 0.7, 'overbroad_fraction' => 0.25, 'noise_token_fraction' => 0.1, 'eligibility_min_transactions' => 10, 'throttle_days' => 7, 'users' => 15],
    ['min_group_count' => 1, 'max_groups_sent' => 15, 'group_batch_size' => 1, 'confidence_floor' => 0.5, 'overbroad_fraction' => 0.6, 'noise_token_fraction' => 0.0, 'eligibility_min_transactions' => 25, 'throttle_days' => 60, 'users' => 15],
    ['min_group_count' => 0, 'max_groups_sent' => 3, 'group_batch_size' => 4, 'confidence_floor' => 0.0, 'overbroad_fraction' => 1.0, 'noise_token_fraction' => 0.3, 'eligibility_min_transactions' => 0, 'throttle_days' => 0, 'users' => 15],
];

$merchants = [
    'MERCADONA', 'Mercadona', 'mercadona ', 'Café Ñandú', 'amazon.es/compras', 'UBER *TRIP', 'ДИКСИ', 'Диксі', '日本食堂',
    'Ζαχαροπλαστείο', "O'Brien's Pub", 'MÜLLER Drogerie', 'Lidl', 'LIDL  ', 'Netflix', 'NETFLIX.COM', 'spotify AB',
    'Glovo*Order', 'el corte inglés', 'Straße Bäckerei', 'Ｆｕｌｌ ＳＨＯＰ', 'Burger King #456', '7-Eleven',
    '🍕 Pizza Place', "Tab\there", 'IKEA', 'Repsol', 'Shell 0042', 'H&M', 'ABN', 'Endesa', 'Endesa Energia', '0',
];
$noise = ['', ' COMPRA', ' 15/06', ' *1234', ' REF 8823', ' enero', ' ENE', ' tarj', ' 00012', ' Madrid', ' Bizum', ' ES'];
$names = [
    'Alimentación', 'Supermercado', 'Ocio', 'Café ☕', 'Restaurantes', 'Transporte público', 'Gasolina', 'Hogar',
    'Casa/Jardín', 'Ἀρχαῖα', 'Подписки', '食費', 'Salud', 'Ropa > Calzado', 'Regalos "especiales"', 'Viajes',
    'Nómina', 'Intereses', 'Ahorro', 'Inversiones', 'Mascotas 🐶', 'Impuestos', 'Seguros',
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

/** A token the model could make of a group: the key, a word of it or of a sample, cased and padded. */
$tokenFor = function (array $group) use ($pick, $maybe): mixed {
    $words = preg_split('/\s+/', trim($group['key'].' '.implode(' ', $group['samples']))) ?: [''];
    $token = $maybe(50) ? $group['key'] : $pick($words);
    if ($maybe(15)) {
        $token = mb_strtoupper($token);
    }
    if ($maybe(10)) {
        $token = ' '.$token."\t";
    }
    if ($maybe(8)) {
        $token = mb_substr($token, 0, mt_rand(1, 4));
    }

    return $maybe(5) ? $pick(['zzzzz', 'a', '', null, 12345, 'e', 'es']) : $token;
};

/** A random answer from Gemini to the rule-suggestion prompt in `$body`. */
$geminiAnswer = function (string $body, bool $failing) use ($pick, $maybe, $missing, $field, $interaction, $error, $tokenFor): array|string {
    $roll = $failing ? mt_rand(1, 14) : mt_rand(1, 100);
    if ($roll <= 4) {
        return $error(503, 'UNAVAILABLE');
    }
    if ($roll <= 6) {
        return $error(429, 'RESOURCE_EXHAUSTED');
    }
    if ($roll <= 9) {
        // Guzzle quotes the first 120 bytes of the body, without a character cut in half, and none
        // of a body it can't print.
        return $pick([
            $error(400, 'INVALID_ARGUMENT'),
            $error(404, str_repeat('ñ', mt_rand(30, 60))),
            $error(400, 'BAD'.str_repeat('x', mt_rand(40, 80))),
            ['status' => 500, 'body' => ''],
            ['status' => 400, 'body' => "bad\x01request"],
            ['status' => 422, 'body' => 'not json at all'],
        ]);
    }
    if ($roll <= 11) {
        return 'connection';
    }
    if ($roll <= 13) {
        return $interaction('Sorry, I cannot help with that.');
    }

    $payload = json_decode(json_decode($body, true)['input'][0]['content'][0]['text'], true);
    $categoryIds = array_column($payload['categories'], 'id');
    $suggestions = [];
    foreach ($payload['transaction_groups'] as $group) {
        if ($maybe(15)) {
            continue;
        }
        foreach (range(1, $pick([1, 1, 1, 2, 3])) as $count) {
            $entry = [];
            $field($entry, 'group_key', $maybe(85) ? $group['key'] : $pick(['', 'other', null, 7, $missing]));
            $field($entry, 'match_field', $maybe(85) ? $group['field'] : $pick(['description', 'creditor_name', 'debtor_name', 'notes', '', null, 3, $missing]));
            $field($entry, 'match_operator', $pick(['contains', 'contains', 'equals', 'equals', 'EQUALS', 'starts_with', null, $missing]));
            $field($entry, 'match_token', $tokenFor($group));
            if ($categoryIds !== [] && $maybe(65)) {
                $entry['category_id'] = $pick($categoryIds);
            } else {
                $field($entry, 'category_id', $pick(['', '', '00000000-0000-0000-0000-000000000000', 'abc', null, $missing]));
                $field($entry, 'new_category_name', $pick([
                    'Streaming', '  Suscripciones  ', 'Café', 'Streaming', '', '   ', str_repeat('x', 256), str_repeat('ñ', 255), 0, null, $missing,
                ]));
                $field($entry, 'new_category_direction', $pick(['inflow', 'outflow', 'outflow', 'both', '', null, $missing]));
            }
            $field($entry, 'confidence', $pick([
                round(mt_rand(0, 1000) / 1000, 3), round(mt_rand(0, 1000) / 1000, 3), mt_rand(0, 1_000_000) / 1_000_000,
                0.7, 0.6999, 0.3, 0.2999, 0.95, 1, 0, 1.0, 1.5, -0.2, '0.93', 'abc', null, true, $missing,
            ]));
            $suggestions[] = $entry;
        }
    }
    shuffle($suggestions);

    $answer = match (true) {
        $maybe(4) => ['suggestions' => array_combine(array_map(fn (int $at): string => "s{$at}", array_keys($suggestions)), $suggestions)],
        $maybe(3) => ['rules' => $suggestions],
        $maybe(2) => ['suggestions' => 'none'],
        default => ['suggestions' => $suggestions],
    };

    return $interaction(json_encode($answer));
};

$exchanges = [];
$failing = false;
Http::swap(new HttpFactory(app('events')));
Http::preventStrayRequests();
Http::fake(function (HttpRequest $request) use (&$exchanges, &$failing, $geminiAnswer) {
    $answer = $geminiAnswer($request->body(), $failing);
    $exchanges[] = ['url' => $request->url(), 'body' => $request->body(), 'response' => $answer];

    return $answer === 'connection' ? Http::failedConnection() : Http::response($answer['body'], $answer['status']);
});

/** A run's row and its suggestions, these sorted by their matcher. */
$runState = function (SuggestionRun $run): array {
    $run->refresh();
    $suggestions = DB::table('rule_suggestions')->where('suggestion_run_id', $run->id)
        ->get(['group_key', 'match_field', 'match_operator', 'match_token', 'proposed_category_id', 'new_category_name',
            'new_category_parent_id', 'new_category_direction', 'confidence', 'group_size', 'sample_descriptions', 'status'])
        ->map(fn (object $row): array => [...(array) $row, 'sample_descriptions' => json_decode($row->sample_descriptions, true)])
        ->sortBy(fn (array $row): string => $row['match_field'].'|'.$row['match_operator'].'|'.$row['match_token'])
        ->values()
        ->all();

    return [
        'status' => $run->status->value,
        'transactions_considered' => $run->transactions_considered,
        'merchants_considered' => $run->merchants_considered,
        'suggestions_count' => $run->suggestions_count,
        'error' => $run->error,
        'suggestions' => $suggestions,
    ];
};

$fixture = ['groups' => []];
foreach ($groups as $group) {
    config(collect($group)->except('users')->mapWithKeys(fn (mixed $value, string $key): array => ["ai_suggestions.{$key}" => $value])->all());
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        DB::beginTransaction();
        $user = User::factory()->create(['onboarded_at' => now()]);
        $spaceId = $user->activeSpace()->id;
        $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
        $account = Account::factory()->create($owned);

        $unused = $names;
        shuffle($unused);
        $categories = [];
        foreach (range(1, mt_rand(0, 4)) as $count) {
            $type = $pick(CategoryType::cases());
            $direction = $pick(CategoryCashflowDirection::cases());
            $parent = null;
            foreach (range(1, $pick([1, 1, 2, 3])) as $depth) {
                $parent = Category::factory()->create([
                    ...$owned,
                    'type' => $type,
                    'cashflow_direction' => $direction,
                    'name' => array_pop($unused) ?? 'Extra '.mt_rand(1, 9999),
                    'parent_id' => $parent?->id,
                    'deleted_at' => $maybe(5) ? now() : null,
                ]);
                $categories[] = $parent;
            }
        }

        $pool = array_map(fn (): string => $pick($merchants), range(1, mt_rand(1, 8)));
        $transactionIds = [];
        foreach (range(1, mt_rand(0, 70)) as $count) {
            $merchant = $maybe(85) ? $pick($pool) : $pick($merchants);
            $signal = $pick(['creditor_name', 'debtor_name', 'description', 'description']);
            $transactionIds[] = Transaction::factory()->create([
                ...$owned,
                'account_id' => $account->id,
                'description' => $maybe(5) ? $pick(['', '0', '   ']) : $pick(['', 'COMPRA ', 'Bizum a ', 'Pago en ']).$merchant.$pick($noise).$pick($noise),
                ...($maybe(25) ? ['source_description' => $maybe(10) ? $pick(['', '0', '   ']) : $pick(['', 'COMPRA ']).$pick($pool).$pick($noise)] : []),
                'creditor_name' => $signal === 'creditor_name' ? $merchant.$pick(['', '', ' ', '  S.A.']) : ($maybe(5) ? $pick(['', '   ']) : null),
                'debtor_name' => $signal === 'debtor_name' ? $merchant : ($maybe(3) ? '' : null),
                'amount' => $maybe(3) ? 0 : ($maybe(75) ? -1 : 1) * $pick([mt_rand(1, 99), mt_rand(100, 90_000), mt_rand(1, 3_000_000)]),
                'currency_code' => $pick($currencies),
                'transaction_date' => '2026-'.str_pad((string) mt_rand(1, 11), 2, '0', STR_PAD_LEFT).'-'.str_pad((string) mt_rand(1, 28), 2, '0', STR_PAD_LEFT),
                'category_id' => $categories !== [] && $maybe(15) ? $pick($categories)->id : null,
                'deleted_at' => $maybe(5) ? now() : null,
            ])->id;
        }
        // Rows the user renamed carry the text they arrived with; the backfill hasn't reached a few.
        DB::table('transactions')->whereIn('id', array_filter($transactionIds, fn (): bool => $maybe(10)))->update(['source_description' => null]);

        // The aggregator reads unordered, so MySQL's plan picks the order: by id through the
        // category index, by date through the budget-lookup one. Dates that rise with the ids make
        // every plan read the same order, here and in Rust's database.
        $dates = Transaction::withTrashed()->whereIn('id', $transactionIds)->pluck('transaction_date')->map(fn ($date): string => substr((string) $date, 0, 10))->sort()->values();
        foreach (collect($transactionIds)->sort()->values() as $at => $id) {
            DB::table('transactions')->where('id', $id)->update(['transaction_date' => $dates[$at]]);
        }

        $labelIds = [];
        if ($transactionIds !== [] && $maybe(30)) {
            $label = Label::factory()->estimate()->create([...$owned, 'deleted_at' => $maybe(20) ? now() : null]);
            $labelIds[] = $label->id;
            $label->transactions()->attach(array_slice($transactionIds, 0, mt_rand(1, count($transactionIds))));
        }

        $runIds = [];
        foreach (range(1, mt_rand(0, 3)) as $count) {
            $runIds[] = SuggestionRun::factory()->create([
                'user_id' => $user->id,
                'status' => $pick(SuggestionRunStatus::cases()),
                'created_at' => now()->subDays(mt_rand(0, 90))->subMinutes(mt_rand(0, 1440)),
            ])->id;
        }

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$spaceId]),
            $insert('space_user', 'space_id', [$spaceId]),
            $insert('accounts', 'id', [$account->id]),
            $insert('categories', 'user_id', [$user->id]),
            $insert('transactions', 'id', $transactionIds),
            $insert('labels', 'id', $labelIds),
            $insert('label_transaction', 'label_id', $labelIds),
            $insert('suggestion_runs', 'id', $runIds),
        ]));

        $availability = app(RuleSuggestionAvailability::class);
        $aggregator = app(RuleSuggestionAggregator::class);
        $steps = [[
            'op' => 'availability',
            'result' => [
                'count' => $availability->transactionCount($user),
                'eligible' => $availability->isEligible($user),
                'throttled_until' => $availability->throttledUntil($user)?->toIso8601ZuluString(),
            ],
        ], [
            'op' => 'aggregate',
            'result' => ['groups' => $aggregator->groupsFor($user), 'categories' => $aggregator->categoryOptions($user)],
        ]];
        foreach (range(1, mt_rand(1, 3)) as $count) {
            $exchanges = [];
            $failing = $maybe(20);
            $run = SuggestionRun::factory()->pending()->create(['user_id' => $user->id]);
            app(GenerateRuleSuggestions::class)->run($run);
            $steps[] = ['op' => 'run', 'exchanges' => $exchanges, 'result' => $runState($run)];
        }

        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true]), 'scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
