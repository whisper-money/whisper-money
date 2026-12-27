<?php

/*
 * What PHP's `demo:reset` leaves in the database, for `console_commands/demo_reset.rs`.
 *
 * Each case picks the account to reset (the demo, enabled or not; the press account; the
 * app-store reviewer's; one named with --email, with or without --password and --imported; any of
 * them with its configuration missing), on a random day at a random time, for a user that may not
 * exist yet or may already hold a seeded account's worth of data (accounts, transactions with
 * labels, a savings goal, a rule, a budget with periods, settings, an old subscription) in any
 * time zone. A bystander with data of their own sits beside it. Then `mt_srand($seed)` and the
 * command runs, with the queue faked. The Rust port draws from the same Mersenne Twister, so the
 * same seed must leave the same rows.
 *
 * Recorded per case: the rows before (to restore them under the same ids), the options, the
 * configuration, the exit code, the output, and what canonical queries over every table the
 * reset touches read afterwards, for the user and the bystander. Those queries name rows by what
 * they hold, never by id, so they read the same in both databases; Rust runs the very same SQL.
 * A query that reads many rows keeps their count, the SHA-256 of them all (sorted bytewise, joined
 * by newlines) and the first few.
 *
 * Every bank the datasets name exists before the reset: a missing one makes PHP build it with
 * `Bank::factory()`, whose Faker draws from the same Mersenne Twister and shifts every draw after
 * it. That path has its own test.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php -d memory_limit=1G rust/tests/fixtures/demo-reset-by-php.php \
 *         > rust/tests/fixtures/demo-reset-by-php.json
 */

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\AutomationRule;
use App\Models\Budget;
use App\Models\Category;
use App\Models\Label;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;
use App\Services\BudgetPeriodService;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

const CASES = 36;
const BYSTANDER = 'bystander@whisper.test';
const BANKS = ['BBVA', 'ING Direct', 'Indexa Capital', 'Binance', 'Other Bank'];
/** Lines a query keeps whole; past that, only the first ones. */
const KEPT_LINES = 40;

mt_srand(20261221);
config(['logging.default' => 'null', 'cache.default' => 'array']);

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;

/*
 * The canonical queries. Each reads one string per row, the row's columns joined by `|`, with
 * every reference to another row replaced by what that row holds, and is bound to one email.
 */
$generated = collect(DB::select("select table_name as table_name, column_name as column_name from information_schema.columns where table_schema = database() and extra like '%GENERATED%'"))
    ->map(fn (object $column): string => "{$column->table_name}.{$column->column_name}")
    ->all();
$columns = fn (string $table): array => array_values(array_filter(
    DB::getSchemaBuilder()->getColumnListing($table),
    fn (string $column): bool => ! in_array("{$table}.{$column}", $generated, true),
));
$owner = '(select id from users where email = ?)';
$names = [
    'user_id' => fn (string $alias): string => "if({$alias}.user_id = {$GLOBALS['owner']}, '{user}', (select email from users where id = {$alias}.user_id))",
    'owner_id' => fn (string $alias): string => "(select email from users where id = {$alias}.owner_id)",
    'space_id' => fn (string $alias): string => "(select concat(name, '/', personal) from spaces where id = {$alias}.space_id)",
    'current_space_id' => fn (string $alias): string => "(select concat(name, '/', personal) from spaces where id = {$alias}.current_space_id)",
    'bank_id' => fn (string $alias): string => "(select name from banks where id = {$alias}.bank_id)",
    'account_id' => fn (string $alias): string => "(select name from accounts where id = {$alias}.account_id)",
    'auto_tag_account_id' => fn (string $alias): string => "(select name from accounts where id = {$alias}.auto_tag_account_id)",
    'category_id' => fn (string $alias): string => "(select name from categories where id = {$alias}.category_id)",
    'action_category_id' => fn (string $alias): string => "(select name from categories where id = {$alias}.action_category_id)",
    'parent_id' => fn (string $alias): string => "(select name from categories where id = {$alias}.parent_id)",
    'label_id' => fn (string $alias): string => "(select name from labels where id = {$alias}.label_id)",
    'budget_id' => fn (string $alias): string => "(select name from budgets where id = {$alias}.budget_id)",
    'budget_period_id' => fn (string $alias): string => "(select concat(b.name, '@', p.start_date) from budget_periods p join budgets b on b.id = p.budget_id where p.id = {$alias}.budget_period_id)",
    'transaction_id' => fn (string $alias): string => "(select concat(t.description, '@', t.transaction_date, '@', t.amount, '@', a.name) from transactions t join accounts a on a.id = t.account_id where t.id = {$alias}.transaction_id)",
];
$GLOBALS['owner'] = $owner;
$canonical = function (string $table, string $where, array $extra = [], array $skip = []) use ($columns, $names): string {
    $parts = [];
    foreach ($columns($table) as $column) {
        if ($column === 'id' || in_array($column, $skip, true)) {
            continue;
        }
        $expression = isset($names[$column]) ? $names[$column]('r') : "r.`{$column}`";
        $parts[] = "ifnull(cast({$expression} as char), '∅')";
    }
    foreach ($extra as $expression) {
        $parts[] = "ifnull(cast({$expression} as char), '∅')";
    }

    return 'select concat_ws(\'|\', '.implode(', ', $parts).") as line from {$table} r where {$where} order by line";
};
$ofOwner = "r.user_id = {$owner}";
$ofAccounts = "r.account_id in (select id from accounts where user_id = {$owner})";
$queries = [
    'users' => $canonical('users', 'r.email = ?', skip: ['password', 'remember_token']),
    'spaces' => $canonical('spaces', "r.owner_id = {$owner}"),
    'space_user' => $canonical('space_user', $ofOwner),
    'user_settings' => $canonical('user_settings', $ofOwner),
    'subscriptions' => str_replace('r.`stripe_id`', 'replace(r.stripe_id, r.user_id, \'{user}\')', $canonical('subscriptions', $ofOwner)),
    'categories' => $canonical('categories', $ofOwner),
    'labels' => $canonical('labels', $ofOwner),
    'accounts' => $canonical('accounts', $ofOwner),
    'account_balances' => $canonical('account_balances', $ofAccounts),
    'loan_details' => $canonical('loan_details', $ofAccounts),
    'real_estate_details' => $canonical('real_estate_details', $ofAccounts),
    'transactions' => $canonical('transactions', $ofOwner, [
        '(select group_concat(l.name order by l.name) from label_transaction lt join labels l on l.id = lt.label_id where lt.transaction_id = r.id)',
    ]),
    'savings_goals' => $canonical('savings_goals', $ofOwner),
    'automation_rules' => $canonical('automation_rules', $ofOwner, [
        '(select group_concat(l.name order by l.name) from automation_rule_labels al join labels l on l.id = al.label_id where al.automation_rule_id = r.id)',
    ]),
    'budgets' => $canonical('budgets', $ofOwner, [
        '(select group_concat(c.name order by c.name) from budget_category bc join categories c on c.id = bc.category_id where bc.budget_id = r.id)',
        '(select group_concat(l.name order by l.name) from budget_label bl join labels l on l.id = bl.label_id where bl.budget_id = r.id)',
    ]),
    'budget_periods' => $canonical('budget_periods', "r.budget_id in (select id from budgets where user_id = {$owner})"),
    'budget_transactions' => $canonical('budget_transactions', "r.budget_period_id in (select p.id from budget_periods p join budgets b on b.id = p.budget_id where b.user_id = {$owner})"),
    'banks' => $canonical('banks', "r.user_id is null and r.name in ('".implode("', '", BANKS)."')"),
];

/** The rows a table holds for these users, every value as a string, to be restored under the same ids. */
$dumps = [
    'users' => 'email in (?, ?)',
    'spaces' => 'owner_id in (select id from users where email in (?, ?))',
    'space_user' => 'user_id in (select id from users where email in (?, ?))',
    'user_settings' => 'user_id in (select id from users where email in (?, ?))',
    'banks' => 'user_id is null and name in (\''.implode("', '", BANKS).'\')',
    'categories' => 'user_id in (select id from users where email in (?, ?))',
    'labels' => 'user_id in (select id from users where email in (?, ?))',
    'accounts' => 'user_id in (select id from users where email in (?, ?))',
    'account_balances' => 'account_id in (select id from accounts where user_id in (select id from users where email in (?, ?)))',
    'transactions' => 'user_id in (select id from users where email in (?, ?))',
    'label_transaction' => 'label_id in (select id from labels where user_id in (select id from users where email in (?, ?)))',
    'savings_goals' => 'user_id in (select id from users where email in (?, ?))',
    'automation_rules' => 'user_id in (select id from users where email in (?, ?))',
    'automation_rule_labels' => 'label_id in (select id from labels where user_id in (select id from users where email in (?, ?)))',
    'budgets' => 'user_id in (select id from users where email in (?, ?))',
    'budget_category' => 'budget_id in (select id from budgets where user_id in (select id from users where email in (?, ?)))',
    'budget_periods' => 'budget_id in (select id from budgets where user_id in (select id from users where email in (?, ?)))',
    'budget_transactions' => 'transaction_id in (select id from transactions where user_id in (select id from users where email in (?, ?)))',
    'subscriptions' => 'user_id in (select id from users where email in (?, ?))',
];

/** Some of a seeded account's worth of data, as a reset finds it the next day. */
$holdData = function (User $user) use ($pick, $chance): void {
    $space = $user->activeSpace();
    $category = Category::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'name' => 'Old category']);
    $label = Label::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'name' => 'Old label']);
    $bank = DB::table('banks')->whereNull('user_id')->where('name', $pick(BANKS))->value('id');
    for ($index = mt_rand(1, 2); $index > 0; $index--) {
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $space->id,
            'bank_id' => $bank,
            'name' => 'Old account '.$index,
            'type' => $pick([AccountType::Checking, AccountType::Savings]),
            'currency_code' => $user->currency_code,
        ]);
        AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => now()->subDays(3)->toDateString(), 'balance' => mt_rand(100, 99999)]);
        for ($row = mt_rand(1, 3); $row > 0; $row--) {
            $transaction = Transaction::factory()->create([
                'user_id' => $user->id,
                'space_id' => $space->id,
                'account_id' => $account->id,
                'category_id' => $category->id,
                'currency_code' => $user->currency_code,
                'transaction_date' => now()->subDays(mt_rand(0, 40))->toDateString(),
            ]);
            if ($chance(0.5)) {
                $transaction->labels()->attach($label->id);
            }
        }
    }
    if ($chance(0.6)) {
        SavingsGoal::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'label_id' => $label->id]);
    }
    if ($chance(0.6)) {
        $rule = AutomationRule::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'action_category_id' => $category->id]);
        $rule->labels()->attach($label->id);
    }
    if ($chance(0.6)) {
        $budget = Budget::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'name' => 'Old budget']);
        $budget->categories()->sync([$category->id]);
        app(BudgetPeriodService::class)->generatePeriod($budget, 5000);
    }
    if ($chance(0.7)) {
        $user->setting()->updateOrCreate([], [
            'notify_monthly_summary' => $chance(0.5),
            'notify_achievements' => $chance(0.5),
            'include_loans_in_net_worth_chart' => $chance(0.5),
            'chart_color_scheme' => $pick(['neutral', 'colorful']),
        ]);
    }
    if ($chance(0.6)) {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_old_'.Str::random(8), 'stripe_status' => 'canceled', 'stripe_price' => 'price_old']);
    }
};

$kernel = app(Kernel::class);
$cases = [];

for ($case = 0; $case < CASES; $case++) {
    DB::beginTransaction();
    DB::statement('SET FOREIGN_KEY_CHECKS=0');
    foreach (['users' => 'email like ?', 'banks' => 'name in (?, ?, ?, ?, ?)'] as $table => $where) {
        DB::table($table)->whereRaw($where, $table === 'users' ? ['%@whisper.test'] : BANKS)->delete();
    }
    DB::statement('SET FOREIGN_KEY_CHECKS=1');

    $now = Carbon::create(mt_rand(2025, 2027), mt_rand(1, 12), $pick([1, mt_rand(2, 27), 28]), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59), 'UTC');
    if ($chance(0.2)) {
        $now = $now->endOfMonth()->setTime(mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59));
    }
    Carbon::setTestNow($now->copy()->subDay());
    CarbonImmutable::setTestNow($now->copy()->subDay());

    foreach (BANKS as $name) {
        DB::table('banks')->insert([
            'id' => (string) Str::uuid(),
            'user_id' => null,
            'name' => $name,
            'logo' => $pick([null, 'https://cdn.example/'.Str::slug($name).'.png', '/images/banks/logos/bbva.png']),
            'created_at' => now(),
            'updated_at' => now(),
        ]);
    }

    $scenario = $pick(['demo', 'demo', 'demo-disabled', 'demo-unset', 'press', 'press', 'press-unset', 'review', 'review', 'review-unset', 'email', 'email', 'email-no-password']);
    $config = [
        'app.demo.enabled' => $scenario !== 'demo-disabled',
        'app.demo.email' => $scenario === 'demo-unset' ? '' : 'demo@whisper.test',
        'app.demo.password' => $scenario === 'demo-unset' ? '' : 'demo',
        'app.press.email' => 'press@whisper.test',
        'app.press.password' => $scenario === 'press-unset' ? null : '123456789',
        'app.review.email' => 'review@whisper.test',
        'app.review.password' => $scenario === 'review-unset' ? null : 'review-secret',
    ];
    config($config);
    $options = match ($scenario) {
        'press', 'press-unset' => ['--press' => true],
        'review', 'review-unset' => ['--review' => true] + ($chance(0.3) ? ['--imported' => true] : []),
        'email' => ['--email' => 'named@whisper.test', '--password' => 'named-secret'] + ($chance(0.5) ? ['--imported' => true] : []),
        'email-no-password' => ['--email' => 'named@whisper.test'],
        default => $chance(0.2) ? ['--imported' => true] : [],
    };
    if ($chance(0.15) && ! isset($options['--email'])) {
        $options['--email'] = '';
    }
    $email = match (true) {
        str_starts_with($scenario, 'press') => 'press@whisper.test',
        str_starts_with($scenario, 'review') => 'review@whisper.test',
        str_starts_with($scenario, 'email') => 'named@whisper.test',
        default => 'demo@whisper.test',
    };
    $password = match (true) {
        str_starts_with($scenario, 'press') => '123456789',
        str_starts_with($scenario, 'review') => 'review-secret',
        str_starts_with($scenario, 'email') => 'named-secret',
        default => 'demo',
    };

    $bystander = User::factory()->create(['email' => BYSTANDER, 'name' => 'Bystander']);
    $holdData($bystander);
    if ($chance(0.6)) {
        $user = User::factory()->create([
            'email' => $email,
            'name' => $pick(['Old name', 'Demo User']),
            'locale' => $pick(['es', 'en', null]),
            'currency_code' => $pick(['EUR', 'USD', 'GBP']),
            'timezone' => $pick(['UTC', 'Europe/Madrid', 'Pacific/Auckland', 'America/Los_Angeles', null]),
            'onboarded_at' => $chance(0.5) ? now()->subDays(mt_rand(1, 300)) : null,
            'email_verified_at' => $chance(0.7) ? now()->subDays(mt_rand(1, 300)) : null,
        ]);
        $holdData($user);
    }

    $before = [];
    foreach ($dumps as $table => $where) {
        $before[$table] = array_map(
            fn (object $row): array => array_map(fn (mixed $value): ?string => $value === null ? null : (string) $value, (array) $row),
            DB::select("select * from {$table} where {$where}", str_contains($where, '?') ? [$email, BYSTANDER] : []),
        );
    }

    Carbon::setTestNow($now);
    CarbonImmutable::setTestNow($now);
    Queue::fake();
    Mail::fake();
    Notification::fake();
    app()->forgetInstance('queue.connection');

    $seed = mt_rand(0, 2 ** 31 - 1);
    mt_srand($seed);
    $exit = Artisan::call('demo:reset', $options + ['--no-interaction' => true]);
    $output = Artisan::output();
    mt_srand(20261221 + $case + 1);

    $after = [];
    foreach ([$email, BYSTANDER] as $who) {
        foreach ($queries as $name => $sql) {
            $lines = array_column(DB::select($sql, array_fill(0, substr_count($sql, '?'), $who)), 'line');
            // Byte order, which needs no collation to agree on.
            sort($lines, SORT_STRING);
            $after[$who === BYSTANDER ? 'bystander' : 'user'][$name] = [
                'count' => count($lines),
                'sha256' => hash('sha256', implode("\n", $lines)),
                'lines' => array_slice($lines, 0, KEPT_LINES),
            ];
        }
    }

    $cases[] = [
        'now' => $now->format('Y-m-d H:i:s'),
        'seed' => $seed,
        'scenario' => $scenario,
        'config' => $config,
        'options' => $options,
        'email' => $email,
        'password' => $password,
        'before' => $before,
        'exit' => $exit,
        'output' => $output,
        'after' => $after,
    ];
    DB::rollBack();
}

echo json_encode(['queries' => $queries, 'cases' => $cases], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
