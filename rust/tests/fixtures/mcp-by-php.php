<?php

/*
 * What laravel/mcp answers on `/mcp` and `/mcp/oauth`, for `mcp_parity.rs`: random users with rows
 * of their own and of another member in their personal space and in a shared one, whose assistant
 * sends random messages. Most are calls and lists a real client sends, of both protocol
 * generations; the rest are spoiled in the body, the headers, the origin or the token. Headers stay
 * in ASCII, all Rust's test client sends.
 *
 * The server offers here only the tools in `$ported`, and no resource: what Rust serves so far.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/mcp-by-php.php \
 *         > rust/tests/fixtures/mcp-by-php.json
 */

use App\Enums\AccountType;
use App\Features\Forecast;
use App\Mcp\Servers\WhisperMoneyServer;
use App\Mcp\Tools;
use App\Models\Account;
use App\Models\Achievement;
use App\Models\AutomationRule;
use App\Models\BankingConnection;
use App\Models\Category;
use App\Models\CreditCardDetail;
use App\Models\Label;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261230);

const ORIGIN = 'https://app.whisper.test';
const VERSION_KEY = 'io.modelcontextprotocol/protocolVersion';
const CAPABILITIES_KEY = 'io.modelcontextprotocol/clientCapabilities';

config(['app.debug' => false, 'app.url' => ORIGIN, 'cache.default' => 'array', 'subscriptions.enabled' => false]);

$ported = [
    Tools\SearchTransactions::class, Tools\SpendingByCategory::class, Tools\SpendingByLabel::class, Tools\AggregateTransactions::class,
    Tools\GetCashflow::class, Tools\GetNetWorth::class, Tools\GetForecast::class, Tools\GetCreditCardUsage::class, Tools\GetMonthlySavings::class,
    Tools\ListAccounts::class, Tools\ListCategories::class, Tools\ListLabels::class, Tools\ListBudgets::class, Tools\ListSavingsGoals::class,
    Tools\ListAutomationRules::class, Tools\ListSpaces::class, Tools\ListAchievements::class,
    Tools\CreateAccount::class, Tools\UpdateAccount::class, Tools\CreateTransaction::class, Tools\UpdateTransaction::class, Tools\DeleteTransaction::class,
    Tools\SplitTransaction::class, Tools\MergeTransactionSplits::class, Tools\CategorizeTransaction::class, Tools\LabelTransaction::class, Tools\CreateBalance::class,
    Tools\CreateCategory::class, Tools\UpdateCategory::class, Tools\DeleteCategory::class, Tools\CreateLabel::class, Tools\UpdateLabel::class, Tools\DeleteLabel::class,
    Tools\CreateAutomationRule::class, Tools\UpdateAutomationRule::class, Tools\DeleteAutomationRule::class, Tools\ApplyAutomationRule::class,
    Tools\CreateBudget::class, Tools\UpdateBudget::class, Tools\DeleteBudget::class, Tools\CreateSavingsGoal::class, Tools\UpdateSavingsGoal::class,
];
// The figures of the others are in `mcp-read-tools-by-php.php`, and what the writes do in
// `mcp-write-tools-by-php.php`: `delete_label` is here for who may write, and finds no label.
$toolNames = ['list_accounts', 'list_categories', 'list_labels', 'list_automation_rules', 'list_spaces', 'list_achievements', 'get_forecast', 'delete_label'];
app()->afterResolving(WhisperMoneyServer::class, function (WhisperMoneyServer $server) use ($ported): void {
    (function () use ($ported): void {
        $this->tools = $ported;
        $this->resources = [];
    })->call($server);
});

/** Rows of `$user` in `$space`, some deleted or archived, with names no two of which sort alike. */
$seed = function (User $user, Space $space) use ($pick, $maybe): void {
    $owned = ['user_id' => $user->id, 'space_id' => $space->id];
    $name = fn (int $index): string => $pick(['Ábaco', 'zeta', 'Casa/Hogar', 'Ñu "x"', 'Coffee ☕', 'mid']).($space->personal ? ' ' : ' s').$index;
    $gone = fn (): array => ['deleted_at' => $maybe(12) ? now() : null];

    $categories = [];
    foreach (range(1, mt_rand(1, 6)) as $index) {
        $categories[] = Category::factory()->create([
            ...$owned, ...$gone(),
            'name' => $name($index),
            'parent_id' => $categories !== [] && $maybe(40) ? $pick($categories)->id : null,
        ]);
    }
    foreach (range(1, mt_rand(1, 5)) as $index) {
        $type = $maybe(45) ? AccountType::CreditCard : $pick(AccountType::cases());
        $account = Account::factory()->create([
            ...$owned, ...$gone(),
            'name' => $name($index),
            'type' => $type,
            'currency_code' => $pick(['EUR', 'USD', 'JPY']),
            'ownership_percentage' => $maybe(20) ? 50 : 100,
            'banking_connection_id' => $maybe(30) ? BankingConnection::factory()->create($owned)->id : null,
            'archived_at' => $maybe(15) ? now()->subDays(3) : null,
        ]);
        if ($type === AccountType::CreditCard && $maybe(80)) {
            CreditCardDetail::factory()->create([
                'account_id' => $account->id,
                'credit_limit' => $maybe(60) ? mt_rand(1000, 500000) : null,
                ...($maybe(25) ? ['statement_closing_date' => null, 'payment_due_date' => null] : []),
            ]);
        }
        foreach (range(1, mt_rand(1, 4)) as $_) {
            Transaction::factory()->create([
                ...$owned,
                'account_id' => $account->id,
                'category_id' => $maybe(60) ? $pick($categories)->id : null,
                'currency_code' => $account->currency_code,
                'amount' => mt_rand(-90000, 20000),
                'transaction_date' => now()->subDays(mt_rand(0, 60))->toDateString(),
            ]);
        }
    }
    $labels = [];
    foreach (range(1, mt_rand(1, 5)) as $index) {
        $labels[] = Label::factory()->create([...$owned, ...$gone(), 'name' => $name($index), 'archived_at' => $maybe(25) ? now()->subDays(9) : null]);
    }
    foreach (range(1, mt_rand(1, 4)) as $index) {
        $rule = AutomationRule::factory()->create([
            ...$owned, ...$gone(),
            'title' => $name($index),
            'priority' => mt_rand(0, 2),
            'rules_json' => $pick([
                ['in' => ['café/bar', ['var' => 'description']]],
                ['and' => [['>' => [['var' => 'amount'], 10.5]], ['==' => [['var' => 'bank'], '']]]],
                ['and' => []],
                [],
            ]),
            'action_category_id' => $maybe(60) ? $pick($categories)->id : null,
            'action_note' => $maybe(30) ? "note\n→ ".$index : null,
        ]);
        if ($maybe(60)) {
            $rule->labels()->attach($pick($labels)->id);
        }
    }
    foreach (array_filter(['net_worth.1', 'net_worth.2', 'transactions.1', 'saving_streak.1'], fn (): bool => $space->personal && $maybe(40)) as $key) {
        Achievement::factory()->create([...$owned, 'key' => $key]);
    }
};

/** A message as a client would send it, then spoiled now and then. */
$message = function (array $spaceIds) use ($pick, $maybe, $toolNames): array {
    $modern = $maybe(45);
    $method = $maybe(55) ? 'tools/call' : $pick([
        'tools/list', 'tools/list', 'initialize', 'ping', 'server/discover', 'resources/list', 'resources/templates/list',
        'resources/read', 'prompts/list', 'prompts/get', 'completion/complete', 'subscriptions/listen', 'skills/list', 'nope/x',
    ]);
    $cursor = fn (): mixed => $pick([
        base64_encode('{"offset":'.mt_rand(0, 34).'}'), rtrim(base64_encode('{"offset":2}'), '='), base64_encode('{"offset":"3"}'),
        base64_encode('{"offset":-4}'), base64_encode('[4]'), 'junk', '', ' ', null, 7, ['a'],
    ]);
    $params = match ($method) {
        'tools/call' => [
            'name' => $maybe(90) ? $pick($toolNames) : $pick(['nope', 'list-spaces', '', null, 5, ['x']]),
            ...($maybe(85) ? ['arguments' => $maybe(75)
                ? array_filter(['space' => $pick([...$spaceIds, ...$spaceIds, '', null])], fn (mixed $id): bool => $id !== null)
                : $pick([['space' => (string) Str::uuid()], ['space' => 'é/x'], ['space' => 5], ['space' => 1.5], ['space' => true],
                    ['space' => false], ['space' => null], ['space' => ['a']], ['space' => ''], ['other' => 1], [], [1], 'text', null])] : []),
        ],
        'initialize' => $pick([
            ['protocolVersion' => $pick(['2025-11-25', '2025-06-18', '2025-03-26', '2024-11-05', '2026-07-28', 7]), 'capabilities' => [], 'clientInfo' => ['name' => 'x', 'version' => '1']],
            [],
        ]),
        'tools/list', 'resources/list', 'resources/templates/list', 'prompts/list' => [
            ...($maybe(50) ? ['cursor' => $cursor()] : []),
            ...($maybe(50) ? ['per_page' => $pick([1, 2, 3, 4, 50, 51, 900, 0, -1, '2', '0', 'x', '', 2.0, 2.5, true, false, null, [], [1]])] : []),
        ],
        'resources/read' => $pick([['uri' => 'ui://whisper-money/nope'], ['uri' => ''], ['uri' => '0'], ['uri' => null], ['uri' => 4], []]),
        'prompts/get' => $pick([['name' => 'nope'], ['name' => ''], ['name' => '0'], ['name' => null], ['name' => ['a']], []]),
        default => [],
    };
    if ($modern) {
        $params['_meta'] = [VERSION_KEY => '2026-07-28', CAPABILITIES_KEY => new stdClass];
        if ($maybe(12)) {
            $params['_meta'] = $pick([
                [VERSION_KEY => '2026-07-28'], [CAPABILITIES_KEY => new stdClass], [VERSION_KEY => '2025-11-25', CAPABILITIES_KEY => new stdClass],
                [VERSION_KEY => 5, CAPABILITIES_KEY => new stdClass], [VERSION_KEY => '2026-07-28', CAPABILITIES_KEY => [1]],
                [VERSION_KEY => '2026-07-28', CAPABILITIES_KEY => ['roots' => ['x' => 1]]], [VERSION_KEY => null],
            ]);
        }
        if ($maybe(8)) {
            $params[$pick(['inputResponses', 'requestState'])] = $pick([null, 'x']);
        }
    } elseif ($maybe(10)) {
        $params['_meta'] = $pick([['progressToken' => 1], [], [1], 'x', null]);
    }

    $body = ['jsonrpc' => '2.0', 'id' => $pick([1, 42, 'abc', 'é/1', '', 0]), 'method' => $method, 'params' => $params === [] ? new stdClass : $params];
    if ($maybe(12)) {
        $spoil = $pick([
            ['id' => null], ['id' => 1.5], ['id' => 1.0], ['id' => ['a']], ['id' => new stdClass], ['id' => true], ['id' => 9223372036854775807],
            ['jsonrpc' => '1.0'], ['jsonrpc' => 2.0], ['jsonrpc' => null], ['method' => null], ['method' => 5], ['params' => [1]],
            ['params' => 'x'], ['params' => null], ['params' => []], ['params' => ['0' => 1, '1' => 2]],
        ]);
        $body = [...$body, ...$spoil];
    }
    if ($maybe(8)) {
        unset($body['id']);
    }
    if ($maybe(4)) {
        unset($body[$pick(['jsonrpc', 'method', 'params'])]);
    }

    return [$body, $modern];
};

/** The headers a client of the message's version sends with it, some of them wrong. */
$headersOf = function (array $body, bool $modern) use ($pick, $maybe): array {
    $method = is_string($body['method'] ?? null) ? $body['method'] : 'ping';
    if (! $modern) {
        return $maybe(50) ? [] : ['MCP-Protocol-Version' => $maybe(75) ? $pick(['2025-11-25', '2025-06-18', '2025-03-26']) : $pick(['2024-11-05', '2026-07-28', 'x', "a\tb", ' '])];
    }
    $params = (array) ($body['params'] ?? []);
    $name = $params['name'] ?? $params['uri'] ?? null;
    $headers = ['MCP-Protocol-Version' => $params['_meta'][VERSION_KEY] ?? '2026-07-28', 'Mcp-Method' => $method];
    if (is_string($name) && $name !== '') {
        $headers['Mcp-Name'] = $maybe(80) ? $name : '=?base64?'.base64_encode($name).'?=';
    }
    if ($maybe(15)) {
        $header = $pick(array_keys($headers));
        $headers[$header] = $pick(['', 'other', '=?base64?=', '=?base64?!!?=', '=?base64?'.base64_encode("a\nb").'?=', '=?base64?'.base64_encode("\xff").'?=',
            '=?base64?'.base64_encode('=?base64?x?=').'?=', '=?base64?YWI?=', '=?base64?YWK=?=', ' '.$headers[$header].' ', "a\tb"]);
    }

    return array_map(strval(...), $headers);
};

$send = function (string $method, string $path, array $headers, string $body): array {
    Cache::flush();
    Feature::flushCache();
    app('auth')->forgetGuards();
    $server = ['CONTENT_TYPE' => 'application/json'];
    foreach ($headers as $name => $value) {
        $server['HTTP_'.strtoupper(strtr($name, '-', '_'))] = $value;
    }
    $response = app(Kernel::class)->handle(Request::create(ORIGIN.$path, $method, [], [], [], $server, $body));
    $content = '';
    ob_start(function (string $chunk) use (&$content): string {
        $content .= $chunk;

        return '';
    });
    $response->sendContent();
    ob_end_clean();

    return [
        'status' => $response->getStatusCode(),
        'type' => $response->headers->get('Content-Type'),
        'allow' => $response->headers->get('Allow'),
        'buffering' => $response->headers->get('X-Accel-Buffering'),
        'challenge' => $response->headers->get('WWW-Authenticate'),
        'body' => $content,
    ];
};

$worlds = [];
for ($index = 0; $index < 25; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $now = CarbonImmutable::parse('2026-01-31 09:30:00', 'UTC')->addDays(mt_rand(0, 400))->addMinutes(mt_rand(0, 1400));
    $app->make('date')->setTestNow($now);

    [$user, $other] = User::factory()->count(2)->create(['currency_code' => $pick(['EUR', 'USD', 'JPY']), 'timezone' => $pick(['UTC', 'Pacific/Auckland', 'America/Los_Angeles'])]);
    $shared = Space::factory()->create(['owner_id' => $other->id, 'personal' => false, 'name' => 'Shared é/'.$index]);
    $shared->members()->attach($user->id, ['id' => (string) Str::uuid(), 'role' => 'member']);
    $personal = $user->activeSpace();
    if ($maybe(40)) {
        $user->forceFill(['current_space_id' => $shared->id])->save();
    }
    foreach ([[$user, $personal], [$user, $shared], [$other, $shared], [$other, $other->activeSpace()]] as [$owner, $space]) {
        $seed($owner, $space);
    }
    if ($index % 2 === 0) {
        Feature::for($user)->activate(Forecast::class);
    }
    $tokens = [];
    foreach ([['mcp:read'], ['mcp:read', 'mcp:write'], ['*'], ['api:read'], ['mcp:write'], []] as $abilities) {
        $tokens[] = $user->createToken('t', $abilities)->plainTextToken;
    }
    $expired = $user->createToken('t', ['mcp:read'], now()->subMinute())->plainTextToken;

    $userIds = [$user->id, $other->id];
    $spaceIds = Space::query()->whereIn('owner_id', $userIds)->pluck('id')->all();
    $accountIds = DB::table('accounts')->whereIn('user_id', $userIds)->pluck('id')->all();
    // Rust adds flags of its own as it resolves them, numbered from wherever the test database is at.
    $withoutId = fn (?string $sql): ?string => $sql === null ? null : preg_replace("/\\(`id`, (.*?) VALUES \\('\\d+', /", '($1 VALUES (', $sql);
    $inserts = [
        $insert('users', 'id', $userIds), $withoutId($insert('features', 'scope', [User::class.'|'.$user->id])), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('banking_connections', 'user_id', $userIds), $insert('accounts', 'id', $accountIds),
        $insert('credit_card_details', 'account_id', $accountIds), $insert('transactions', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds), $insert('automation_rules', 'user_id', $userIds),
        $insert('automation_rule_labels', 'automation_rule_id', DB::table('automation_rules')->whereIn('user_id', $userIds)->pluck('id')->all()),
        $insert('achievements', 'user_id', $userIds), $insert('personal_access_tokens', 'tokenable_id', $userIds),
    ];

    $calls = [];
    for ($call = 0; $call < 45; $call++) {
        [$content, $modern] = $message([$personal->id, $shared->id, $other->activeSpace()->id]);
        $headers = $headersOf($content, $modern);
        $headers['Accept'] = $maybe(90) ? 'application/json, text/event-stream' : $pick(['text/event-stream, application/json', '*/*', 'application/json']);
        if ($maybe(15)) {
            $headers['Origin'] = $pick([ORIGIN, ORIGIN.':443', 'HTTPS://APP.whisper.test', 'http://app.whisper.test', 'https://evil.test', 'http://localhost:5173',
                'http://127.0.0.1', 'http://[::1]:80', 'null', '', 'https://localhost.evil.test', 'chrome-extension://localhost', 'https://app.whisper.test.evil.test']);
        }
        $token = $maybe(92) ? $pick(array_slice($tokens, 0, 3)) : $pick([...array_slice($tokens, 3), $expired, 'junk', '']);
        if ($token !== '') {
            $headers['Authorization'] = "Bearer {$token}";
        }
        $raw = $maybe(96) ? json_encode($content, JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR)
            : $pick(['', '{', '[]', '{}', '[1]', 'null', '5', '"x"', '{"id":1}', '{"0":1}', "{\"id\":1,\"method\":\"\xff\"}", '{"jsonrpc":"2.0","id":1,"id":2,"method":"ping"}']);
        $method = $maybe(95) ? 'POST' : $pick(['GET', 'DELETE']);
        $path = $maybe(96) ? '/mcp' : '/mcp/oauth';
        $before = DB::table('mcp_tool_calls')->where('user_id', $user->id)->count();
        $answer = $send($method, $path, $headers, $raw);
        $calls[] = [
            'method' => $method, 'path' => $path, 'headers' => $headers, 'raw' => base64_encode($raw), 'answer' => $answer,
            'recorded' => DB::table('mcp_tool_calls')->where('user_id', $user->id)->count() - $before,
        ];
    }
    $worlds[] = ['at' => $now->toIso8601ZuluString(), 'inserts' => array_values(array_filter($inserts)), 'user' => $user->id, 'calls' => $calls];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
