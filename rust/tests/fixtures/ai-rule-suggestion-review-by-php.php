<?php

/*
 * What PHP's rule suggestion review makes of random users, for `ai_rule_suggestion_review_parity.rs`:
 * the `ai/rule-suggestions` routes (show, preview, accept, and generate where it reaches no model),
 * called through the HTTP kernel in random sequences, with each response and what it left in the
 * database recorded. No provider is reached: a generation that would ask the model is not made.
 *
 * Each group of users runs with its own configuration (eligibility, minimum match count, throttle,
 * subscriptions). Each user, onboarded or not, consenting or not, on a paid plan or with a bank or not, has a random category tree (names in several
 * scripts, some deleted), transactions from a small pool of merchants (creditors, debtors or
 * descriptions, cased and padded, some categorized, deleted or estimates), automation rules of their
 * own (some deleted), and runs: completed ones with suggestions pending, accepted or dismissed, into
 * their categories, a deleted one, another user's or new ones (names cased and padded), and runs
 * still in flight. The requests are as messy as a client's can be: conditions on unknown fields or
 * operators, blank, padded, cased or too long tokens; accepted groups naming pending, reviewed,
 * foreign or unknown suggestions, without a category or with someone else's.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-rule-suggestion-review-by-php.php \
 *         > rust/tests/fixtures/ai-rule-suggestion-review-by-php.json
 */

use App\Enums\CategoryCashflowDirection;
use App\Enums\CategoryType;
use App\Enums\RuleSuggestionStatus;
use App\Enums\SuggestionRunStatus;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\BankingConnection;
use App\Models\Category;
use App\Models\Label;
use App\Models\RuleSuggestion;
use App\Models\SuggestionRun;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\RuleSuggestionAvailability;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261213);
Carbon::setTestNow('2026-12-01 10:00:00');
config(['subscriptions.enabled' => false, 'app.debug' => false]);
Http::preventStrayRequests();

$groups = [
    ['eligibility_min_transactions' => 40, 'min_match_count' => 10, 'throttle_days' => 30, 'auto_select_confidence' => 0.6, 'users' => 30],
    ['eligibility_min_transactions' => 5, 'min_match_count' => 1, 'throttle_days' => 7, 'auto_select_confidence' => 0.85, 'users' => 30],
    ['eligibility_min_transactions' => 0, 'min_match_count' => 3, 'throttle_days' => 0, 'auto_select_confidence' => 1.0, 'users' => 30],
    ['eligibility_min_transactions' => 20, 'min_match_count' => 2, 'throttle_days' => 14, 'auto_select_confidence' => 0.6, 'subscriptions' => true, 'users' => 30],
];

$merchants = [
    'MERCADONA', 'Mercadona', 'mercadona ', 'Café Ñandú', 'amazon.es/compras', 'UBER *TRIP', 'ДИКСИ', '日本食堂',
    "O'Brien's Pub", 'MÜLLER Drogerie', 'Lidl', 'LIDL  ', 'Netflix', 'NETFLIX.COM', 'spotify AB', '100% Fitness',
    'under_score shop', 'el corte inglés', 'Straße Bäckerei', 'Burger King #456', '7-Eleven', '🍕 Pizza Place', 'H&M', '0',
];
$noise = ['', ' COMPRA', ' 15/06', ' *1234', ' REF 8823', ' enero', ' Madrid', ' Bizum'];
$names = [
    'Alimentación', 'Supermercado', 'Ocio', 'Café ☕', 'Restaurantes', 'Transporte', 'Gasolina', 'Hogar', 'Ἀρχαῖα',
    'Подписки', '食費', 'Salud', 'Ropa', 'Regalos', 'Viajes', 'Nómina', 'Intereses', 'Streaming', 'Suscripciones',
];
$fields = ['description', 'creditor_name', 'debtor_name'];

/** A token a user or the model could make of a merchant: cased, padded, cut, or nothing like it. */
$tokenFor = function (string $merchant, bool $messy) use ($pick, $maybe): mixed {
    $words = preg_split('/\s+/', trim($merchant)) ?: [''];
    $token = $maybe(60) ? mb_strtolower(trim($merchant)) : mb_strtolower($pick($words));
    if ($maybe(15)) {
        $token = mb_strtoupper($token);
    }
    if ($maybe(10)) {
        $token = '  '.$token.' ';
    }
    if ($maybe(8)) {
        $token = mb_substr($token, 0, mt_rand(1, 3));
    }

    if ($maybe(6)) {
        return $messy ? $pick(['', '   ', null, 12345, str_repeat('x', 256)]) : $pick(['zzzzz', '%', '_', '\\', str_repeat('ñ', 255)]);
    }

    return $token;
};

/** A condition as the client sends it, now and then malformed. */
$conditionFor = function (array $pool, bool $messy) use ($pick, $maybe, $fields, $tokenFor): mixed {
    if ($messy && $maybe(10)) {
        return $pick(['x', 7, null, []]);
    }
    $condition = [
        'match_field' => ! $messy || $maybe(75) ? $pick($fields) : $pick(['amount', 'notes', '', null, 3, ['description']]),
        'match_operator' => ! $messy || $maybe(75) ? $pick(['contains', 'equals']) : $pick(['EQUALS', 'starts_with', '', null, 1]),
        'match_token' => $tokenFor($pick($pool), $messy),
    ];
    foreach (array_keys($condition) as $key) {
        if ($messy && $maybe(8)) {
            unset($condition[$key]);
        }
    }

    return $condition;
};

$kernel = app(Kernel::class);
/** One call through the HTTP kernel as `$user`: its status and JSON. */
$call = function (User $user, string $method, string $uri, ?array $body = null) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    $request = Request::create($uri, $method, [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
    ], $body === null ? null : json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);

    return ['status' => $response->getStatusCode(), 'json' => json_decode($response->getContent(), true)];
};

/** What a step left in the user's rows: rules, categories, transactions, suggestions and runs. */
$effects = function (User $user, array $known): array {
    $categories = DB::table('categories')->where('user_id', $user->id)->get()->keyBy('id');
    $name = fn (?string $id): ?string => $id === null ? null : (in_array($id, $known, true) ? $id : 'new:'.($categories[$id]->name ?? $id));
    $rules = DB::table('automation_rules')->where('user_id', $user->id)->get();
    $ruleName = fn (?string $id): ?string => $id === null ? null : (in_array($id, $known, true) ? $id : 'rule:'.($rules->firstWhere('id', $id)->title ?? $id));

    return [
        'rules' => $rules->map(fn (object $rule): array => [
            'id' => $ruleName($rule->id),
            'title' => $rule->title,
            'priority' => $rule->priority,
            'origin' => $rule->origin,
            'rules_json' => json_decode($rule->rules_json, true),
            'action_category_id' => $name($rule->action_category_id),
            'deleted' => $rule->deleted_at !== null,
        ])->sortBy(fn (array $rule): string => sprintf('%08d|%s', $rule['priority'] + 1000, $rule['id']))->values()->all(),
        'categories' => $categories->map(fn (object $category): array => [
            'id' => $name($category->id),
            'name' => $category->name,
            'type' => $category->type,
            'cashflow_direction' => $category->cashflow_direction,
            'parent_id' => $name($category->parent_id),
            'deleted' => $category->deleted_at !== null,
        ])->sortBy('id')->values()->all(),
        'transactions' => DB::table('transactions')->where('user_id', $user->id)->orderBy('id')->get()->map(fn (object $row): array => [
            'id' => $row->id,
            'category_id' => $name($row->category_id),
            'category_source' => $row->category_source,
            'categorized_by_rule_id' => $ruleName($row->categorized_by_rule_id),
            'ai_confidence' => $row->ai_confidence,
        ])->all(),
        'suggestions' => DB::table('rule_suggestions')
            ->whereIn('suggestion_run_id', DB::table('suggestion_runs')->where('user_id', $user->id)->pluck('id'))
            ->orderBy('id')->get(['id', 'status'])->map(fn (object $row): array => (array) $row)->all(),
        'runs' => DB::table('suggestion_runs')->where('user_id', $user->id)->orderBy('id')->get(['id', 'status'])
            ->map(fn (object $row): string => in_array($row->id, $known, true) ? "{$row->id}:{$row->status}" : "new:{$row->status}")->sort()->values()->all(),
    ];
};

$fixture = ['groups' => []];
foreach ($groups as $group) {
    config(collect($group)->except(['users', 'subscriptions'])->mapWithKeys(fn (mixed $value, string $key): array => ["ai_suggestions.{$key}" => $value])->all());
    config(['subscriptions.enabled' => $group['subscriptions'] ?? false]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        DB::beginTransaction();
        $user = User::factory()->create(['onboarded_at' => $maybe(50) ? now() : null]);
        $other = User::factory()->create();
        $spaceId = $user->activeSpace()->id;
        $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
        $account = Account::factory()->create($owned);
        if ($maybe(88)) {
            $user->recordAiConsent();
        }
        // On a paid plan, valid or not, or with a bank linked: who is told AI needs an upgrade.
        $plan = $pick(['none', 'none', 'active', 'past_due', 'canceled', 'bank']);
        if ($plan === 'bank') {
            BankingConnection::factory()->for($user)->create();
        } elseif ($plan !== 'none') {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(10),
                'stripe_status' => $plan,
                'stripe_price' => 'price_test',
                'ends_at' => $plan === 'canceled' ? now()->subDay() : null,
            ]);
        }

        $unused = $names;
        shuffle($unused);
        $categories = [];
        foreach (range(1, mt_rand(1, 5)) as $count) {
            $direction = $pick(CategoryCashflowDirection::cases());
            $parent = null;
            foreach (range(1, $pick([1, 1, 2])) as $depth) {
                $parent = Category::factory()->create([
                    ...$owned,
                    'type' => $pick(CategoryType::cases()),
                    'cashflow_direction' => $direction,
                    'name' => array_pop($unused) ?? 'Extra '.mt_rand(1, 9999),
                    'parent_id' => $parent?->id,
                    'deleted_at' => $maybe(8) ? now() : null,
                ]);
                $categories[] = $parent;
            }
        }
        $foreign = Category::factory()->create(['user_id' => $other->id, 'name' => 'Theirs']);

        $pool = array_map(fn (): string => $pick($merchants), range(1, mt_rand(1, 6)));
        $transactionIds = [];
        foreach (range(1, mt_rand(0, 60)) as $count) {
            $merchant = $maybe(85) ? $pick($pool) : $pick($merchants);
            $signal = $pick($fields);
            $transactionIds[] = Transaction::factory()->create([
                ...$owned,
                'account_id' => $account->id,
                'description' => $signal === 'description' || $maybe(50) ? $pick(['', 'COMPRA ', 'Pago en ']).$merchant.$pick($noise) : 'Movement '.mt_rand(1, 999),
                ...($maybe(25) ? ['source_description' => $pick(['', 'COMPRA ']).$pick($pool).$pick($noise)] : []),
                'creditor_name' => $signal === 'creditor_name' ? $merchant.$pick(['', ' ', '  S.A.']) : null,
                'debtor_name' => $signal === 'debtor_name' ? $merchant : null,
                'amount' => ($maybe(75) ? -1 : 1) * mt_rand(1, 90_000),
                'transaction_date' => '2026-'.str_pad((string) mt_rand(1, 11), 2, '0', STR_PAD_LEFT).'-'.str_pad((string) mt_rand(1, 28), 2, '0', STR_PAD_LEFT),
                'category_id' => $maybe(15) ? $pick($categories)->id : null,
                'deleted_at' => $maybe(5) ? now() : null,
            ])->id;
        }
        // Rows the user renamed carry the text they arrived with; the backfill hasn't reached a few.
        DB::table('transactions')->whereIn('id', array_filter($transactionIds, fn (): bool => $maybe(10)))->update(['source_description' => null]);

        $labelIds = [];
        if ($transactionIds !== [] && $maybe(25)) {
            $label = Label::factory()->estimate()->create($owned);
            $labelIds[] = $label->id;
            $label->transactions()->attach(array_slice($transactionIds, 0, mt_rand(1, count($transactionIds))));
        }

        $ruleIds = [];
        foreach (range(1, mt_rand(0, 3)) as $count) {
            $ruleIds[] = AutomationRule::factory()->create([
                ...$owned,
                'priority' => mt_rand(0, 20),
                'action_category_id' => $pick($categories)->id,
                'deleted_at' => $maybe(30) ? now() : null,
            ])->id;
        }

        // Runs, the latest completed one holding pending suggestions. Their confidence and size are
        // unique, so the review lists them in one order whatever the plan.
        $runIds = [];
        $suggestionIds = [];
        $sizes = range(1, 400);
        shuffle($sizes);
        foreach (range(1, $maybe(85) ? mt_rand(1, 3) : 0) as $count) {
            $status = $maybe(70) ? SuggestionRunStatus::Completed : $pick(SuggestionRunStatus::cases());
            $run = SuggestionRun::factory()->create([
                'user_id' => $user->id,
                'status' => $status,
                'merchants_considered' => mt_rand(0, 300),
                'created_at' => now()->subDays(mt_rand(0, 60))->subMinutes(mt_rand(0, 1440)),
            ]);
            $runIds[] = $run->id;
            foreach (range(1, $status === SuggestionRunStatus::Completed ? mt_rand(0, 6) : 0) as $suggestion) {
                $merchant = $pick($pool);
                $target = $pick(['own', 'own', 'own', 'new', 'new', 'deleted', 'foreign']);
                $suggestionIds[] = RuleSuggestion::factory()->create([
                    'suggestion_run_id' => $run->id,
                    'group_key' => mb_strtolower(trim($merchant)),
                    'match_field' => $maybe(95) ? $pick($fields) : 'notes',
                    'match_operator' => $pick(['contains', 'equals']),
                    'match_token' => mb_strtolower(trim($merchant)),
                    'proposed_category_id' => match ($target) {
                        'own' => $pick($categories)->id,
                        'deleted' => collect($categories)->first(fn (Category $category): bool => $category->trashed())?->id ?? $pick($categories)->id,
                        'foreign' => $foreign->id,
                        default => null,
                    },
                    'new_category_name' => $target === 'new' ? $pick(['Streaming', 'streaming ', 'Café', 'Nuevo', ' Nuevo']) : null,
                    'new_category_direction' => $target === 'new' ? $pick(['inflow', 'outflow', 'outflow', null]) : null,
                    'confidence' => mt_rand(300, 1000) / 1000,
                    'group_size' => array_pop($sizes),
                    'sample_descriptions' => array_map(fn (): mixed => $pick([$merchant.' 1', $merchant.' 2', '1', '1.0', '01', $merchant]), range(1, mt_rand(0, 4))),
                    'status' => $maybe(80) ? RuleSuggestionStatus::Pending : $pick(RuleSuggestionStatus::cases()),
                ])->id;
            }
        }

        $known = [...array_map(fn (Category $category): string => $category->id, $categories), $foreign->id, ...$ruleIds, ...$runIds];
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id, $other->id]),
            $insert('spaces', 'id', [$spaceId, $other->activeSpace()->id]),
            $insert('space_user', 'user_id', [$user->id, $other->id]),
            $insert('ai_consents', 'user_id', [$user->id]),
            $insert('banking_connections', 'user_id', [$user->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('accounts', 'id', [$account->id]),
            $insert('categories', 'user_id', [$user->id, $other->id]),
            $insert('transactions', 'id', $transactionIds),
            $insert('labels', 'id', $labelIds),
            $insert('label_transaction', 'label_id', $labelIds),
            $insert('automation_rules', 'id', $ruleIds),
            $insert('suggestion_runs', 'id', $runIds),
            $insert('rule_suggestions', 'id', $suggestionIds),
        ]));

        $steps = [];
        foreach (range(1, mt_rand(2, 6)) as $count) {
            $op = $pick(['show', 'show', 'preview', 'preview', 'accept', 'accept', 'accept', 'generate']);
            if ($op === 'show') {
                $steps[] = ['op' => 'show', 'response' => $call($user, 'GET', '/ai/rule-suggestions')];

                continue;
            }
            if ($op === 'preview') {
                $messy = $maybe(25);
                $body = $messy && $maybe(20)
                    ? $pick([[], ['conditions' => []], ['conditions' => 'description'], ['conditions' => [null]]])
                    : ['conditions' => array_map(fn (): mixed => $conditionFor($pool, $messy), range(1, mt_rand(1, 4)))];
                $steps[] = ['op' => 'preview', 'body' => $body, 'response' => $call($user, 'POST', '/ai/rule-suggestions/preview', $body)];

                continue;
            }
            if ($op === 'generate') {
                // Only where it reaches no model: no consent, too few transactions, or held off.
                $availability = app(RuleSuggestionAvailability::class);
                if ($user->hasActiveAiConsent() && $availability->isEligible($user) && ! $availability->isThrottled($user)) {
                    continue;
                }
                $steps[] = ['op' => 'generate', 'response' => $call($user, 'POST', '/ai/rule-suggestions/generate'), 'effects' => $effects($user, $known)];

                continue;
            }

            $messy = $maybe(30);
            $referable = [...$suggestionIds, ...$suggestionIds, ...$suggestionIds, (string) Str::uuid(), mb_strtoupper($pick([...$suggestionIds, (string) Str::uuid()])), ...($messy ? ['not-a-uuid', ''] : [])];
            $groupsSent = [];
            foreach (range(1, mt_rand(1, 4)) as $sent) {
                $entry = [];
                if (! $messy || $maybe(85)) {
                    $entry['ids'] = $messy && $maybe(5) ? [] : array_map(fn (): string => $pick($referable), range(1, mt_rand(1, 3)));
                }
                if (! $messy || $maybe(85)) {
                    $entry['values'] = array_map(fn (): mixed => $conditionFor($pool, $messy), range(1, mt_rand(1, 3)));
                }
                $target = $messy
                    ? $pick(['own', 'new', 'deleted', 'foreign', 'unknown', 'none'])
                    : $pick(['own', 'own', 'own', 'new', 'new', 'deleted']);
                if (in_array($target, ['own', 'deleted', 'foreign', 'unknown'], true)) {
                    $entry['proposed_category_id'] = match ($target) {
                        'own' => $pick($categories)->id,
                        'deleted' => collect($categories)->first(fn (Category $category): bool => $category->trashed())?->id ?? $pick($categories)->id,
                        'foreign' => $foreign->id,
                        default => $pick([(string) Str::uuid(), 'abc', 5]),
                    };
                }
                if ($target === 'new' || $maybe(10)) {
                    $entry['new_category_name'] = $messy
                        ? $pick(['', '   ', str_repeat('n', 256), 7, 'Nuevo'])
                        : $pick(['Streaming', ' streaming ', 'Café', 'Nuevo', $pick($names), str_repeat('ñ', 255)]);
                    $entry['new_category_direction'] = $messy ? $pick(['both', 3, 'inflow']) : $pick(['inflow', 'outflow', 'outflow', '', null]);
                }
                $groupsSent[] = $messy && $maybe(10) ? $pick(['x', 3, null]) : $entry;
            }
            $body = $messy && $maybe(15) ? $pick([[], ['suggestions' => []], ['suggestions' => 'all'], ['suggestions' => 5]]) : ['suggestions' => $groupsSent];
            $steps[] = [
                'op' => 'accept',
                'body' => $body,
                'response' => $call($user, 'POST', '/ai/rule-suggestions/accept', $body),
                'effects' => $effects($user, $known),
            ];
        }

        $scenarios[] = ['user' => $user->id, 'known' => $known, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true]), 'scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
