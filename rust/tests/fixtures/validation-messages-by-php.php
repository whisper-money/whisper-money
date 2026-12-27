<?php

/*
 * What PHP says when it refuses an input, in the three languages, for `validation_messages_parity.rs`:
 *
 * - `messages`: random values against random rules, whole validator included, so that every line of
 *   `lang/<language>/validation.php` a rule can give is given: the same refusal in English, Spanish and French.
 * - `lines`: every line of the other language files.
 * - `calls`: random bodies sent to the app's forms and JSON routes, each by a reader of each language
 *   (the user's own, or a guest's by header, `?lang=` or session), and to `/api/v1` and the MCP server,
 *   which answer everyone in English. Only the refused ones are kept, so that no request changes what the next one reads.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G \
 *         rust/tests/fixtures/validation-messages-by-php.php > rust/tests/fixtures/validation-messages-by-php.json
 */

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Budget;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\Label;
use App\Models\SavedFilter;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Http\UploadedFile;
use Illuminate\Support\Arr;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\App;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\URL;
use Illuminate\Support\Facades\Validator;
use Illuminate\Support\Str;
use Illuminate\Validation\Rules\Password;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);
Notification::fake();
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => true, 'app.url' => 'http://localhost']);
URL::forceRootUrl('http://localhost');
Carbon::setTestNow('2027-03-10 12:00:00');

$languages = ['en', 'es', 'fr'];
$inEach = fn (Closure $say): array => array_combine($languages, array_map(function (string $language) use ($say): mixed {
    App::setLocale($language);

    return $say($language);
}, $languages));

// Every rule, with the fields it compares with. `name`, `email` and the passwords have a name of
// their own in `validation.attributes`; the others are named after themselves.
$fields = ['name', 'email', 'password', 'password_confirmation', 'current_password', 'amount', 'start_date', 'goalName', 'items.0.name'];
$ruleSets = fn (string $other): array => [
    'accepted', "accepted_if:$other,yes", 'active_url', 'after:tomorrow', "after:$other", 'after_or_equal:2030-01-01', 'alpha', 'alpha_dash', 'alpha_num', 'array', 'ascii',
    'before:2000-01-01', "before_or_equal:$other", 'array|between:3,5', 'numeric|between:3,5.5', 'string|between:3,5', 'file|between:3,5', 'boolean', 'confirmed',
    'contains:one,two', 'date', 'date_equals:2030-01-01', 'date_format:Y-m-d', 'decimal:2', 'decimal:2,4', 'declined', "declined_if:$other,yes", "different:$other", 'digits:4', 'digits_between:4,6',
    'distinct', 'doesnt_contain:one', 'doesnt_end_with:x,y', 'doesnt_start_with:n,x', 'email', 'ends_with:foo,bar', 'extensions:pdf,png', 'file', 'filled',
    'array|gt:3', 'numeric|gt:3000', 'string|gt:300', 'file|gt:3000', 'array|gte:3', 'numeric|gte:3000', 'string|gte:300', 'file|gte:3000', 'hex_color', 'image', 'in:one,two', "in_array:$other.*", 'integer', 'ip', 'ipv4', 'ipv6', 'json', 'list',
    'lowercase', 'array|lt:1', 'numeric|lt:-3', 'string|lt:1', 'file|lt:0', 'array|lte:0', 'numeric|lte:-3', 'string|lte:0', 'file|lte:0', 'mac_address', 'array|max:0', 'numeric|max:-1.5', 'string|max:2', 'file|max:0', 'max_digits:2',
    'mimes:pdf,png', 'mimetypes:image/png', 'array|min:3', 'numeric|min:3000', 'string|min:300', 'file|min:3000', 'min_digits:9', 'missing', "missing_if:$other,yes", "missing_unless:$other,no", "missing_with:$other,name", "missing_with_all:$other",
    'multiple_of:7', 'not_in:nope,5', 'not_regex:/./', 'numeric', 'present', "present_if:$other,yes", "present_unless:$other,no", "present_with:$other,email", "present_with_all:$other", 'prohibited', "prohibited_if:$other,yes", "prohibited_unless:$other,no,never", "prohibits:$other",
    "prohibited_if_accepted:$other", "prohibited_if_declined:$other", 'regex:/^\d{9}$/', 'required', 'required_array_keys:one,two', "required_if:$other,yes", "required_if_accepted:$other", "required_if_declined:$other", "required_unless:$other,no", "required_with:$other,email", "required_with_all:$other", 'required_without:missing_field,password', 'required_without_all:missing_field,other_field',
    "same:$other", 'array|size:4', 'numeric|size:4', 'string|size:40', 'file|size:4', 'starts_with:foo,bar', 'string', 'timezone', 'uppercase', 'url', 'ulid', 'uuid',
];
$values = fn (): mixed => $pick([null, '', 'nope', 'Nope x', 5, 1234567, 2.555, true, [], ['a', 'a'], '2026-13-40', '2020-01-01', 'é', UploadedFile::fake()->create('note.txt', 2)]);
$messages = [];
for ($round = 0; $round < 6; $round++) {
    foreach (array_keys($ruleSets('name')) as $position) {
        [$field, $other] = Arr::random($fields, 2);
        $data = [];
        if ($maybe(85)) {
            Arr::set($data, $field, $values());
        }
        Arr::set($data, $other, $pick(['yes', 'yes', '1', 'no', '2030-05-05', ['one']]));
        $rule = $ruleSets($other)[$position];
        $said = $inEach(fn (): array => Validator::make($data, [$field => str_contains($rule, '/') ? [$rule] : $rule])->errors()->getMessages());
        if ($said['en'] !== []) {
            $messages[] = $said;
        }
    }
}
foreach (['short', 'nouppercase1!', 'NOLOWERCASE1!', 'NoNumbers!!', 'NoSymbols11'] as $password) {
    $messages[] = $inEach(fn (): array => Validator::make(['password' => $password], ['password' => Password::min(8)->letters()->mixedCase()->numbers()->symbols()])->errors()->getMessages());
}
$lines = [];
foreach (['auth', 'pagination', 'passwords'] as $file) {
    foreach (array_keys(trans($file)) as $key) {
        $lines["$file.$key"] = $inEach(fn (): string => trans("$file.$key"));
    }
}
App::setLocale('en');

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

DB::beginTransaction();
$user = User::factory()->create(['email' => 'reader@whisper.test', 'onboarded_at' => now(), 'currency_code' => 'EUR', 'timezone' => 'UTC', 'format_locale' => 'en-US', 'password' => bcrypt('the-right-password')]);
$owned = ['user_id' => $user->id, 'space_id' => $user->activeSpace()->id];
$ids = [];
foreach (['account' => AccountType::Checking, 'loan' => AccountType::Loan, 'card' => AccountType::CreditCard, 'house' => AccountType::RealEstate] as $name => $type) {
    $ids[$name] = Account::factory()->create([...$owned, 'type' => $type, 'currency_code' => 'EUR', 'name' => 'My '.$name])->id;
}
$ids['category'] = Category::factory()->create([...$owned, 'name' => 'Food', 'parent_id' => null])->id;
$ids['label'] = Label::factory()->create([...$owned, 'name' => 'Trip'])->id;
$ids['transaction'] = Transaction::factory()->create([...$owned, 'account_id' => $ids['account'], 'category_id' => $ids['category'], 'currency_code' => 'EUR'])->id;
$ids['budget'] = Budget::factory()->create($owned)->id;
$ids['goal'] = SavingsGoal::factory()->create($owned)->id;
$ids['filter'] = SavedFilter::factory()->create(['user_id' => $user->id])->id;
$ids['rule'] = AutomationRule::factory()->create($owned)->id;
$ids['dashboard'] = Dashboard::factory()->create(['user_id' => $user->id])->id;
// The API and the MCP server are for paying users.
$user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_reader', 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
$tokens = array_map(fn (array $abilities): string => $user->createToken('Agent', $abilities)->plainTextToken, ['api' => ['api:read', 'api:write'], 'mcp' => ['mcp:read', 'mcp:write']]);

$tables = collect(DB::select("select table_name t, column_name c from information_schema.columns where table_schema = database() and column_name in ('user_id', 'owner_id', 'tokenable_id') order by table_name"));
$sql = [$insert('users', 'id', [$user->id])];
foreach ($tables as $table) {
    $sql[] = $insert($table->t, $table->c, [$user->id]);
}
$children = [
    ['banks', 'id', DB::table('accounts')->where('user_id', $user->id)->whereNotNull('bank_id')->distinct()->pluck('bank_id')->all()],
    ['loan_details', 'account_id', array_values($ids)], ['real_estate_details', 'account_id', array_values($ids)], ['account_balances', 'account_id', array_values($ids)],
    ['budget_periods', 'budget_id', [$ids['budget']]], ['budget_category', 'budget_id', [$ids['budget']]], ['budget_label', 'budget_id', [$ids['budget']]],
    ['dashboard_widgets', 'dashboard_id', [$ids['dashboard']]],
];
foreach ($children as [$table, $column, $in]) {
    $sql[] = $insert($table, $column, $in);
}

$text = fn (): mixed => $pick(['', null, 5, true, ['x'], str_repeat('a', 300), 'fine']);
$number = fn (): mixed => $pick(['', null, 'many', 2.555, -5, 99999999999999, ['x'], 10]);
$date = fn (): mixed => $pick(['', null, 'not a day', '2026-13-40', 5, ['x'], '2027-01-05']);
$flag = fn (): mixed => $pick([null, 'maybe', 5, ['x'], true]);
$choice = fn (): mixed => $pick(['', null, 'nope', 7, ['x']]);
$id = fn (string $own): Closure => fn (): mixed => $pick(['', null, 'nope', 7, (string) Str::uuid(), $ids[$own]]);
$listOf = fn (Closure $item): Closure => fn (): mixed => $pick([null, 'nope', [], [$item()], [$item(), $item()]]);

$account = ['name' => $text, 'type' => $choice, 'currency_code' => $text, 'bank_id' => $id('label'), 'balance' => $number, 'ownership_percentage' => $number];
$category = ['name' => $pick([$text, fn (): string => 'Food']), 'icon' => $text, 'color' => $choice, 'type' => $choice, 'cashflow_direction' => $choice, 'parent_id' => $id('category')];
$label = ['name' => fn (): mixed => $maybe(30) ? 'Trip' : $text(), 'color' => $choice];
$transaction = ['account_id' => $id('account'), 'category_id' => $id('category'), 'description' => $text, 'transaction_date' => $date, 'amount' => $number, 'currency_code' => $text, 'source' => $choice, 'notes' => $text, 'label_ids' => $listOf($id('label'))];
$goal = ['name' => fn (): mixed => $maybe(30) ? 'Trip' : $text(), 'kind' => fn (): mixed => $pick(['one_off', 'monthly', $choice()]), 'target_amount' => $number, 'initial_amount' => $number, 'target_date' => $date, 'monthly_target_type' => fn (): mixed => $pick(['amount', 'income_rate', $choice()]), 'monthly_target_amount' => $number, 'monthly_target_rate' => $number, 'auto_tag_account_id' => $id('account')];
$budget = ['name' => $text, 'period_type' => $choice, 'period_start_day' => $number, 'allocated_amount' => $number, 'rollover_type' => $choice, 'category_ids' => $listOf($id('category')), 'label_ids' => $listOf($id('label'))];
$rule = ['title' => $text, 'priority' => $number, 'rules_json' => $text, 'action_category_id' => $id('category'), 'action_note' => $text, 'action_label_ids' => $listOf($id('label'))];

$routes = [
    // As the app's pages send them, by whoever is signed in.
    'user' => [
        ['POST', '/settings/accounts', $account], ['PATCH', "/settings/accounts/{$ids['account']}", $account],
        ['PATCH', "/accounts/{$ids['account']}/visibility", ['hidden_on_dashboard' => $flag, 'hidden' => $flag]], ['PATCH', '/accounts/reorder', ['account_ids' => $listOf($id('account')), 'ids' => $listOf($id('account'))]],
        ['PATCH', "/accounts/{$ids['loan']}/loan-detail", ['annual_interest_rate' => $number, 'loan_term_months' => $number, 'start_date' => $date, 'original_amount' => $number]],
        ['PATCH', "/accounts/{$ids['house']}/real-estate-detail", ['property_type' => $choice, 'address' => $text, 'purchase_price' => $number, 'purchase_date' => $date, 'area_value' => $number, 'area_unit' => $choice, 'linked_loan_account_id' => $id('loan'), 'revaluation_percentage' => $number]],
        ['PATCH', "/accounts/{$ids['card']}/credit-card-detail", ['credit_limit' => $number, 'statement_closing_day' => $number, 'payment_due_day' => $number]],
        ['POST', '/settings/categories', $category], ['PATCH', "/settings/categories/{$ids['category']}", $category],
        ['POST', '/settings/labels', $label], ['PATCH', "/settings/labels/{$ids['label']}", $label],
        ['POST', '/budgets', $budget], ['PATCH', "/budgets/{$ids['budget']}", $budget],
        ['POST', '/savings-goals', $goal], ['PATCH', "/savings-goals/{$ids['goal']}", $goal],
        ['POST', '/settings/automation-rules', $rule], ['PATCH', "/settings/automation-rules/{$ids['rule']}", $rule],
        ['PUT', '/settings/password', ['current_password' => fn (): mixed => $pick(['wrong', '', null, 'the-right-password']), 'password' => $text, 'password_confirmation' => $text]],
        ['PATCH', '/settings/profile', ['name' => $text, 'email' => fn (): mixed => $maybe(50) ? 'not an email' : $text(), 'currency_code' => $choice, 'timezone' => $choice, 'locale' => $choice, 'format_locale' => $choice]],
        ['DELETE', '/settings/profile', ['password' => fn (): mixed => $pick(['wrong', '', null, 5])]],
        ['PATCH', '/settings/chart-color-scheme', ['chart_color_scheme' => $choice]], ['PATCH', '/settings/timezone', ['timezone' => $choice]],
        ['PATCH', '/settings/net-worth-chart-loan-preference', ['include_loans_in_net_worth_chart' => $flag]],
        ['POST', '/settings/api/tokens', ['name' => $text, 'access' => $choice, 'password' => fn (): mixed => $pick(['wrong', '', null])]],
        ['POST', '/dashboards', ['name' => $text]], ['PATCH', "/dashboards/{$ids['dashboard']}", ['name' => $text]],
        ['POST', '/integration-requests', ['name' => $text, 'url' => $text, 'website' => $text, 'country' => $choice, 'comment' => $text]],
        ['POST', '/user/confirm-password', ['password' => fn (): mixed => $pick(['wrong', '', null])]],
    ],
    // As its scripts send them, reading JSON.
    'json' => [
        ['POST', '/transactions', $transaction], ['PATCH', "/transactions/{$ids['transaction']}", $transaction],
        ['PATCH', '/transactions/bulk', ['transaction_ids' => $listOf($id('transaction')), 'category_id' => $id('category'), 'label_ids' => $listOf($id('label')), 'notes' => $text]],
        ['POST', "/transactions/{$ids['transaction']}/split", ['parts' => $listOf(fn (): mixed => $pick([null, [], ['amount' => $number(), 'description' => $text(), 'category_id' => 'nope']]))]],
        ['POST', "/api/accounts/{$ids['account']}/balances", ['balance_date' => $date, 'balance' => $number, 'invested_amount' => $number]],
        ['PUT', "/api/accounts/{$ids['account']}/balance/current", ['balance' => $number, 'invested_amount' => $number]],
        ['POST', "/api/accounts/{$ids['account']}/balances/bulk", ['balances' => $listOf(fn (): mixed => $pick([null, [], ['balance_date' => $date(), 'balance' => $number()]]))]],
        ['POST', '/api/saved-filters', ['name' => $text, 'filters' => $text]], ['PATCH', "/api/saved-filters/{$ids['filter']}/analysis-days", ['analysis_days' => $number]],
        ['PATCH', "/api/saved-filters/{$ids['filter']}/analysis-mode", ['analysis_mode' => $choice]],
        ['POST', '/api/transactions/check-duplicates', ['account_id' => $id('account'), 'transactions' => $listOf(fn (): mixed => $pick([null, [], ['amount' => $number(), 'transaction_date' => $date()]]))]],
        ['PATCH', '/planning/reorder', ['items' => $listOf(fn (): mixed => $pick([null, [], ['type' => 'budget', 'id' => (string) Str::uuid()], ['type' => 'nope']]))]],
        ['POST', '/open-banking/kraken/connect', ['api_key' => $text, 'api_secret' => $text]], ['POST', '/open-banking/wise/connect', ['api_token' => $text]],
    ],
    'guest' => [
        ['POST', '/login', ['email' => fn (): mixed => $pick(['', null, 'nobody@whisper.test', 'reader@whisper.test', 5]), 'password' => fn (): mixed => $pick(['', null, 'wrong'])]],
        ['POST', '/register', ['name' => $text, 'email' => fn (): mixed => $pick(['', 'not an email', 'reader@whisper.test', str_repeat('a', 300).'@x.test']), 'password' => fn (): mixed => $pick(['', 'short', 'long-enough-1A!']), 'password_confirmation' => fn (): mixed => $pick(['', 'other'])]],
        ['POST', '/forgot-password', ['email' => fn (): mixed => $pick(['', null, 'not an email', 'nobody@whisper.test'])]],
        ['POST', '/reset-password', ['token' => fn (): mixed => $pick(['', 'nope']), 'email' => fn (): mixed => $pick(['', 'not an email', 'reader@whisper.test', 'nobody@whisper.test']), 'password' => fn (): mixed => $pick(['', 'short', 'long-enough-1A!']), 'password_confirmation' => fn (): mixed => $pick(['', 'long-enough-1A!'])]],
    ],
    'api' => [
        ['POST', '/api/v1/transactions', $transaction], ['POST', '/api/v1/accounts', $account], ['POST', '/api/v1/labels', $label],
        ['POST', '/api/v1/categories', $category], ['POST', '/api/v1/budgets', $budget], ['POST', '/api/v1/savings-goals', $goal],
        ...array_map(fn (string $tool): array => ['POST', '/mcp', ['jsonrpc' => fn (): string => '2.0', 'id' => fn (): int => 1, 'method' => fn (): string => 'tools/call', 'params' => fn (): array => ['name' => $tool, 'arguments' => (object) []]]], ['create_label', 'create_category', 'create_transaction']),
    ],
];

$send = function (string $kind, string $method, string $uri, array $body, string $language, string $by) use ($client, $user, $tokens): array {
    Cache::flush();
    app('auth')->forgetGuards();
    app('session')->driver()->flush();
    App::setLocale('en');
    DB::table('users')->where('id', $user->id)->update(['locale' => $language]);
    $headers = ['Content-Type' => 'application/json', 'Accept' => in_array($kind, ['json', 'api'], true) ? 'application/json' : 'text/html', 'Referer' => 'http://localhost/start', 'Accept-Language' => $by === 'header' ? $language : 'en'];
    if ($kind === 'api') {
        $headers = [...$headers, 'Authorization' => 'Bearer '.$tokens[$uri === '/mcp' ? 'mcp' : 'api'], 'Accept-Language' => $language];
    }
    if (in_array($kind, ['user', 'json'], true)) {
        $client->actingAs($user->fresh());
    }
    if ($by === 'session') {
        app('session')->driver()->put('locale', $language);
    }
    DB::beginTransaction();
    $response = $client->call($method, $by === 'query' ? "$uri?lang=$language" : $uri, server: (fn () => $this->transformHeadersToServerVars($headers))->call($client), content: json_encode($body, JSON_THROW_ON_ERROR));
    DB::rollBack();
    $isJson = str_contains((string) $response->headers->get('Content-Type'), 'json');

    return [
        'status' => $response->getStatusCode(),
        'errors' => $isJson ? null : session('errors')?->getBag('default')->getMessages(),
        'body' => $isJson ? json_decode((string) $response->getContent(), true, flags: JSON_THROW_ON_ERROR) : null,
    ];
};

$calls = [];
$skipped = [];
foreach ($routes as $kind => $asked) {
    foreach ($asked as [$method, $uri, $shape]) {
        $kept = 0;
        // What chance reaches too seldom: the app's own refusals, alone in an otherwise good body.
        $alone = match (true) {
            str_starts_with($uri, '/settings/categories') => ['name' => 'Rent', 'icon' => 'Home', 'color' => 'blue', 'type' => 'expense', 'parent_id' => '3f0c2f43-6a53-4f0e-9d3c-1f7a3f1f0a11'],
            $method === 'PATCH' && $uri === "/transactions/{$ids['transaction']}" => ['transaction_date' => '1800-01-01'],
            default => null,
        };
        for ($try = 0; $try < 14 && $kept < 5; $try++) {
            $body = [];
            foreach ($shape as $field => $value) {
                if ($uri === '/mcp' || ($try > 0 && $maybe(80))) {
                    $body[$field] = $value();
                }
            }
            if ($try === 1 && $alone !== null) {
                $body = $alone;
            }
            $by = $kind === 'guest' ? $pick(['header', 'query', 'session']) : 'user';
            $answers = [];
            foreach ($languages as $language) {
                $answers[$language] = $send($kind, $method, $uri, $body, $language, $by);
            }
            if (array_filter($answers, fn (array $answer): bool => $answer['status'] === 422 || $answer['errors'] || ($answer['body']['result']['isError'] ?? false)) === $answers) {
                $calls[] = ['kind' => $kind, 'method' => $method, 'uri' => $uri, 'by' => $by, 'body' => (object) $body, 'answers' => $answers];
                $kept++;
            } else {
                $skipped["$method $uri {$answers['en']['status']}"] = ($skipped["$method $uri {$answers['en']['status']}"] ?? 0) + 1;
            }
        }
    }
}
DB::rollBack();
fwrite(STDERR, json_encode(['messages' => count($messages), 'calls' => count($calls), 'not refused' => $skipped], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES)."\n");

echo json_encode([
    'at' => '2027-03-10T12:00:00Z', 'user' => $user->id, 'tokens' => $tokens, 'sql' => array_values(array_filter($sql)),
    'messages' => $messages, 'lines' => $lines, 'calls' => $calls,
], JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), "\n";
