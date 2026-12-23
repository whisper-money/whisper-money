<?php

/*
 * What PHP's rule learning makes of random users, for `ai_rule_learning_parity.rs`. Each user has a
 * random category tree (nested, every type, names in several scripts, some long enough to be cut
 * in a title), user-owned rules, and transactions whose descriptions mix merchants written in
 * several scripts and cases with the noise banks add (card numbers, dates, references, repeated
 * spaces), some with the merchant in `creditor_name` or `debtor_name`, some categorized, some
 * deleted. Then a random sequence of what the app does with them: the AI labels one (below and above
 * the label and rule bars, merchant ambiguous or not) and the learner learns from it, the user's
 * rules categorize one, the user corrects one through `PATCH /transactions/{id}` (a new category,
 * none, the same one, sometimes with a new description) or several through
 * `PATCH /transactions/bulk`. Each step's result and the user's rules, transactions and category
 * corrections after it are recorded (the transactions the step touched; all of them at the end).
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-rule-learning-by-php.php \
 *         > rust/tests/fixtures/ai-rule-learning-by-php.json
 */

use App\Enums\CategorySource;
use App\Enums\CategoryType;
use App\Enums\RuleOrigin;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\AiRuleLearner;
use App\Services\Ai\CategorizationOutcome;
use App\Services\AutomationRuleService;
use Illuminate\Contracts\Http\Kernel as HttpKernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261212);
Carbon::setTestNow('2026-12-01 10:00:00');

$merchants = [
    'Mercadona', 'MERCADONA', 'Café Ñandú', 'amazon.es', 'Uber.com', 'ДИКСИ', 'Дикси Маркет', '日本食堂',
    'Ζαχαροπλαστείο ΟΔΟΣ', "O'Brien's Pub", 'MÜLLER Drogerie', 'Lidl', 'Netflix', 'spotify AB',
    'Glovo*Order', 'el corte inglés', 'Straße Bäckerei', 'ǆungla bar', 'Ｆｕｌｌ ＳＨＯＰ', 'Burger King #456',
    '7-Eleven', 'Señor Tapas', 'Ünal Döner', 'Pingo Doce', '🍕 Pizza Place', 'Leroy Merlin',
    'Discos y Música de Colección Hermanos Pérez Sociedad Limitada', 'IKEA', 'zara.com', 'Ölstation',
    'Gas Natural Fenosa', 'Iberdrola', 'Vodafone', 'Repsol', 'BP', 'Shell 0042', 'ALDI', 'Carrefour Express',
];
$prefixes = ['', '', 'PAGO CON TARJETA EN ', 'COMPRA ', 'RECIBO ', 'TRANSFERENCIA DE ', 'Bizum a ', 'CARD PAYMENT ', 'Cargo '];
$suffixes = ['', '', ' 15/06', ' REF '.mt_rand(1000, 99999), ' *1234', ' TARJ. 5402', ' Madrid ES', '   ', ' 12/06 31/05', ' Nº 7', ' — online'];
$generic = ['Transferencia', 'Bizum recibido', 'Comisión mantenimiento', 'Retirada cajero 20/05', 'Pago', 'ingreso efectivo', 'Devolución', 'Nómina', 'Intereses'];
$names = [
    'Alimentación', 'Supermercado', 'Ocio', 'Hobbies y otras actividades de ocio', 'Café ☕', 'Restaurantes',
    'Transporte público', 'Gasolina', 'Hogar', 'Suministros', 'Ἀρχαῖα', 'Подписки', '食費', 'Salud',
    'Ropa', 'Regalos', 'Viajes', 'Nómina', 'Intereses', 'Ahorro', 'Inversiones', 'Mascotas 🐶',
    'Una categoría con un nombre larguísimo para ver cómo se corta en el título de la regla',
];

/** Varies a merchant's case and spacing the way banks write it. */
$written = fn (string $merchant): string => $pick([
    $merchant, $merchant, mb_strtoupper($merchant), mb_strtolower($merchant), ' '.$merchant.'  ', str_replace(' ', '  ', $merchant),
]);

$snapshotSql = <<<'SQL'
SELECT CAST(JSON_OBJECT(
    'rules', (SELECT JSON_ARRAYAGG(JSON_OBJECT(
        'priority', priority, 'title', title, 'origin', origin, 'rules', rules_json,
        'category', action_category_id, 'note', action_note, 'space', space_id, 'deleted', deleted_at IS NOT NULL
    )) FROM automation_rules WHERE user_id = ?),
    'transactions', (SELECT JSON_ARRAYAGG(JSON_OBJECT(
        'id', t.id, 'description', t.description, 'source_description', t.source_description, 'category', t.category_id, 'source', t.category_source,
        'rule', (SELECT priority FROM automation_rules a WHERE a.id = t.categorized_by_rule_id),
        'confidence', t.ai_confidence, 'suggested', t.ai_suggested_category_id,
        'suggested_at', t.ai_suggested_category_at, 'model', t.ai_model, 'deleted', t.deleted_at IS NOT NULL
    )) FROM transactions t WHERE t.user_id = ?),
    'corrections', (SELECT JSON_ARRAYAGG(JSON_OBJECT(
        'transaction', transaction_id, 'from', from_category_id, 'to', to_category_id,
        'source', source, 'confidence', confidence
    )) FROM category_corrections WHERE user_id = ?)
) AS CHAR) AS snapshot
SQL;

/**
 * The user's rows after a step, each table in a fixed order: the comparison reads them as they are.
 * The transactions are only those given, every one when none is.
 *
 * @param  list<string>|null  $ids
 */
$snapshot = function (string $userId, ?array $ids = null) use ($snapshotSql): array {
    $state = json_decode(DB::selectOne($snapshotSql, [$userId, $userId, $userId])->snapshot, true);
    if ($ids !== null) {
        $state['transactions'] = array_values(array_filter($state['transactions'] ?? [], fn (array $row): bool => in_array($row['id'], $ids, true)));
    }
    foreach (['rules', 'transactions', 'corrections'] as $table) {
        $state[$table] ??= [];
    }
    usort($state['rules'], fn (array $left, array $right): int => $left['priority'] <=> $right['priority']);
    usort($state['transactions'], fn (array $left, array $right): int => strcmp($left['id'], $right['id']));
    usort($state['corrections'], fn (array $left, array $right): int => strcmp(json_encode($left), json_encode($right)));

    return $state;
};

/** A rule as a step reports it: by priority, which is unique per user, as ids differ. */
$ruleShape = fn (?AutomationRule $rule): ?array => $rule === null ? null : [
    'priority' => $rule->priority,
    'title' => $rule->title,
    'category' => $rule->action_category_id,
];

$kernel = $app->make(HttpKernel::class);
$patch = function (User $user, string $url, array $body) use ($kernel): array {
    auth()->guard('web')->setUser($user);
    $response = $kernel->handle(Request::create($url, 'PATCH', [], [], [], [
        'HTTP_ACCEPT' => 'application/json',
        'CONTENT_TYPE' => 'application/json',
    ], json_encode($body)));

    return [$response->getStatusCode(), json_decode($response->getContent(), true)];
};

$scenarios = [];
for ($index = 0; $index < 40; $index++) {
    DB::beginTransaction();
    $user = User::factory()->create(['onboarded_at' => now()]);
    $spaceId = $user->activeSpace()->id;
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $account = Account::factory()->create($owned);

    // Names are unique per user and parent.
    $unused = $names;
    shuffle($unused);
    $categories = [];
    foreach (range(1, mt_rand(2, 5)) as $count) {
        $type = $pick([CategoryType::Expense, CategoryType::Expense, CategoryType::Income, CategoryType::Transfer]);
        $parent = Category::factory()->create([...$owned, 'type' => $type, 'name' => array_pop($unused)]);
        $categories[] = $parent;
        foreach (range(0, mt_rand(0, 3)) as $child) {
            if ($child > 0) {
                $categories[] = Category::factory()->create([...$owned, 'type' => $type, 'parent_id' => $parent->id, 'name' => array_pop($unused)]);
            }
        }
    }

    $userMerchants = array_map(fn (): string => $pick($merchants), range(1, mt_rand(3, 10)));
    $corpusSize = $pick([mt_rand(3, 8), mt_rand(10, 40), mt_rand(40, 90)]);
    $transactionIds = [];
    foreach (range(1, $corpusSize) as $count) {
        $merchant = $maybe(80) ? $pick($userMerchants) : null;
        $description = $merchant === null
            ? $pick($generic).$pick($suffixes)
            : $pick($prefixes).$written($merchant).$pick($suffixes);
        $field = $merchant === null ? null : $pick(['creditor_name', 'creditor_name', 'debtor_name', null, null]);
        $transactionIds[] = Transaction::factory()->create([
            ...$owned,
            'account_id' => $account->id,
            'description' => $description,
            'source' => $pick(['manually_created', 'imported', 'enablebanking']),
            ...($maybe(25) ? ['source_description' => $pick($prefixes).$written($pick($userMerchants)).$pick($suffixes)] : []),
            'creditor_name' => $field === 'creditor_name' ? $written($merchant) : ($maybe(5) ? '' : null),
            'debtor_name' => $field === 'debtor_name' ? $written($merchant) : null,
            'amount' => ($maybe(85) ? -1 : 1) * mt_rand(100, 90_000),
            'transaction_date' => '2026-'.str_pad((string) mt_rand(1, 11), 2, '0', STR_PAD_LEFT).'-'.str_pad((string) mt_rand(1, 28), 2, '0', STR_PAD_LEFT),
            'category_id' => $maybe(15) ? $pick($categories)->id : null,
            'deleted_at' => $maybe(5) ? now() : null,
        ])->id;
    }
    // Rows the user renamed carry the text they arrived with; the backfill hasn't reached a few.
    DB::table('transactions')->whereIn('id', array_filter($transactionIds, fn (): bool => $maybe(10)))->update(['source_description' => null]);

    foreach (range(1, mt_rand(0, 3)) as $priority) {
        $merchant = mb_strtolower($pick($userMerchants));
        AutomationRule::query()->create([
            ...$owned,
            'title' => 'Mine '.$priority,
            'priority' => $priority,
            'origin' => RuleOrigin::User,
            'rules_json' => $maybe(50)
                ? ['==' => [['var' => 'creditor_name'], $merchant]]
                : ['in' => [explode(' ', $merchant)[0], ['var' => 'description']]],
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
    foreach (range(1, mt_rand(15, 40)) as $count) {
        $live = Transaction::query()->where('user_id', $user->id)->pluck('id')->all();
        // Corrections are what teaches, so most of them land on what the AI or a rule categorized.
        $labelled = Transaction::query()->where('user_id', $user->id)->whereIn('category_source', ['ai', 'rule'])->pluck('id')->all();
        $op = $pick(['ai', 'ai', 'ai', 'rules', 'update', 'update', 'update', 'bulk']);
        $id = $op !== 'ai' && $op !== 'rules' && $labelled !== [] && $maybe(70) ? $pick($labelled) : $pick($live);
        $transaction = Transaction::query()->find($id);

        if ($op === 'ai') {
            $category = $pick($categories);
            $confidence = $pick([round(mt_rand(300, 1000) / 1000, 3), 0.85, 0.7, 0.849, 1.0]);
            $applied = $confidence >= (float) config('ai_categorization.label_confidence');
            $merchantUnambiguous = $maybe(75);
            // What CategorizeTransactions records for an answer, then what AiCategorizer learns from it.
            $transaction->ai_suggested_category_id = $category->id;
            $transaction->ai_confidence = $confidence;
            $transaction->ai_suggested_category_at = now();
            $transaction->ai_model = (string) config('ai_categorization.model');
            if ($applied) {
                $transaction->category_id = $category->id;
                $transaction->category_source = CategorySource::Ai;
            }
            $transaction->save();
            $row = (array) DB::table('transactions')->where('id', $id)->first();
            $rule = app(AiRuleLearner::class)->learn(new CategorizationOutcome($transaction, $category->id, $confidence, $merchantUnambiguous, $applied));
            $steps[] = [
                'op' => 'ai',
                'id' => $id,
                'changes' => array_intersect_key($row, array_flip(['category_id', 'category_source', 'ai_suggested_category_id', 'ai_confidence', 'ai_suggested_category_at', 'ai_model'])),
                'outcome' => ['category' => $category->id, 'confidence' => $confidence, 'merchant_unambiguous' => $merchantUnambiguous, 'applied' => $applied],
                'result' => $ruleShape($rule),
            ];
        } elseif ($op === 'rules') {
            $changed = app(AutomationRuleService::class)->applyRules($transaction);
            $steps[] = ['op' => 'rules', 'id' => $id, 'result' => $changed];
        } elseif ($op === 'update') {
            $body = ['category_id' => $pick([$pick($categories)->id, $pick($categories)->id, null, $transaction->category_id])];
            if ($maybe(15)) {
                $body['description'] = $pick($prefixes).$written($pick($userMerchants)).$pick($suffixes);
            }
            [$status, $json] = $patch($user, "/transactions/{$id}", $body);
            $learned = $json['learned_rule'] ?? null;
            $steps[] = [
                'op' => 'update',
                'id' => $id,
                'body' => $body,
                'result' => [
                    'status' => $status,
                    'learned_rule' => $learned === null ? null : $ruleShape(AutomationRule::withTrashed()->find($learned['id'])),
                ],
            ];
        } else {
            $ids = array_values(array_unique(array_map(fn (): string => $pick($labelled !== [] && $maybe(60) ? $labelled : $live), range(1, mt_rand(1, 6)))));
            if ($maybe(10)) {
                $ids[] = $pick($transactionIds);
            }
            // One row that teaches at most: with more, what is learned depends on the order MySQL
            // gives the rows in, and neither backend asks for one.
            $teaching = array_slice(array_values(array_intersect($ids, $labelled)), 0, 1);
            $ids = [...$teaching, ...array_diff($ids, $labelled)];
            $body = ['transaction_ids' => array_values(array_unique($ids)), 'category_id' => $maybe(85) ? $pick($categories)->id : null];
            [$status, $json] = $patch($user, '/transactions/bulk', $body);
            $steps[] = ['op' => 'bulk', 'body' => $body, 'result' => ['status' => $status, 'count' => $json['count'] ?? null]];
        }
        $last = array_key_last($steps);
        $steps[$last]['state'] = $snapshot($user->id, $steps[$last]['body']['transaction_ids'] ?? [$id]);
    }

    $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps, 'state' => $snapshot($user->id)];
    DB::rollBack();
}

echo json_encode(['snapshot_sql' => $snapshotSql, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
