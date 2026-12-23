<?php

/*
 * What the MCP tools that write (the dashboard and widget ones are in
 * `mcp-dashboard-tools-by-php.php`) answer and leave in the database, for `mcp_write_tools_parity.rs`: random users with rows of their own and of
 * another member in a space they share, whose assistant calls each tool with random arguments, some
 * of them spoiled. Jobs run at once, so what a write sets off is compared too.
 *
 * The worlds past the sixteenth are scripted: the calls of `McpWriteToolsTest`, `McpOwnRowsTest`
 * and `McpSavingsGoalToolsTest`, one by one. The last ones are random again, over rules, budgets and
 * savings goals.
 *
 * Each call keeps the rows it wrote, read by the query in `state`, with every id it made up as `new`.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/mcp-write-tools-by-php.php \
 *         > rust/tests/fixtures/mcp-write-tools-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Enums\LabelSource;
use App\Enums\PropertyType;
use App\Enums\TransactionSource;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\AutomationRule;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\Category;
use App\Models\CreditCardDetail;
use App\Models\Label;
use App\Models\LoanDetail;
use App\Models\RealEstateDetail;
use App\Models\SavingsGoal;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use App\Services\SavingsGoals\SavingsGoalPeriodService;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Foundation\Testing\DatabaseTransactionsManager;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
config(['app.debug' => false, 'cache.default' => 'array', 'subscriptions.enabled' => true, 'queue.default' => 'sync', 'queue.connections.sync.after_commit' => true]);
Mail::fake();
Notification::fake();
// The bootstrap fakes the queue: here a job runs as soon as the write commits, as in production.
app()->forgetInstance('queue');
Queue::clearResolvedInstance('queue');
$transactions = new DatabaseTransactionsManager([DB::getDefaultConnection()]);
app()->instance('db.transactions', $transactions);
DB::connection()->setTransactionManager($transactions);

const PALETTE = ['amber', 'blue', 'cyan', 'teal', 'yellow'];
const MANUAL_TYPES = [AccountType::Checking, AccountType::Savings, AccountType::Investment, AccountType::Others];

/** Rows of `$user` in `$space`: every kind of account, a category tree, labels, transactions, splits. */
$seed = function (User $user, Space $space, CarbonImmutable $now) use ($pick, $maybe): void {
    $owned = ['user_id' => $user->id, 'space_id' => $space->id];
    $day = fn (int $back): string => $now->subDays(mt_rand(-3, $back))->toDateString();
    $name = fn (string $kind): string => $pick(['Ñu "x"', 'Casa/Hogar', 'mid ☕']).' '.$kind.' '.mt_rand(1, 999_999);

    $categories = [];
    foreach ([CategoryType::Expense, CategoryType::Income, CategoryType::Transfer, $pick(CategoryType::cases())] as $type) {
        $root = Category::factory()->create([...$owned, 'type' => $type, 'name' => $name('root')]);
        $child = Category::factory()->create([...$owned, 'type' => $type, 'name' => $name('child'), 'parent_id' => $root->id, 'cashflow_direction' => $root->cashflow_direction]);
        $categories = [...$categories, $root, $child];
        if ($maybe(50)) {
            $categories[] = Category::factory()->create([...$owned, 'type' => $type, 'name' => $name('leaf'), 'parent_id' => $child->id, 'cashflow_direction' => $root->cashflow_direction]);
        }
    }
    // A name also at the root level, which moving or promoting its twin runs into.
    Category::factory()->create([...$owned, 'type' => CategoryType::Expense, 'name' => $categories[1]->name]);
    Category::factory()->create([...$owned, 'type' => CategoryType::Expense, 'name' => $name('gone'), 'deleted_at' => $now]);
    $labels = [];
    foreach (range(0, 4) as $index) {
        $labels[] = Label::factory()->create([...$owned, 'name' => $name('label'), 'archived_at' => $index === 0 || $maybe(15) ? $now->subDays(3) : null, 'deleted_at' => $index === 4 ? $now : null]);
    }
    SavingsGoal::factory()->create([...$owned, 'name' => $name('goal')]);

    $accounts = [];
    $account = function (AccountType $type, array $extra = []) use ($owned, $user, $name, $pick, &$accounts): Account {
        return $accounts[] = Account::factory()->create([
            ...$owned, 'type' => $type, 'name' => $name($type->value), 'currency_code' => $pick([$user->currency_code, $user->currency_code, 'USD']), 'position' => count($accounts), ...$extra,
        ]);
    };
    $account(AccountType::Checking);
    $account($pick(MANUAL_TYPES), ['ownership_percentage' => 50, 'ownership_applies_to_balance' => $maybe(50)]);
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
    $account(AccountType::Checking, ['banking_connection_id' => $connection->id, 'external_account_id' => (string) Str::uuid(), 'linked_at' => $now]);
    $card = $account(AccountType::CreditCard);
    if ($maybe(75)) {
        $closing = $now->subDays(mt_rand(0, 20));
        CreditCardDetail::factory()->create(['account_id' => $card->id, 'credit_limit' => $maybe(60) ? mt_rand(1000, 900_000) : null, 'statement_closing_date' => $closing->toDateString(), 'payment_due_date' => $closing->addDays(5)->toDateString(), 'statement_frequency' => $pick(['monthly', 'weekly'])]);
    }
    $loan = $account(AccountType::Loan);
    LoanDetail::factory()->create(['account_id' => $loan->id, 'start_date' => $now->subMonths(mt_rand(1, 30))->toDateString()]);
    $account(AccountType::Loan);
    $home = $account(AccountType::RealEstate);
    RealEstateDetail::factory()->create(['account_id' => $home->id, 'purchase_date' => $now->subMonths(mt_rand(1, 30))->toDateString(), 'address' => 'Calle Mayor 1', 'linked_loan_account_id' => $maybe(50) ? $loan->id : null]);
    foreach ($accounts as $one) {
        if ($one->type !== AccountType::CreditCard) {
            foreach (array_unique(array_map(fn (): string => $day(40), range(0, 4))) as $date) {
                AccountBalance::factory()->create(['account_id' => $one->id, 'balance_date' => $date, 'balance' => mt_rand(-90_000, 900_000), 'invested_amount' => $maybe(20) ? mt_rand(0, 9000) : null, 'derived' => $maybe(40)]);
            }
        }
    }

    $live = array_slice($categories, 0, 6);
    foreach ([Budget::factory()->monthly()->forCategories($live[0]), Budget::factory()->monthly()->forLabels([$labels[1], $labels[2]]), Budget::factory()->catchAll()->monthly()] as $budget) {
        $budget = $budget->create([...$owned, 'name' => $name('budget')]);
        BudgetPeriod::factory()->create(['budget_id' => $budget->id, 'start_date' => $now->startOfMonth()->toDateString(), 'end_date' => $now->endOfMonth()->toDateString(), 'allocated_amount' => 50_000]);
    }

    $transaction = function (array $extra = []) use ($owned, $accounts, $live, $labels, $day, $name, $pick, $maybe): Transaction {
        $on = $pick(array_slice($accounts, 0, 4));
        $category = $maybe(70) ? $pick($live)->id : null;
        $created = Transaction::factory()->create([
            ...$owned, 'account_id' => $on->id, 'currency_code' => $on->currency_code, 'category_id' => $category, 'amount' => $pick([-1, -1, 1]) * mt_rand(40, 90_000),
            'category_source' => $category === null ? null : $pick(['manual', 'rule', 'ai', null]), 'ai_confidence' => $category !== null && $maybe(30) ? 0.75 : null,
            'description' => $name('spent'), 'transaction_date' => $day(35), 'notes' => $pick([null, "line\ntwo"]), 'creditor_name' => $pick([null, 'Café Ñ/1']),
            ...($maybe(25) ? ['source_description' => $name($pick(['spent', 'casa', 'mid']))] : []),
            'source' => $pick([TransactionSource::ManuallyCreated, TransactionSource::ManuallyCreated, TransactionSource::EnableBanking, TransactionSource::Imported]), ...$extra,
        ]);
        // The backfill hasn't reached a few.
        if ($maybe(10)) {
            DB::table('transactions')->where('id', $created->id)->update(['source_description' => null]);
        }
        foreach ($pick([[], [], [0], [1], [1, 2], [4]]) as $label) {
            DB::table('label_transaction')->insert(['id' => (string) Str::uuid7(), 'label_id' => $labels[$label]->id, 'transaction_id' => $created->id]);
        }

        return $created;
    };
    foreach (range(1, 14) as $_) {
        $transaction();
    }
    $transaction(['deleted_at' => $now]);
    foreach (range(1, 2) as $_) {
        $original = $transaction(['deleted_at' => $now, 'amount' => -1000]);
        foreach ([-300, -700] as $amount) {
            $transaction(['split_parent_id' => $original->id, 'amount' => $amount, 'account_id' => $original->account_id, 'source' => $original->source]);
        }
    }
};

/** Rows of `$user` in `$space` for the tools that plan: rules, budgets, goals and a savings account they feed on. */
$seedPlans = function (User $user, Space $space, CarbonImmutable $now) use ($pick, $maybe): void {
    $owned = ['user_id' => $user->id, 'space_id' => $space->id];
    $rows = fn (string $model): array => $model::query()->where($owned)->orderBy('id')->get()->all();
    [$categories, $labels] = [$rows(Category::class), $rows(Label::class)];
    foreach ([['spent', 'description'], ['casa', 'description'], ['café', 'creditor_name'], ['ñu', 'description'], ['nowhere', 'notes'], ['mid', 'description']] as $index => [$word, $variable]) {
        $rule = AutomationRule::factory()->create([...$owned, 'title' => "Rule {$index}", 'priority' => $index, 'rules_json' => ['in' => [$word, ['var' => $variable]]],
            'action_category_id' => $index % 3 === 0 ? null : $pick($categories)->id, 'action_note' => $maybe(30) ? 'noted' : null, 'deleted_at' => $index === 4 ? $now : null]);
        foreach ($index % 3 === 0 ? [0, 1] : $pick([[], [2]]) as $label) {
            $rule->labels()->attach($labels[$label]->id);
        }
    }
    foreach ([['archived_at' => $now], ['deleted_at' => $now], ['name' => 'Plain'], ['name' => 'Weekly', 'period_type' => 'weekly', 'period_start_day' => 1]] as $extra) {
        $budget = Budget::factory()->monthly()->forCategories($pick($categories))->create([...$owned, 'name' => 'Food', ...$extra]);
        foreach ([-1, 0, 1] as $month) {
            $start = $now->startOfMonth()->addMonths($month);
            BudgetPeriod::factory()->create(['budget_id' => $budget->id, 'start_date' => $start->toDateString(), 'end_date' => $start->endOfMonth()->toDateString(), 'allocated_amount' => 50_000]);
        }
    }
    $account = Account::factory()->create([...$owned, 'type' => AccountType::Savings, 'name' => 'Hucha '.($space->personal ? 1 : 2), 'currency_code' => $user->currency_code]);
    foreach ([0, 1, 1, 40, 70] as $back) {
        Transaction::factory()->create([...$owned, 'account_id' => $account->id, 'currency_code' => $user->currency_code, 'category_id' => null, 'amount' => mt_rand(-500, 30_000), 'transaction_date' => $now->subDays($back)->toDateString()]);
    }
    $goal = fn (array $extra): array => [...$owned, 'created_at' => $now->subMonths(2), 'name' => 'Goal '.mt_rand(1, 999_999), ...$extra];
    foreach ([SavingsGoal::factory()->monthly(), SavingsGoal::factory()->incomeRate(12.5), SavingsGoal::factory()->monthly()->state(['notify_on_month_end_reminder' => false]), SavingsGoal::factory()->archived(500), SavingsGoal::factory()->state(['deleted_at' => $now]), SavingsGoal::factory()->state(['target_date' => '2030-01-01'])] as $factory) {
        $made = $factory->create($goal([]));
        if ($made->isMonthly()) {
            app(SavingsGoalPeriodService::class)->advance($made);
        }
    }
};

/**
 * The scripted worlds: each seeds its rows and gives its calls, as the tool, its arguments and part
 * of what it answers when it refuses.
 *
 * @var list<Closure(User, User, Space, CarbonImmutable): list<array{0: string, 1: array<string, mixed>, 2?: string}>>
 */
$scripts = [
    // Someone's first account.
    function (User $user): array {
        $card = ['name' => 'Visa', 'type' => 'credit_card', 'currency_code' => 'EUR'];

        return [
            ['create_account', ['name' => 'Cold wallet', 'type' => 'investment', 'currency_code' => 'BTC', 'balance' => 100_000_000], 'currency code'],
            ['create_account', ['name' => 'Like a bank', 'type' => 'checking', 'currency_code' => 'EUR', 'banking_connection_id' => 'made-up'], 'Whisper Money app'],
            ['create_account', [...$card, 'balance' => -50000], 'A credit card has no balance'],
            ['create_account', [...$card, 'statement_closing_date' => '2026-10-01', 'payment_due_date' => '2026-10-09', 'statement_frequency' => 'weekly'], '7 days'],
            ['create_account', ['name' => 'A flat with no type', 'type' => 'real_estate', 'currency_code' => 'EUR'], 'property type'],
            ['create_account', ['name' => 'Rainy day savings', 'type' => 'savings', 'currency_code' => 'EUR', 'balance' => 250_000]],
            ['create_account', [...$card, 'statement_closing_date' => '2026-03-05', 'payment_due_date' => '2026-03-20']],
            ['create_account', [...$card, 'statement_closing_date' => '2026-10-01', 'payment_due_date' => '2026-10-05', 'statement_frequency' => 'weekly']],
            ['create_account', [...$card, 'statement_closing_date' => '2026-10-15', 'payment_due_date' => '2026-10-15', 'statement_frequency' => 'monthly']],
            ['create_account', [...$card, 'statement_closing_date' => '2026-10-15', 'payment_due_date' => '2026-10-15', 'statement_frequency' => 'weekly']],
            ['create_account', [...$card, 'credit_limit' => 300000]],
        ];
    },
    // Accounts that exist.
    function (User $user, User $other, Space $shared, CarbonImmutable $now): array {
        $account = fn (AccountType $type, array $extra = []): Account => Account::factory()->create(['user_id' => $user->id, 'type' => $type, 'currency_code' => 'EUR', ...$extra]);
        $connected = fn (): Account => Account::factory()->connected()->create(['user_id' => $user->id, 'type' => 'checking', 'currency_code' => 'EUR', 'banking_connection_id' => BankingConnection::factory()->create(['user_id' => $user->id])->id]);
        $checking = $account(AccountType::Checking);
        $bank = $connected();
        $moving = $connected();
        $bare = $account(AccountType::Loan);
        $loan = $account(AccountType::Loan);
        LoanDetail::factory()->create(['account_id' => $loan->id, 'start_date' => $now->subYear()->toDateString()]);
        $free = $account(AccountType::RealEstate);
        $taken = $account(AccountType::RealEstate);
        RealEstateDetail::factory()->create(['account_id' => $free->id, 'purchase_date' => '2024-02-03']);
        RealEstateDetail::factory()->create(['account_id' => $taken->id, 'purchase_date' => '2024-02-03', 'linked_loan_account_id' => $loan->id]);
        $card = $account(AccountType::CreditCard);
        $limited = $account(AccountType::CreditCard);
        CreditCardDetail::factory()->create(['account_id' => $limited->id, 'statement_closing_date' => '2026-04-25', 'payment_due_date' => '2026-05-10']);
        $weekly = $account(AccountType::CreditCard);
        CreditCardDetail::factory()->create(['account_id' => $weekly->id, 'statement_closing_date' => '2026-10-01', 'payment_due_date' => '2026-10-05', 'statement_frequency' => 'weekly']);
        AccountBalance::factory()->create(['account_id' => $checking->id, 'balance_date' => '2026-01-31', 'derived' => true]);
        $mortgage = ['name' => 'Mortgage', 'type' => 'loan', 'currency_code' => 'EUR', 'annual_interest_rate' => 2.5, 'loan_term_months' => 360, 'original_amount' => 20_000_000];

        return [
            ['create_account', [...$mortgage, 'balance' => 15_000_000, 'loan_start_date' => $now->subYears(3)->toDateString()]],
            ['create_account', ['name' => 'The flat', 'type' => 'real_estate', 'currency_code' => 'EUR', 'balance' => 30_000_000, 'property_type' => 'residential', 'purchase_price' => 24_000_000, 'purchase_date' => $now->subYears(4)->toDateString(), 'area_value' => 85.5, 'area_unit' => 'sqm']],
            ['create_account', [...$mortgage, 'linked_real_estate_account_id' => $taken->id], 'linked'],
            ['create_account', [...$mortgage, 'linked_real_estate_account_id' => $free->id]],
            ['create_account', ['name' => 'No type', 'type' => 'real_estate', 'currency_code' => 'EUR'], 'property type'],
            ['update_account', ['account_id' => $checking->id, 'name' => 'Joint', 'ownership_percentage' => 50]],
            ['update_account', ['account_id' => $bank->id, 'name' => 'Everyday', 'ownership_percentage' => 50, 'ownership_applies_to_balance' => true]],
            ['update_account', ['account_id' => $bank->id, 'currency_code' => 'USD'], 'reinterpret the whole history'],
            ['update_account', ['account_id' => $bank->id, 'bank_id' => $checking->bank_id], 'its bank comes from the connection'],
            ['update_account', ['account_id' => $bank->id, 'type' => 'investment'], 'nowhere to write'],
            ['update_account', ['account_id' => $moving->id, 'type' => 'savings']],
            ['update_account', ['account_id' => $loan->id, 'annual_interest_rate' => 1.75]],
            ['update_account', ['account_id' => $bare->id, 'annual_interest_rate' => 2.25], 'loan_term_months'],
            ['update_account', ['account_id' => $free->id, 'purchase_price' => 26_000_000]],
            // Empty text a column can't take: a new account isn't created, an old one stays saved.
            ['create_account', [...$mortgage, 'loan_term_months' => ''], 'internal server error'],
            ['create_account', [...$mortgage, 'loan_term_months' => '', 'original_amount' => null]],
            ['update_account', ['account_id' => $bare->id, 'name' => 'Bare', 'loan_term_months' => ''], 'annual_interest_rate'],
            ['update_account', ['account_id' => $bare->id, 'name' => 'Bare 2', 'annual_interest_rate' => 2, 'original_amount' => 5, 'loan_term_months' => ''], 'internal server error'],
            ['update_account', ['account_id' => $loan->id, 'name' => 'Loan', 'original_amount' => ''], 'internal server error'],
            // An empty start date is none; one that can't be stored fails, and never lands as another day.
            ['create_account', [...$mortgage, 'loan_start_date' => '']],
            ['create_account', [...$mortgage, 'loan_start_date' => ' '], 'internal server error'],
            ['update_account', ['account_id' => $loan->id, 'name' => 'Loan 2', 'loan_start_date' => '']],
            ['update_account', ['account_id' => $loan->id, 'name' => 'Loan 3', 'loan_start_date' => ' '], 'internal server error'],
            ['update_account', ['account_id' => $loan->id, 'name' => 'Loan 4', 'loan_start_date' => "2024-03-04\n"], 'internal server error'],
            ['update_account', ['account_id' => $bare->id, 'name' => 'Bare 3', 'loan_start_date' => '']],
            ['update_account', ['account_id' => $bare->id, ...array_slice($mortgage, 3), 'loan_start_date' => '99991211 +1 month'], 'internal server error'],
            ['update_account', ['account_id' => $bare->id, ...array_slice($mortgage, 3), 'loan_start_date' => ' '], 'internal server error'],
            ['update_account', ['account_id' => $bare->id, ...array_slice($mortgage, 3), 'loan_start_date' => '']],
            ['update_account', ['account_id' => $free->id, 'name' => 'Flat 2', 'purchase_date' => "2024-03-04\n"], 'internal server error'],
            ['update_account', ['account_id' => $free->id, 'name' => 'Flat', 'purchase_price' => ''], 'internal server error'],
            ['update_account', ['account_id' => $card->id, 'name' => 'Card', 'credit_limit' => ''], 'internal server error'],
            ['update_account', ['account_id' => $card->id, 'statement_closing_date' => '2026-04-25', 'payment_due_date' => '2026-04-20'], 'payment due date'],
            ['update_account', ['account_id' => $card->id, 'statement_closing_date' => '2026-04-01', 'payment_due_date' => '2026-05-17'], 'days'],
            ['update_account', ['account_id' => $card->id, 'statement_closing_date' => '2026-04-25'], 'payment due date'],
            ['update_account', ['account_id' => $card->id, 'statement_closing_date' => '2026-04-25', 'payment_due_date' => '2026-05-10']],
            ['update_account', ['account_id' => $card->id, 'statement_closing_date' => null, 'payment_due_date' => null]],
            ['update_account', ['account_id' => $weekly->id, 'statement_frequency' => 'monthly']],
            ['update_account', ['account_id' => $limited->id, 'name' => 'Renamed card']],
            ['update_account', ['account_id' => $limited->id, 'credit_limit' => 150_000]],
            ['update_account', ['account_id' => $limited->id, 'statement_closing_date' => null, 'payment_due_date' => null]],
            ['update_account', ['account_id' => $limited->id, 'credit_limit' => null]],
            ['create_balance', ['account_id' => $checking->id, 'balance' => 250_000, 'balance_date' => '2026-01-31']],
            ['create_balance', ['account_id' => $checking->id, 'balance' => 260_000, 'balance_date' => '2026-02-28']],
            ['create_balance', ['account_id' => $bank->id, 'balance' => 250_000], 'connected'],
            ['create_balance', ['account_id' => $card->id, 'balance' => 250_000], AccountType::NO_BALANCE_MESSAGE],
        ];
    },
    // Transactions, categories and labels.
    function (User $user, User $other): array {
        $owned = ['user_id' => $user->id];
        $manual = Account::factory()->create([...$owned, 'type' => 'checking', 'currency_code' => 'EUR']);
        $bank = Account::factory()->connected()->create([...$owned, 'type' => 'checking', 'currency_code' => 'EUR', 'banking_connection_id' => BankingConnection::factory()->create($owned)->id]);
        $card = Account::factory()->creditCard()->create([...$owned, 'currency_code' => 'EUR']);
        foreach ([[$manual, 9_000], [$bank, 50_000], [$card, 9_000]] as [$account, $balance]) {
            $account->balances()->create(['balance_date' => '2026-01-15', 'balance' => $balance]);
        }
        $category = Category::factory()->create([...$owned, 'name' => 'Groceries']);
        $label = Label::factory()->create([...$owned, 'name' => 'Shared']);
        $goalLabel = Label::factory()->create([...$owned, 'name' => 'New car', 'color' => 'blue', 'source' => LabelSource::SavingsGoal]);
        $spent = fn (Account $account, array $extra = []): Transaction => Transaction::factory()->create([...$owned, 'account_id' => $account->id, 'currency_code' => 'EUR', 'transaction_date' => '2026-01-15', 'amount' => -1_000, 'category_id' => null, 'notes' => null, ...$extra]);
        $imported = ['source' => TransactionSource::Imported];
        [$edited, $moved, $noted, $deleted, $split] = array_map(fn (int $amount): Transaction => $spent($manual, ['amount' => $amount]), [-1_000, -1_000, -1_000, -1_000, -5_000]);
        [$locked, $dropped, $categorized, $labelled] = array_map(fn (): Transaction => $spent($manual, $imported), range(1, 4));
        $synced = $spent($bank, ['source' => TransactionSource::EnableBanking]);
        $charged = $spent($card);
        $categorized2 = $spent($manual, ['category_id' => $category->id, 'category_source' => 'rule', 'ai_confidence' => 0.5]);
        $original = $spent($manual, ['amount' => -5_000, 'deleted_at' => '2026-01-20 00:00:00']);
        [$part] = array_map(fn (int $amount): Transaction => $spent($manual, ['amount' => $amount, 'split_parent_id' => $original->id]), [-3_000, -2_000]);
        $home = Category::factory()->create([...$owned, 'name' => 'Home', 'type' => 'expense', 'cashflow_direction' => 'hidden']);
        $savings = Category::factory()->create([...$owned, 'name' => 'Savings', 'type' => 'savings', 'cashflow_direction' => 'outflow']);
        $child = Category::factory()->childOf($home)->create([...$owned, 'name' => 'Rainy day']);
        Category::factory()->childOf($child)->create([...$owned, 'name' => 'Emergency fund']);
        $foreign = Category::factory()->create(['user_id' => $other->id]);
        $new = ['description' => 'Coffee', 'amount' => -450, 'transaction_date' => '2026-01-15', 'update_balance' => true];

        // Labels and categorizes what its text matches, as the transaction is created.
        $ruled = AutomationRule::factory()->create([...$owned, 'rules_json' => ['in' => ['taxi', ['var' => 'description']]], 'action_category_id' => $category->id]);
        $ruled->labels()->attach($label->id);

        return [
            ['create_transaction', ['account_id' => $manual->id, 'description' => 'Taxi home', 'amount' => -900, 'transaction_date' => '2026-01-15']],
            ['create_transaction', ['account_id' => $manual->id, 'description' => 'Taxi back', 'amount' => -900, 'transaction_date' => '2026-01-15', 'category_id' => $home->id, 'label_ids' => []]],
            ['create_transaction', ['account_id' => $manual->id, 'description' => 'Blue Bottle', 'amount' => -450, 'transaction_date' => '2026-01-15']],
            ['create_transaction', [...$new, 'account_id' => $bank->id]],
            ['create_transaction', [...$new, 'account_id' => $card->id]],
            ['update_transaction', ['transaction_id' => $charged->id, 'amount' => -2_000, 'update_balance' => true]],
            ['delete_transaction', ['transaction_id' => $charged->id, 'update_balance' => true]],
            ['update_transaction', ['transaction_id' => $edited->id, 'description' => 'Fresh description']],
            ['update_transaction', ['transaction_id' => $moved->id, 'account_id' => $bank->id, 'update_balance' => true]],
            ['update_transaction', ['transaction_id' => $noted->id, 'notes' => 'Just an annotation', 'update_balance' => true]],
            ['update_transaction', ['transaction_id' => $locked->id, 'description' => 'Renamed', 'amount' => -1, 'currency_code' => 'USD'], 'can change amount, currency_code.'],
            ['update_transaction', ['transaction_id' => $locked->id, 'description' => 'Mercadona']],
            ['update_transaction', ['transaction_id' => $synced->id, 'description' => 'Netflix']],
            ['update_transaction', ['transaction_id' => $part->id, 'description' => 'Renamed part'], 'split'],
            ['update_transaction', ['transaction_id' => $locked->id, 'transaction_date' => '2026-02-01']],
            ['update_transaction', ['transaction_id' => $locked->id, 'amount' => -700], 'Only manually-created transactions can change amount.'],
            ['update_transaction', ['transaction_id' => $locked->id, 'notes' => 'Reimbursed by work']],
            ['update_transaction', ['transaction_id' => $locked->id, 'notes' => null]],
            ['update_transaction', ['transaction_id' => $synced->id, 'notes' => 'From the old spreadsheet']],
            ['update_transaction', ['transaction_id' => $part->id, 'notes' => 'The camera, not the lens']],
            ['update_transaction', ['transaction_id' => $part->id, 'amount' => -1], 'split'],
            ['delete_transaction', ['transaction_id' => $part->id], 'split'],
            ['split_transaction', ['transaction_id' => $part->id, 'splits' => [['amount' => -1_500], ['amount' => -1_500]]], 'split'],
            ['merge_transaction_splits', ['transaction_id' => $part->id]],
            ['delete_transaction', ['transaction_id' => $deleted->id]],
            ['delete_transaction', ['transaction_id' => $dropped->id]],
            ['merge_transaction_splits', ['transaction_id' => $split->id], 'nothing to merge'],
            ['split_transaction', ['transaction_id' => $split->id, 'splits' => [['amount' => -3_000], ['amount' => -1_000]]], 'add up'],
            ['split_transaction', ['transaction_id' => $split->id, 'splits' => [['amount' => -6_000], ['amount' => 1_000]]], 'the same way'],
            ['split_transaction', ['transaction_id' => $split->id, 'splits' => [['amount' => -3_000, 'category_id' => $foreign->id], ['amount' => -2_000]]], 'not yours'],
            ['split_transaction', ['transaction_id' => $split->id, 'splits' => [['amount' => -3_000, 'category_id' => $category->id, 'label_ids' => [$label->id]], ['amount' => -2_000]]]],
            ['categorize_transaction', ['transaction_id' => $categorized->id, 'category_id' => $category->id]],
            ['categorize_transaction', ['transaction_id' => $categorized2->id, 'category_id' => $category->id]],
            ['label_transaction', ['transaction_id' => $labelled->id, 'add_label_ids' => [$label->id]]],
            ['create_category', ['name' => 'Travel', 'icon' => 'Plane', 'color' => 'blue', 'type' => 'expense']],
            ['update_category', ['category_id' => $category->id, 'name' => 'Food']],
            ['delete_category', ['category_id' => $category->id]],
            ['update_category', ['category_id' => $child->id, 'parent_id' => $savings->id]],
            ['create_label', ['name' => 'Business', 'color' => 'green']],
            ['update_label', ['label_id' => $label->id, 'name' => 'Work']],
            ['delete_label', ['label_id' => $label->id]],
            ['update_label', ['label_id' => $goalLabel->id, 'name' => 'Old car'], 'renamed with the goal'],
            ['delete_label', ['label_id' => $goalLabel->id], 'it can only go away with the goal'],
            ['update_label', ['label_id' => $goalLabel->id, 'color' => 'red']],
        ];
    },
    // Another member's rows in the space they share, and the user's own.
    function (User $user, User $other, Space $shared): array {
        $rows = fn (User $owner): array => (function () use ($owner, $shared): array {
            $owned = ['user_id' => $owner->id, 'space_id' => $shared->id];
            $account = Account::factory()->create([...$owned, 'type' => 'checking']);
            $spent = fn (array $extra = []): Transaction => Transaction::factory()->create([...$owned, 'account_id' => $account->id, 'amount' => -5_000, 'notes' => null, 'category_id' => null, 'transaction_date' => '2026-01-15', ...$extra]);

            return [$account, Category::factory()->create([...$owned, 'name' => 'Food '.$owner->id]), Label::factory()->create($owned), $spent(), $spent(['split_parent_id' => $spent(['deleted_at' => '2026-01-20 00:00:00'])->id])];
        })();
        [$theirAccount, $theirCategory, $theirLabel, $theirs, $theirPart] = $rows($other);
        [$account, $category, $label, $mine] = $rows($user);
        $gone = fn (string $noun, string $id): string => "No {$noun} with id {$id} in space {$shared->id}.";
        $new = ['description' => 'Groceries', 'amount' => -2_000, 'transaction_date' => '2026-01-15'];
        $halves = [['amount' => -3_000], ['amount' => -2_000]];

        return array_map(fn (array $call): array => [$call[0], [...$call[1], 'space' => $shared->id], ...array_slice($call, 2)], [
            ['update_account', ['account_id' => $theirAccount->id, 'name' => 'Mine now'], $gone('account', $theirAccount->id)],
            ['create_balance', ['account_id' => $theirAccount->id, 'balance' => 1_000], $gone('account', $theirAccount->id)],
            ['create_balance', ['account_id' => $account->id, 'balance' => 1_000]],
            ['update_transaction', ['transaction_id' => $theirs->id, 'notes' => 'Mine now'], $gone('transaction', $theirs->id)],
            ['categorize_transaction', ['transaction_id' => $theirs->id, 'category_id' => null], $gone('transaction', $theirs->id)],
            ['delete_transaction', ['transaction_id' => $theirs->id], $gone('transaction', $theirs->id)],
            ['label_transaction', ['transaction_id' => $theirs->id, 'add_label_ids' => [$label->id]], $gone('transaction', $theirs->id)],
            ['split_transaction', ['transaction_id' => $theirs->id, 'splits' => $halves], $gone('transaction', $theirs->id)],
            ['merge_transaction_splits', ['transaction_id' => $theirPart->id], $gone('transaction', $theirPart->id)],
            ['create_transaction', [...$new, 'account_id' => $theirAccount->id], $gone('account', $theirAccount->id)],
            ['create_transaction', [...$new, 'account_id' => $account->id, 'category_id' => $theirCategory->id], $gone('category', $theirCategory->id)],
            ['create_transaction', [...$new, 'account_id' => $account->id, 'category_id' => $category->id]],
            ['label_transaction', ['transaction_id' => $mine->id, 'add_label_ids' => [$theirLabel->id]], 'not labels of yours'],
            ['split_transaction', ['transaction_id' => $mine->id, 'splits' => [['amount' => -3_000, 'category_id' => $theirCategory->id], ['amount' => -2_000]]], 'One or more category ids are not yours'],
            ['split_transaction', ['transaction_id' => $mine->id, 'splits' => [['amount' => -3_000, 'label_ids' => [$theirLabel->id]], ['amount' => -2_000]]], 'One or more label ids are not yours'],
            ['label_transaction', ['transaction_id' => $mine->id, 'add_label_ids' => [$label->id]]],
            ['update_category', ['category_id' => $theirCategory->id, 'name' => 'Mine'], $gone('category', $theirCategory->id)],
            ['delete_category', ['category_id' => $theirCategory->id], $gone('category', $theirCategory->id)],
            ['update_label', ['label_id' => $theirLabel->id, 'name' => 'Mine'], $gone('label', $theirLabel->id)],
            ['delete_label', ['label_id' => $theirLabel->id], $gone('label', $theirLabel->id)],
            ['create_category', ['name' => 'Child', 'icon' => 'Home', 'color' => 'red', 'type' => 'expense', 'parent_id' => $theirCategory->id], $gone('category', $theirCategory->id)],
        ]);
    },
    // Automation rules.
    function (User $user): array {
        $owned = ['user_id' => $user->id];
        $account = Account::factory()->create($owned);
        $category = Category::factory()->create([...$owned, 'name' => 'Groceries']);
        $label = Label::factory()->create([...$owned, 'name' => 'Essentials']);
        $archived = Label::factory()->create([...$owned, 'archived_at' => now()]);
        foreach ([['Grocery Store', -1_000, '2026-01-15'], ['Grocery Store', -1_000, '2026-01-14'], ['Coffee Shop', -500, '2026-01-13']] as [$description, $amount, $day]) {
            Transaction::factory()->create([...$owned, 'account_id' => $account->id, 'category_id' => null, 'description' => $description, 'amount' => $amount, 'transaction_date' => $day]);
        }
        $grocery = ['in' => ['grocery', ['var' => 'description']]];
        $rule = AutomationRule::factory()->create([...$owned, 'priority' => 1, 'rules_json' => $grocery, 'action_category_id' => $category->id]);
        $rule->labels()->attach($label->id);
        $bare = AutomationRule::factory()->create([...$owned, 'priority' => 2, 'rules_json' => $grocery, 'action_category_id' => $category->id]);
        $new = fn (mixed $conditions): array => ['title' => 'New rule', 'priority' => 0, 'rules_json' => $conditions, 'action_category_id' => $category->id];

        return [
            ['create_automation_rule', [...$new($grocery), 'title' => 'Grocery rule']],
            ['create_automation_rule', $new(json_encode($grocery))],
            ['create_automation_rule', $new('not json'), 'non-empty JsonLogic object'],
            ['create_automation_rule', $new(['or' => [$grocery], 'and' => [$grocery]])],
            ['create_automation_rule', $new(['and' => [['or' => [['in' => ['amazon', ['var' => 'description']]], ['in' => ['amazon', ['var' => 'creditor_name']]]]], ['!' => ['in' => ['amazon prime', ['var' => 'description']]]], ['<' => [['var' => 'amount'], 0]]]])],
            ['create_automation_rule', $new(['and' => [['in' => ['github', ['var' => 'description']]], ['!=' => [['var' => 'amount'], -14]]]])],
            ['create_automation_rule', $new(['>' => [['var' => 'amount'], 12.0]])],
            ['create_automation_rule', $new(['in' => ['netflix', ['var' => 'merchant']]]), 'merchant'],
            ['create_automation_rule', $new(['contains' => [['var' => 'description'], 'netflix']]), 'contains'],
            ['create_automation_rule', $new(['and' => [['!' => ['in' => ['netflix', ['var' => 'payee']]]]]]), 'payee'],
            ['create_automation_rule', $new(['in' => ['netflix', ['var' => ['description', ['log' => 'x']]]]]), 'plain value'],
            ['create_automation_rule', $new(array_reduce(range(1, 25), fn (array $node): array => ['!' => $node], $grocery)), '20 levels'],
            ['create_automation_rule', $new([$grocery]), 'non-empty JsonLogic object'],
            ['create_automation_rule', ['title' => 'No action', 'priority' => 0, 'rules_json' => ['==' => [1, 1]]], 'action'],
            ['create_automation_rule', [...$new($grocery), 'action_label_ids' => [$archived->id]], 'archived'],
            ['create_automation_rule', [...$new($grocery), 'action_label_ids' => [$label->id, $label->id], 'action_note' => ' ']],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id, 'dry_run' => false], 'This token is read-only.', 2],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id]],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id, 'dry_run' => false]],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id]],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id, 'dry_run' => null, 'only_uncategorized' => false]],
            ['update_automation_rule', ['automation_rule_id' => $rule->id, 'title' => 'Supermarket rule']],
            ['update_automation_rule', ['automation_rule_id' => $rule->id, 'action_category_id' => null, 'rules_json' => json_encode(['==' => [['var' => 'amount'], -10]])]],
            ['update_automation_rule', ['automation_rule_id' => $rule->id, 'action_label_ids' => []], 'at least one action'],
            ['update_automation_rule', ['automation_rule_id' => $bare->id, 'action_category_id' => ''], 'at least one action'],
            ['delete_automation_rule', ['automation_rule_id' => $rule->id]],
            ['delete_automation_rule', ['automation_rule_id' => 'no-such-rule'], 'Call list_automation_rules to see valid ids.'],
        ];
    },
    // More matches than an apply goes over at once: the queue takes them.
    function (User $user): array {
        $owned = ['user_id' => $user->id];
        $account = Account::factory()->create($owned);
        Transaction::factory()->count(101)->create([...$owned, 'account_id' => $account->id, 'category_id' => null, 'description' => 'Grocery Store', 'amount' => -1_000, 'transaction_date' => '2026-01-15']);
        $rule = AutomationRule::factory()->create([...$owned, 'rules_json' => ['in' => ['grocery', ['var' => 'description']]], 'action_category_id' => Category::factory()->create($owned)->id]);

        return [['apply_automation_rule', ['automation_rule_id' => $rule->id, 'dry_run' => false]]];
    },
    // Budgets.
    function (User $user, User $other, Space $shared, CarbonImmutable $now): array {
        $owned = ['user_id' => $user->id];
        $category = Category::factory()->create([...$owned, 'name' => 'Groceries', 'type' => 'expense']);
        $deleted = Category::factory()->create([...$owned, 'deleted_at' => $now]);
        $label = Label::factory()->create($owned);
        $archivedLabel = Label::factory()->create([...$owned, 'archived_at' => $now]);
        Transaction::factory()->create([...$owned, 'account_id' => Account::factory()->create($owned)->id, 'category_id' => $category->id, 'transaction_date' => $now->subDays(2)->toDateString(), 'amount' => -7_500]);
        Budget::factory()->archived()->catchAll()->create($owned);
        $archived = Budget::factory()->archived()->create([...$owned, 'name' => 'Food Budget']);
        $foreign = Budget::factory()->create(['user_id' => $other->id]);
        [$edited, $kept, $dropped] = array_map(function (int $day) use ($owned, $now): Budget {
            $budget = Budget::factory()->create([...$owned, 'name' => 'Food Budget', 'period_type' => 'monthly', 'period_start_day' => $day, 'rollover_type' => 'reset']);
            foreach ([-1, 0, 1] as $month) {
                $start = $now->startOfMonth()->addMonths($month);
                $budget->periods()->create(['start_date' => $start, 'end_date' => $start->endOfMonth(), 'allocated_amount' => 50_000, 'carried_over_amount' => 0]);
            }

            return $budget;
        }, [1, 4, 1]);
        $new = ['name' => 'Food Budget', 'allocated_amount' => 50_000, 'period_type' => 'monthly', 'rollover_type' => 'reset'];

        return [
            ['create_budget', $new, 'at least one category or label'],
            ['create_budget', [...$new, 'period_start_day' => 1, 'category_ids' => [$category->id]]],
            ['create_budget', [...$new, 'period_type' => 'quarterly', 'rollover_type' => 'carry_over', 'period_start_day' => 15, 'category_ids' => [$category->id], 'expense_type' => 'fixed']],
            ['create_budget', [...$new, 'period_type' => 'weekly', 'period_start_day' => 15, 'category_ids' => [$category->id]], 'period start day'],
            ['create_budget', [...$new, 'category_ids' => [Category::factory()->create(['user_id' => $other->id])->id]], 'not categories you own'],
            ['create_budget', [...$new, 'category_ids' => [$category->id, $deleted->id]], 'not categories you own'],
            ['create_budget', [...$new, 'label_ids' => [Label::factory()->create(['user_id' => $other->id])->id]], 'not labels you own'],
            ['create_budget', [...$new, 'label_ids' => [$archivedLabel->id]], 'archived'],
            ['create_budget', [...$new, 'label_ids' => [$label->id], 'period_start_day' => '']],
            ['create_budget', [...$new, 'is_catch_all' => true]],
            ['create_budget', [...$new, 'is_catch_all' => true], 'catch-all'],
            ['create_budget', [...$new, 'period_type' => ['monthly'], 'category_ids' => [$category->id]], 'internal server error'],
            ['update_budget', ['budget_id' => $edited->id, 'name' => 'Groceries Budget', 'allocated_amount' => 60_000]],
            ['update_budget', ['budget_id' => $kept->id, 'name' => 'Renamed']],
            ['update_budget', ['budget_id' => $kept->id, 'period_type' => 'weekly', 'period_start_day' => 15]],
            ['update_budget', ['budget_id' => $foreign->id, 'name' => 'Hijacked'], 'list_budgets'],
            ['update_budget', ['budget_id' => $archived->id, 'name' => 'Groceries Budget'], 'archived'],
            ['delete_budget', ['budget_id' => $foreign->id], 'list_budgets'],
            ['delete_budget', ['budget_id' => $dropped->id]],
            ['delete_budget', ['budget_id' => $archived->id]],
        ];
    },
    // Savings goals.
    function (User $user, User $other, Space $shared, CarbonImmutable $now): array {
        $owned = ['user_id' => $user->id];
        $goal = function (array $extra, User $owner) use ($now): SavingsGoal {
            $goal = SavingsGoal::factory()->monthly()->create(['user_id' => $owner->id, 'created_at' => $now->subMonths(2), ...$extra]);
            app(SavingsGoalPeriodService::class)->advance($goal);

            return $goal;
        };
        $savings = fn (array $extra = []): Account => Account::factory()->create([...$owned, 'type' => AccountType::Savings, 'currency_code' => $user->currency_code, ...$extra]);
        [$rainy, $spare, $elsewhere] = [$savings(['name' => 'Rainy day']), $savings(['name' => 'Spare']), $savings(['space_id' => $shared->id])];
        $checking = Account::factory()->create([...$owned, 'type' => AccountType::Checking]);
        Transaction::factory()->create([...$owned, 'account_id' => $rainy->id, 'currency_code' => $user->currency_code, 'category_id' => null, 'amount' => 25_000, 'transaction_date' => $now->toDateString()]);
        Label::factory()->create([...$owned, 'name' => 'Taken']);
        $theirs = $goal([], $other);
        $archived = $goal(['name' => 'Old', 'archived_at' => $now], $user);
        [$fund, $emergency] = [$goal(['name' => 'Fund'], $user), $goal(['name' => 'Emergency'], $user)];
        $oneOff = SavingsGoal::factory()->create([...$owned, 'target_amount' => 100_000, 'target_date' => '2030-01-01']);
        $sharedGoal = $goal(['space_id' => $shared->id], $user);
        $monthly = ['name' => 'New fund', 'kind' => 'monthly', 'monthly_target_type' => 'amount', 'monthly_target_amount' => 30_000];
        $once = ['name' => 'House', 'kind' => 'one_off', 'target_amount' => 1_000_000];
        $tooMuch = SavingsGoal::MAX_AMOUNT + 1;

        return [
            ['create_savings_goal', $monthly, 'This token is read-only.', 2],
            ['create_savings_goal', [...$monthly, 'auto_tag_account_id' => $rainy->id]],
            ['create_savings_goal', [...$monthly, 'name' => 'Japan trip', 'auto_tag_account_id' => $rainy->id], 'already feeds the running goal'],
            ['create_savings_goal', [...$monthly, 'name' => 'Loud', 'auto_tag_account_id' => strtoupper($spare->id)]],
            ['create_savings_goal', [...$monthly, 'name' => 'Household', 'auto_tag_account_id' => $elsewhere->id, 'space' => $shared->id]],
            ['create_savings_goal', [...$once, 'initial_amount' => 50_000]],
            ['create_savings_goal', ['name' => 'X', 'kind' => 'monthly'], 'monthly target type'],
            ['create_savings_goal', ['name' => 'X', 'kind' => 'monthly', 'monthly_target_type' => 'income_rate', 'monthly_target_rate' => 120], 'monthly target rate'],
            ['create_savings_goal', ['name' => 'X', 'kind' => 'one_off'], 'target amount'],
            ['create_savings_goal', ['name' => 'X', 'kind' => 'both', 'monthly_target_amount' => 'x'], 'selected kind is invalid'],
            ['create_savings_goal', ['name' => 'X', 'kind' => ['monthly']], 'internal server error'],
            ['create_savings_goal', [...$once, 'name' => 'Taken'], 'already exists'],
            ['create_savings_goal', [...$monthly, 'name' => 'Taken', 'space' => $shared->id], 'already exists'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'auto_tag_account_id' => $checking->id], 'savings account'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'auto_tag_account_id' => $elsewhere->id], 'No account with id'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'auto_tag_account_id' => ''], 'auto_tag_account_id is empty'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'auto_tag_account_id' => null], 'auto_tag_account_id is empty'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'auto_tag_account_id' => 'nope'], 'valid UUID'],
            ['create_savings_goal', [...$once, 'name' => 'X', 'auto_tag_account_id' => $spare->id], 'only applies to monthly goals'],
            ['create_savings_goal', [...$once, 'name' => 'X', 'target_date' => ''], 'internal server error'],
            ['create_savings_goal', [...$monthly, 'name' => 'X', 'monthly_target_amount' => 0], 'at least 1, which is'],
            ['create_savings_goal', [...$once, 'name' => 'X', 'target_amount' => $tooMuch], 'at most 100000000000, which is'],
            ['create_savings_goal', [...$once, 'name' => 'X', 'initial_amount' => -1], 'at least 0, which is'],
            ['create_savings_goal', [...$once, 'name' => 'X', 'initial_amount' => $tooMuch], 'at most 100000000000, which is'],
            ['update_savings_goal', ['savings_goal_id' => $emergency->id, 'name' => 'Rainy', 'monthly_target_type' => 'income_rate', 'monthly_target_rate' => 15, 'notify_on_month_end_reminder' => false]],
            ['update_savings_goal', ['savings_goal_id' => $theirs->id, 'name' => 'Mine'], 'No savings goal with id'],
            ['update_savings_goal', ['savings_goal_id' => $archived->id, 'name' => 'Back'], 'archived'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'name' => 'Taken'], 'already exists'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'name' => 'Fund']],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'monthly_target_type' => 'amount', 'monthly_target_amount' => $tooMuch], 'at most 100000000000, which is'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'kind' => 'one_off'], 'kind is fixed once created'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id], 'Nothing to change'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'target_amount' => 500], 'target_amount only applies to one_off goals; this one is monthly.'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'target_date' => null]],
            ['update_savings_goal', ['savings_goal_id' => $oneOff->id, 'monthly_target_type' => 'amount', 'monthly_target_amount' => 500], 'monthly_target_type only applies to monthly goals; this one is one_off.'],
            ['update_savings_goal', ['savings_goal_id' => $oneOff->id, 'target_date' => ''], 'internal server error'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'name' => 'Unsaved', 'monthly_target_type' => ''], 'internal server error'],
            ['update_savings_goal', ['savings_goal_id' => $fund->id, 'name' => 'Unsaved', 'notify_on_month_end_reminder' => ''], 'internal server error'],
            ['update_savings_goal', ['savings_goal_id' => $oneOff->id, 'target_amount' => 200_000, 'target_date' => null]],
            ['update_savings_goal', ['savings_goal_id' => $sharedGoal->id, 'name' => 'Elsewhere'], 'No savings goal with id'],
            ['update_savings_goal', ['savings_goal_id' => $sharedGoal->id, 'space' => $shared->id, 'name' => 'Shared fund']],
        ];
    },
    // Another member's rules and goals in the space they share.
    function (User $user, User $other, Space $shared): array {
        $theirs = ['user_id' => $other->id, 'space_id' => $shared->id];
        $rule = AutomationRule::factory()->create($theirs);
        $category = Category::factory()->create($theirs);
        $label = Label::factory()->create($theirs);
        $goal = SavingsGoal::factory()->create($theirs);
        $account = Account::factory()->create([...$theirs, 'type' => 'savings']);
        $noRule = "No automation rule with id {$rule->id} in space {$shared->id}.";
        $new = ['title' => 'Groceries', 'priority' => 0, 'rules_json' => ['in' => ['grocery', ['var' => 'description']]]];

        return array_map(fn (array $call): array => [$call[0], [...$call[1], 'space' => $shared->id], $call[2]], [
            ['update_automation_rule', ['automation_rule_id' => $rule->id, 'title' => 'Mine'], $noRule],
            ['apply_automation_rule', ['automation_rule_id' => $rule->id], $noRule],
            ['delete_automation_rule', ['automation_rule_id' => $rule->id], $noRule],
            ['create_automation_rule', [...$new, 'action_category_id' => $category->id], "No category with id {$category->id} in space {$shared->id}."],
            ['create_automation_rule', [...$new, 'action_label_ids' => [$label->id]], 'One or more label ids are not labels of yours'],
            ['update_savings_goal', ['savings_goal_id' => $goal->id, 'name' => 'Mine'], "No savings goal with id {$goal->id} in space {$shared->id}."],
            ['create_savings_goal', ['name' => 'Rainy day', 'kind' => 'monthly', 'monthly_target_type' => 'amount', 'monthly_target_amount' => 30_000, 'auto_tag_account_id' => $account->id], "No account with id {$account->id} in space {$shared->id}."],
        ]);
    },
];

$ask = function (string $token, string $tool, array $arguments): array {
    Cache::flush();
    app('auth')->forgetGuards();
    Feature::flushCache();
    $body = json_encode(['jsonrpc' => '2.0', 'id' => 1, 'method' => 'tools/call', 'params' => ['name' => $tool, 'arguments' => $arguments === [] ? new stdClass : $arguments]], JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
    $response = app(Kernel::class)->handle(Request::create('/mcp', 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json, text/event-stream', 'HTTP_AUTHORIZATION' => 'Bearer '.$token,
    ], $body));
    $answer = json_decode((string) $response->getContent(), true, flags: JSON_THROW_ON_ERROR);

    return ['tool' => $tool, 'body' => $body, 'text' => $answer['result']['content'][0]['text'] ?? $answer['error']['message'], 'failed' => $answer['result']['isError'] ?? null];
};

/** Every row a write may touch, as one query of `table` and its JSON `row`. */
$stateQuery = function (array $userIds): string {
    $in = "('".implode("', '", $userIds)."')";
    $accounts = "account_id IN (SELECT id FROM accounts WHERE user_id IN {$in})";
    $where = [
        'accounts' => "user_id IN {$in}", 'categories' => "user_id IN {$in}", 'labels' => "user_id IN {$in}", 'transactions' => "user_id IN {$in}",
        'account_balances' => $accounts, 'loan_details' => $accounts, 'real_estate_details' => $accounts, 'credit_card_details' => $accounts,
        'label_transaction' => "transaction_id IN (SELECT id FROM transactions WHERE user_id IN {$in})",
        'budget_transactions' => "transaction_id IN (SELECT id FROM transactions WHERE user_id IN {$in})",
        'automation_rules' => "user_id IN {$in}", 'budgets' => "user_id IN {$in}", 'savings_goals' => "user_id IN {$in}",
        'automation_rule_labels' => "automation_rule_id IN (SELECT id FROM automation_rules WHERE user_id IN {$in})",
        ...array_fill_keys(['budget_category', 'budget_label', 'budget_periods'], "budget_id IN (SELECT id FROM budgets WHERE user_id IN {$in})"),
        'savings_goal_periods' => "savings_goal_id IN (SELECT id FROM savings_goals WHERE user_id IN {$in})",
        'mcp_tool_calls' => "user_id IN {$in}", 'users' => "id IN {$in}",
    ];
    $queries = [];
    foreach ($where as $table => $condition) {
        $columns = $table === 'users' ? ['id', 'currency_code'] : DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)->orderBy('ordinal_position')->pluck('COLUMN_NAME')
            ->reject(fn (string $column): bool => $table === 'mcp_tool_calls' && $column === 'id')->all();
        $object = implode(', ', array_map(fn (string $column): string => "'{$column}', `{$column}`", $columns));
        $queries[] = "SELECT '{$table}' AS `table`, CAST(JSON_OBJECT({$object}) AS CHAR) AS `row` FROM {$table} WHERE {$condition}";
    }

    return implode(' UNION ALL ', $queries);
};

$worlds = [];
for ($index = 0; $index < 21 + count($scripts); $index++) {
    $plans = $index >= 16 + count($scripts);
    DB::beginTransaction();
    fake()->unique(true);
    $now = CarbonImmutable::parse($pick(['2026-03-31 22:30:00', '2026-06-14 09:00:00', '2026-10-01 05:15:00', '2027-01-02 12:00:00']), 'UTC');
    Carbon::setTestNow($now);
    [$user, $other] = User::factory()->count(2)->create(['currency_code' => $pick(['EUR', 'USD', 'JPY']), 'timezone' => $pick(['UTC', 'Pacific/Auckland', 'America/Los_Angeles']), 'locale' => $pick(['en', 'es'])]);
    $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    $shared = Space::factory()->create(['owner_id' => $other->id, 'personal' => false]);
    $shared->members()->attach($user->id, ['id' => (string) Str::uuid(), 'role' => 'member']);
    $personal = $user->activeSpace();
    // One in four has nothing yet: the first account sets the user's currency.
    $isNew = ! $plans && $index % 4 === 3;
    $script = $index < 16 || $plans ? null : $scripts[$index - 16]($user, $other, $shared, $now);
    foreach ($script !== null ? [] : [...$isNew ? [] : [[$user, $personal], [$user, $shared]], [$other, $shared]] as [$owner, $space]) {
        $seed($owner, $space, $now);
        if ($plans) {
            $seedPlans($owner, $space, $now);
        }
    }
    $banks = Bank::factory()->count(2)->create();
    $tokens = array_map(fn (array $abilities): string => $user->createToken('t', $abilities)->plainTextToken, [['mcp:read', 'mcp:write'], ['*'], ['mcp:read']]);

    $userIds = [$user->id, $other->id];
    $ids = fn (string $table, string $column = 'user_id'): array => DB::table($table)->whereIn($column, $userIds)->pluck('id')->all();
    $accountIds = $ids('accounts');
    $budgetIds = $ids('budgets');
    $goalIds = $ids('savings_goals');
    $transactionIds = $ids('transactions');
    $spaceIds = $ids('spaces', 'owner_id');
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('personal_access_tokens', 'tokenable_id', $userIds), $insert('subscriptions', 'user_id', $userIds),
        $insert('banks', 'id', [...$banks->modelKeys(), ...DB::table('accounts')->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->all()]),
        $insert('banking_connections', 'user_id', $userIds), $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds),
        $insert('credit_card_details', 'account_id', $accountIds), $insert('loan_details', 'account_id', $accountIds), $insert('real_estate_details', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds), $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('budgets', 'id', $budgetIds), $insert('budget_category', 'budget_id', $budgetIds), $insert('budget_label', 'budget_id', $budgetIds), $insert('budget_periods', 'budget_id', $budgetIds),
        $insert('budget_transactions', 'transaction_id', $transactionIds), $insert('savings_goals', 'id', $goalIds), $insert('savings_goal_periods', 'savings_goal_id', $goalIds),
        $insert('automation_rules', 'user_id', $userIds), $insert('automation_rule_labels', 'automation_rule_id', DB::table('automation_rules')->whereIn('user_id', $userIds)->pluck('id')->all()),
    ]));
    preg_match_all('/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/', implode("\n", $sql), $known);
    $known = array_flip($known[0]);
    $settle = fn (string $text): string => preg_replace_callback('/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/', fn (array $id): string => isset($known[$id[0]]) ? $id[0] : 'new', $text);

    $stateSql = $stateQuery($userIds);
    $state = fn (): array => array_map(fn (object $row): string => $row->table.' '.$settle($row->row), DB::select($stateSql));

    $rowsOf = [];
    foreach ([$personal->id, $shared->id] as $spaceId) {
        foreach (['accounts', 'categories', 'labels', 'transactions', 'automation_rules', 'budgets', 'savings_goals'] as $table) {
            $rowsOf[$spaceId][$table] = DB::table($table)->where(['user_id' => $user->id, 'space_id' => $spaceId])->orderBy('id')->get()->all();
        }
    }
    $theirs = fn (string $table): string => (string) DB::table($table)->where(['user_id' => $other->id, 'space_id' => $shared->id])->whereNull('deleted_at')->orderBy('id')->value('id');

    $calls = [];
    for ($call = 0; $call < ($script === null ? 58 : count($script)); $call++) {
        $inShared = $maybe(20);
        $here = $inShared ? $shared->id : $personal->id;
        // A row of the user's own there, mostly; else one gone or elsewhere, another member's, or none.
        $row = function (string $table, ?callable $wanted = null, int $right = 93) use ($rowsOf, $here, $inShared, $theirs, $pick, $maybe, $personal, $shared): mixed {
            $live = array_values(array_filter($rowsOf[$here][$table], fn (object $row): bool => $row->deleted_at === null && ($wanted === null || $wanted($row))));
            if ($live !== [] && $maybe($right)) {
                return $pick($live)->id;
            }
            $elsewhere = array_column($rowsOf[$inShared ? $personal->id : $shared->id][$table], 'id');
            $gone = array_column(array_filter($rowsOf[$here][$table], fn (object $row): bool => $row->deleted_at !== null), 'id');

            return $pick([$theirs($table), $theirs($table), (string) Str::uuid(), 'nope', '', ' ', null, 5, true, ['a'], ...$elsewhere === [] ? [] : [$pick($elsewhere)], ...$gone === [] ? [] : [$pick($gone)]]);
        };
        $labels = fn (): mixed => $maybe(92) ? array_map(fn (): mixed => $row('labels', fn (object $label): bool => $label->archived_at === null || $maybe(12), 97), range(1, mt_rand(1, 3))) : $pick([[], null, $row('labels'), ['k' => $row('labels')], [[]], [''], ['0']]);
        $date = fn (): mixed => $maybe(85) ? $now->subDays(mt_rand(-2, 40))->toDateString()
            : $pick(['2026/3/4', '4 March 2026', 'yesterday', $now->toDateString().' 18:30:00', $now->toDateString().'T23:30:00-05:00', '2026-02-30', '', ' ', 20260304, 1.5, null, true, ['a'], 'nope', '9999-12-31', '0999-12-31', '10000-01-01']);
        $amount = fn (): mixed => $maybe(90) ? $pick([-1, -1, 1]) * mt_rand(1, 90_000) : $pick(['-500', '12', 0, 1.0, 1.5, '', ' ', null, 'x', true, false, ['a']]);
        $text = fn (int $max = 255): mixed => $maybe(85) ? $pick(['Café "Ñ"/1', 'Rent ☕', 'x']).' '.mt_rand(1, 9999) : $pick(['', ' ', null, 5, ['a'], '0', str_repeat('é', $max), str_repeat('é', $max + 1), false]);
        $code = fn (): mixed => $pick(['EUR', 'USD', 'JPY', 'EUR', 'USD', 'BTC', 'COP', 'eur', 'XXX', '', null, 5]);
        $flag = fn (): mixed => $maybe(85) ? $maybe(70) : $pick(['1', 'true', 'yes', 0, 1, null, '', 'x', []]);
        /** Each field is there with its own chance, in percent. */
        $some = function (array $fields) use ($maybe): array {
            $sent = [];
            foreach ($fields as $field => [$percent, $value]) {
                if ($maybe($percent)) {
                    $sent[$field] = $value();
                }
            }

            return $sent;
        };
        $details = function (?string $type) use ($some, $pick, $maybe, $now, $row): array {
            $past = fn (): mixed => $maybe(90) ? $now->subMonths(mt_rand(0, 40))->subDays(mt_rand(0, 20))->toDateString() : $pick(['1899-12-31', $now->addDays(5)->toDateString(), 'nope', '2026-02-30', null, 5, $now->subMonth()->toDateString().' 18:30:00']);
            $number = fn (float $max, bool $whole): Closure => fn (): mixed => $maybe(90) ? ($whole ? mt_rand(1, (int) $max) : mt_rand(0, (int) ($max * 100)) / 100) : $pick([-1, null, 'x', '12', $max * 3, [], true, 1.5]);
            $estate = $some(['property_type' => [80, fn (): mixed => $pick([...array_column(PropertyType::cases(), 'value'), 'castle'])], 'address' => [40, fn (): mixed => $pick(['Calle Mayor 3', '', null, 5])], 'purchase_price' => [70, $number(90_000_000, true)], 'purchase_date' => [70, $past],
                'area_value' => [30, $number(900, false)], 'area_unit' => [30, fn (): mixed => $pick(['sqm', 'acres', 'miles'])], 'revaluation_percentage' => [30, $number(20, false)], 'notes' => [20, fn (): mixed => $pick(['Sea views', null])], 'linked_loan_account_id' => [20, fn (): mixed => $row('accounts', fn (object $account): bool => $account->type === 'loan')]]);
            $loan = $some(['annual_interest_rate' => [80, $number(20, false)], 'loan_term_months' => [80, $number(480, true)], 'original_amount' => [80, $number(90_000_000, true)], 'loan_start_date' => [60, $past]]);
            $closing = $now->subDays(mt_rand(0, 40));
            $card = $maybe(60) ? ['statement_closing_date' => $closing->toDateString(), 'payment_due_date' => $closing->addDays($pick([0, 3, 7, 12, 44, 60, -2]))->toDateString()] : $pick([[], [], ['statement_closing_date' => null, 'payment_due_date' => null], ['payment_due_date' => $closing->toDateString()], ['statement_closing_date' => '2026-3-4', 'payment_due_date' => 'x']]);
            $card += $some(['statement_frequency' => [40, fn (): mixed => $pick(['monthly', 'weekly', null, 'daily'])], 'credit_limit' => [50, $number(900_000, true)]]);

            return match ($type) {
                'real_estate' => $estate,
                'loan' => $loan,
                'credit_card' => $card,
                default => $maybe(10) ? [...$estate, ...$loan, ...$card] : [],
            };
        };
        $anyType = fn (): mixed => $maybe(94) ? $pick(array_column(AccountType::cases(), 'value')) : $pick(['crypto', '', null, 5, ['loan']]);

        $tool = $pick(['create_account', 'create_account', 'update_account', 'update_account', 'update_account', 'create_transaction', 'create_transaction', 'update_transaction', 'update_transaction', 'update_transaction', 'delete_transaction', 'split_transaction', 'split_transaction',
            'merge_transaction_splits', 'categorize_transaction', 'categorize_transaction', 'label_transaction', 'label_transaction', 'create_balance', 'create_balance', 'create_category', 'create_category', 'update_category', 'update_category', 'delete_category', 'create_label', 'update_label', 'update_label', 'delete_label']);
        if ($plans) {
            $tool = $pick(['create_automation_rule', 'create_automation_rule', 'update_automation_rule', 'update_automation_rule', 'apply_automation_rule', 'apply_automation_rule', 'delete_automation_rule',
                'create_budget', 'create_budget', 'create_budget', 'update_budget', 'update_budget', 'delete_budget', 'delete_budget', 'create_savings_goal', 'create_savings_goal', 'create_savings_goal', 'update_savings_goal', 'update_savings_goal', 'update_savings_goal']);
        }
        if ($isNew && $call < 8) {
            $tool = 'create_account';
        }
        $categoryFields = ['name' => [85, fn (): mixed => $maybe(25) && $rowsOf[$here]['categories'] !== [] ? $pick($rowsOf[$here]['categories'])->name : $text()], 'icon' => [85, $text], 'color' => [85, fn (): mixed => $maybe(94) ? $pick(PALETTE) : $pick(['mauve', '', null])],
            'type' => [85, fn (): mixed => $maybe(94) ? $pick(array_column(CategoryType::cases(), 'value')) : $pick(['x', '', null, 5])], 'cashflow_direction' => [30, fn (): mixed => $pick(['hidden', 'inflow', 'outflow', '', 'x', null])], 'parent_id' => [40, fn (): mixed => $maybe(85) ? $row('categories') : null]];
        $labelFields = ['name' => [70, fn (): mixed => $maybe(25) && $rowsOf[$here]['labels'] !== [] ? $pick($rowsOf[$here]['labels'])->name : $text()], 'color' => [70, fn (): mixed => $maybe(94) ? $pick(PALETTE) : $pick(['mauve', '', null])]];
        $manual = fn (object $transaction): bool => $transaction->source === 'manually_created' && $transaction->split_parent_id === null;
        $transactionFields = ['description' => [40, fn (): mixed => $text(1000)], 'amount' => [40, $amount], 'transaction_date' => [40, $date], 'currency_code' => [15, $code], 'category_id' => [30, fn (): mixed => $maybe(80) ? $row('categories') : null], 'creditor_name' => [20, $text], 'debtor_name' => [15, $text], 'notes' => [30, $text], 'update_balance' => [60, $flag]];
        $conditions = function () use ($pick, $maybe): mixed {
            $one = fn (): array => $pick([['in' => [$pick(['spent', 'casa', 'hucha', 'café', 'x']), ['var' => $pick(['description', 'creditor_name', 'account_name'])]]], ['<' => [['var' => 'amount'], $pick([0, -100, 12.5, 3.0])]], ['!=' => [['var' => 'creditor_name'], null]], ['==' => [['var' => 'category'], 'x']]]);
            $sent = $pick([$one(), $one(), ['and' => [$one(), $one()]], ['or' => [$one(), ['!' => $one()]]], ['or' => [$one()], 'and' => [$one()]]]);

            return $maybe(85) ? ($maybe(80) ? $sent : json_encode($sent)) : $pick([null, '', 'x', '[]', [], [$sent], ['regex' => ['x']], ['in' => ['x', ['var' => 'payee']]], 5, '5', ['0' => $sent], new stdClass]);
        };
        $whole = fn (int $max): Closure => fn (): mixed => $maybe(88) ? mt_rand(0, $max) : $pick([-1, '7', '', ' ', null, 1.5, 5.0, 'x', true, ['a'], 3_000_000_000, 100_000_000_001]);
        $goalName = fn (): mixed => $maybe(8) ? $pick($rowsOf[$here]['labels'])->name : $text();
        $ruleFields = ['title' => [90, $text], 'priority' => [90, $whole(9)], 'rules_json' => [96, $conditions], 'action_category_id' => [60, fn (): mixed => $maybe(85) ? $row('categories') : null], 'action_label_ids' => [50, $labels], 'action_note' => [30, $text]];
        $ahead = fn (): mixed => $maybe(80) ? $now->addDays(mt_rand(1, 900))->toDateString() : $pick([$now->toDateString(), '1899-12-31', '2100-01-02', '2030-1-1', 'tomorrow', '2030-02-30', '', null, 5, ['a']]);
        $onceFields = ['target_amount' => [85, $whole(900_000)], 'initial_amount' => [40, $whole(9_000)], 'target_date' => [50, $ahead]];
        $monthlyFields = ['monthly_target_type' => [92, fn (): mixed => $maybe(94) ? $pick(['amount', 'income_rate']) : $pick(['x', '', null])], 'monthly_target_amount' => [70, $whole(90_000)], 'monthly_target_rate' => [70, fn (): mixed => $maybe(88) ? mt_rand(1, 10_000) / 100 : $pick([0, 100.01, 12.345, '15', '15.50', '1e1', '', null, 'x', true])], 'notify_on_month_end_reminder' => [40, $flag]];
        $half = fn (array $fields): array => array_map(fn (array $field): array => [$field[0] / 2, $field[1]], $fields);
        $arguments = match ($tool) {
            'create_automation_rule' => $some($ruleFields),
            'update_automation_rule' => ['automation_rule_id' => $row('automation_rules'), ...$some($half($ruleFields))],
            'delete_automation_rule' => ['automation_rule_id' => $row('automation_rules')],
            'apply_automation_rule' => ['automation_rule_id' => $row('automation_rules'), ...$some(['dry_run' => [65, fn (): mixed => $maybe(80) ? false : $flag()], 'only_uncategorized' => [50, $flag]])],
            'create_budget' => (function () use ($some, $text, $whole, $pick, $maybe, $row, $labels, $flag): array {
                $type = $maybe(95) ? $pick(['monthly', 'weekly', 'biweekly', 'yearly', 'quarterly']) : $pick(['x', '', null, 5, ['monthly']]);

                return ['name' => $text(), 'allocated_amount' => $whole(90_000)(), 'period_type' => $type, 'rollover_type' => $maybe(95) ? $pick(['carry_over', 'reset']) : $pick(['x', '', null]),
                    ...$some(['period_start_day' => [60, $whole($type === 'weekly' || $type === 'biweekly' ? 6 : 31)], 'category_ids' => [70, fn (): mixed => $maybe(90) ? [$row('categories', null, 97), $row('categories', null, 97)] : $pick([[], null, '', $row('categories')])], 'label_ids' => [40, $labels], 'is_catch_all' => [15, $flag], 'expense_type' => [5, fn (): string => 'fixed']])];
            })(),
            'update_budget' => ['budget_id' => $row('budgets'), ...$some(['name' => [50, $text], 'allocated_amount' => [60, $whole(90_000)], 'period_type' => [5, fn (): string => 'weekly']])],
            'delete_budget' => ['budget_id' => $row('budgets')],
            'create_savings_goal' => (function () use ($some, $goalName, $onceFields, $monthlyFields, $pick, $maybe, $row): array {
                $kind = $maybe(95) ? $pick(['one_off', 'monthly', 'monthly']) : $pick(['x', '', null, 5, ['monthly']]);
                $fields = ['one_off' => $onceFields, 'monthly' => [...$monthlyFields, 'auto_tag_account_id' => [35, fn (): mixed => $row('accounts', fn (object $account): bool => $account->type === 'savings' || $maybe(8))]]];
                $asked = $fields[is_string($kind) ? $kind : ''] ?? [...$onceFields, ...$monthlyFields];

                return ['name' => $goalName(), 'kind' => $kind, ...$some($asked), ...$maybe(6) ? $some([...$fields['monthly'], ...$onceFields]) : []];
            })(),
            'update_savings_goal' => (function () use ($some, $half, $goalName, $onceFields, $monthlyFields, $maybe, $row, $rowsOf, $here): array {
                $id = $row('savings_goals');
                $isMonthly = collect($rowsOf[$here]['savings_goals'])->firstWhere('id', $id)?->kind === 'monthly';

                return ['savings_goal_id' => $id, ...$some(['name' => [40, $goalName], 'kind' => [4, fn (): string => 'monthly'], ...$half($maybe(94) === $isMonthly ? $monthlyFields : $onceFields)])];
            })(),
            'create_account' => (function () use ($anyType, $details, $some, $text, $code, $amount, $row, $pick, $maybe, $banks): array {
                $type = $anyType();

                return ['name' => $text(), 'type' => $type, 'currency_code' => $maybe(70) ? $pick(['EUR', 'USD']) : $code(), ...$details(is_string($type) ? $type : null),
                    ...$some(['bank_id' => [30, fn (): mixed => $pick([$banks[0]->id, $banks[1]->id, 'nope', '', null, (string) Str::uuid()])], 'balance' => [$type === 'credit_card' ? 8 : 60, fn (): mixed => $maybe(92) ? mt_rand(-9000, 900_000) : $amount()],
                        'linked_real_estate_account_id' => [$type === 'loan' ? 40 : 3, fn (): mixed => $row('accounts', fn (object $account): bool => $account->type === 'real_estate')], 'is_connected' => [2, fn (): bool => true], 'external_account_id' => [2, fn (): string => 'x']])];
            })(),
            'update_account' => (function () use ($anyType, $details, $some, $text, $code, $row, $rowsOf, $here, $pick, $maybe, $banks): array {
                $id = $row('accounts', fn (object $account): bool => $account->banking_connection_id === null || $maybe(50));
                $type = collect($rowsOf[$here]['accounts'])->firstWhere('id', $id)?->type;
                if ($maybe(8)) {
                    return ['account_id' => $id, $pick(['name', 'bank_id', 'currency_code', 'type', 'ownership_percentage', 'ownership_applies_to_balance', 'property_type', 'address', 'purchase_price', 'credit_limit', 'loan_start_date']) => ''];
                }

                return ['account_id' => $id, ...$details($type), ...$some(['name' => [35, $text], 'type' => [12, $anyType], 'currency_code' => [15, $code], 'bank_id' => [15, fn (): mixed => $pick([$banks[0]->id, 'nope', null])],
                    'ownership_percentage' => [25, fn (): mixed => $pick([1, 50, 100, 33, 0, 101, '40', null, 1.5])], 'ownership_applies_to_balance' => [15, fn (): mixed => $pick([true, false, '1', 0, 'x', null])]])];
            })(),
            'create_transaction' => ['account_id' => $row('accounts'), 'description' => $text(1000), 'amount' => $amount(), 'transaction_date' => $date(), ...$some(['currency_code' => [30, $code], 'category_id' => [50, fn (): mixed => $row('categories')], 'creditor_name' => [30, $text], 'debtor_name' => [30, $text], 'notes' => [30, $text], 'label_ids' => [40, $labels], 'update_balance' => [70, $flag]])],
            'update_transaction' => ['transaction_id' => $row('transactions', $maybe(80) ? $manual : null), ...$some([...$transactionFields, 'account_id' => [25, fn (): mixed => $row('accounts')]])],
            'delete_transaction' => ['transaction_id' => $row('transactions'), ...$some(['update_balance' => [70, $flag]])],
            'split_transaction' => (function () use ($row, $rowsOf, $here, $labels, $some, $pick, $maybe): array {
                $id = $row('transactions', fn (object $transaction): bool => $transaction->split_parent_id === null || $maybe(15));
                $total = collect($rowsOf[$here]['transactions'])->firstWhere('id', $id)?->amount ?? -900;
                $count = $pick([2, 2, 3, 4]);
                $parts = [];
                foreach (range(1, $count) as $part) {
                    $share = $part === $count ? $total - intdiv($total, $count) * ($count - 1) : intdiv($total, $count);
                    $parts[] = ['amount' => $maybe(96) ? $share : $pick([0, -$share, '5', null, 'x', 1.5]), ...$some(['category_id' => [60, fn (): mixed => $row('categories', null, 97)], 'label_ids' => [40, fn (): mixed => array_values(array_filter(array_unique((array) $labels(), SORT_REGULAR), fn (mixed $id): bool => ! is_array($id)))]])];
                }

                return ['transaction_id' => $id, 'splits' => $maybe(93) ? $parts : $pick([[], null, 'x', array_slice($parts, 0, 1), array_fill(0, 21, ['amount' => 1]), ['a' => $parts[0], 'b' => $parts[1]], [5, 6], [['category_id' => '0', 'amount' => $total - 10 * ($total <=> 0)], ['amount' => 10 * ($total <=> 0)]]])];
            })(),
            'merge_transaction_splits' => ['transaction_id' => $row('transactions', $maybe(75) ? fn (object $transaction): bool => $transaction->split_parent_id !== null : null)],
            'categorize_transaction' => ['transaction_id' => $row('transactions'), ...$some(['category_id' => [95, fn (): mixed => $maybe(75) ? $row('categories') : null]])],
            'label_transaction' => ['transaction_id' => $row('transactions'), ...$some(['add_label_ids' => [75, $labels], 'remove_label_ids' => [50, $labels]])],
            'create_balance' => ['account_id' => $row('accounts', fn (object $account): bool => ($account->banking_connection_id === null && $account->type !== 'credit_card') || $maybe(12)), 'balance' => $amount(), ...$some(['balance_date' => [75, $date], 'invested_amount' => [40, $amount]])],
            'create_category' => $maybe(80) ? [...array_map(fn (array $field): mixed => $field[1](), array_slice($categoryFields, 0, 4)), ...$some(array_slice($categoryFields, 4))] : $some($categoryFields),
            'update_category' => ['category_id' => $row('categories'), ...$some(array_map(fn (array $field): array => [$field[0] / 2, $field[1]], $categoryFields))],
            'delete_category' => ['category_id' => $row('categories'), ...$some(['strategy' => [70, fn (): mixed => $pick(['reparent', 'promote', 'promote', 'cascade', 'cascade', 'x', '', null])]])],
            'create_label' => $maybe(85) ? array_map(fn (array $field): mixed => $field[1](), $labelFields) : $some($labelFields),
            'update_label' => ['label_id' => $row('labels'), ...$some([...$labelFields, 'archived' => [45, $flag]])],
            'delete_label' => ['label_id' => $row('labels')],
        };
        if ($inShared) {
            $arguments['space'] = $shared->id;
        } elseif ($maybe(6)) {
            $arguments['space'] = $pick([$personal->id, $other->activeSpace()->id, 'nope', '', null, ['a']]);
        }
        if ($maybe(3)) {
            unset($arguments[$pick(array_keys($arguments) ?: ['none'])]);
        }

        $token = $tokens[$maybe(95) ? $pick([0, 0, 1]) : 2];
        if ($script !== null) {
            [$tool, $arguments] = $script[$call];
            $token = $tokens[$script[$call][3] ?? 0];
        }

        // A minute apart, so a row written again shows in its `updated_at`.
        $at = $now->addMinutes($call + 1);
        Carbon::setTestNow($at);
        $before = $state();
        $asked = $ask($token, $tool, $arguments);
        $refusal = $script[$call][2] ?? null;
        if ($script !== null && ($asked['failed'] !== ($refusal !== null) || ! str_contains($asked['text'], (string) $refusal))) {
            throw new RuntimeException("Script {$index}, call {$call} ({$tool}) answered: {$asked['text']}");
        }
        $after = $state();
        $wrote = array_values(array_diff($after, $before));
        sort($wrote);
        $dropped = array_values(array_diff($before, $after));
        sort($dropped);
        $calls[] = ['at' => $at->toIso8601ZuluString(), 'token' => $token, ...$asked, 'text' => $settle($asked['text']), 'wrote' => $wrote, 'dropped' => $dropped, 'rows' => count($after)];
    }
    $worlds[] = ['sql' => $sql, 'state' => $stateSql, 'calls' => $calls];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
