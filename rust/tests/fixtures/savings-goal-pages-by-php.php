<?php

/*
 * What a savings goal's page carries, for `savings_goal_pages_parity.rs`: random users with one-off,
 * monthly and archived goals fed by whole transactions, transfers into savings and parts of splits,
 * some with a part deleted, moved to another category or left out of the goal.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/savings-goal-pages-by-php.php \
 *         > rust/tests/fixtures/savings-goal-pages-by-php.json
 */

use App\Models\Account;
use App\Models\Bank;
use App\Models\Category;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;
use App\Services\TransactionSplitter;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => false]);

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

$worlds = [];
for ($index = 0; $index < 40; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $today = Carbon::parse('2026-06-01')->addDays(mt_rand(0, 300));
    Carbon::setTestNow($today->copy()->subMonths(5));

    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR', 'timezone' => 'UTC'])->fresh();
    $spaceId = $user->current_space_id;
    $accounts = collect(['checking', 'checking', 'savings'])->map(fn (string $type): Account => Account::factory()->create([
        'user_id' => $user->id, 'type' => $type, 'currency_code' => 'EUR', 'ownership_percentage' => $pick([100, 100, 50]),
        'bank_id' => $maybe(70) ? Bank::factory()->create(['user_id' => null])->id : null,
    ]));
    $categoryIds = Category::factory()->count(3)->create(['user_id' => $user->id])->pluck('id')->all();
    $goals = collect(range(1, 6))->map(function () use ($user, $pick, $maybe): SavingsGoal {
        $factory = SavingsGoal::factory();
        $factory = match ($pick(['once', 'once', 'once', 'monthly', 'rate'])) {
            'monthly' => $factory->monthly(mt_rand(5_000, 90_000)),
            'rate' => $factory->incomeRate(mt_rand(5, 40)),
            default => $factory->state(['target_amount' => mt_rand(100_000, 900_000), 'initial_amount' => $maybe(40) ? mt_rand(1, 50_000) : 0]),
        };

        return $factory->create(['user_id' => $user->id]);
    });

    foreach (range(1, mt_rand(12, 25)) as $number) {
        $amount = $pick([-1, -1, -1, 1]) * mt_rand(300, 90_000);
        $transaction = Transaction::factory()->create([
            'user_id' => $user->id, 'account_id' => $accounts->random()->id, 'currency_code' => 'EUR', 'amount' => $amount,
            'category_id' => $maybe(70) ? $pick($categoryIds) : null, 'transaction_date' => $today->copy()->subDays(mt_rand(0, 150))->toDateString(),
        ]);
        $rows = collect([$transaction]);
        if ($maybe(50)) {
            $left = $amount;
            $parts = [];
            for ($part = mt_rand(1, 3); $part > 0; $part--) {
                $parts[] = ['amount' => $cents = intdiv($left, mt_rand(2, 4)), 'category_id' => $maybe(60) ? $pick($categoryIds) : null];
                $left -= $cents;
            }
            $rows = app(TransactionSplitter::class)->split($transaction, [...$parts, ['amount' => $left, 'category_id' => null]]);
            if ($maybe(15)) {
                Transaction::query()->findOrFail($rows->first()->id)->delete();
            }
        }
        foreach ($rows as $row) {
            if ($maybe(75)) {
                Transaction::withTrashed()->findOrFail($row->id)->labels()->attach($goals->random()->label_id);
            }
        }
    }

    Carbon::setTestNow($today->copy()->setTime(12, 0));
    foreach ($goals as $goal) {
        if ($maybe(20)) {
            $goal->update(['archived_at' => now(), 'archived_saved_amount' => mt_rand(0, 90_000)]);
            $goal->label->delete();
        }
    }

    $owned = fn (string $table): array => DB::table($table)->where('user_id', $user->id)->pluck('id')->all();
    [$accountIds, $transactionIds, $goalIds] = [$owned('accounts'), $owned('transactions'), $owned('savings_goals')];
    $spaceIds = DB::table('spaces')->where('owner_id', $user->id)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', [$user->id]), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('accounts', 'id', $accountIds), $insert('categories', 'user_id', [$user->id]), $insert('labels', 'user_id', [$user->id]),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('savings_goals', 'id', $goalIds), $insert('savings_goal_periods', 'savings_goal_id', $goalIds),
    ]));

    $pages = [];
    foreach ($goals as $goal) {
        Cache::flush();
        app('auth')->forgetGuards();
        $props = $client->actingAs($user->fresh())->flushHeaders()
            ->withHeaders(['X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia\Inertia::getVersion()])
            ->get('/savings-goals/'.$goal->id)->assertOk()->json('props');
        $pages[] = ['goal' => $goal->id, 'props' => array_intersect_key($props, array_flip(['savingsGoal', 'transactions', 'stats', 'monthly']))];
    }

    $worlds[] = ['user' => $user->id, 'at' => $today->toDateString().'T12:00:00Z', 'sql' => $sql, 'pages' => $pages];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
