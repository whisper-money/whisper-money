<?php

/*
 * What `savings-goals:generate-periods` tells users about their monthly goals, as PHP runs it over
 * random users, for `savings_goal_notifications.rs`. Each scenario is a month end: one or two
 * users (a tricky name, a language, a timezone, invalid ones included, a suppressed address, some
 * deleted) with one to three goals each (a fixed target, 0 included, or a share of an income that
 * may not be there yet; the reminder on or off; created months before or in the month's last days;
 * archived, deleted, or one-off) and savings tagged into this month and the last. The command then
 * runs at random instants from a week before the month's end to a few days into the next one; in
 * between, users save more, switch the reminder, archive a goal, change their timezone or leave,
 * and a queued reminder's delivery now and then gives up for good. Every step records the reminder
 * emails it queued (recipient, subject, HTML, text and what they carry), the bell rows, the goals'
 * periods and the command's output, and the tables something other than the steps themselves
 * wrote to since the last one, each as its rows were before the step (`null` for one left empty);
 * the others are left as Rust's own previous step left them, so its state is checked as it builds
 * up. The first step records every table. The bell rows and the periods are recorded after a step
 * when they changed, `null` when they are those of the step before.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/savings-goal-notices-by-php.php > rust/tests/fixtures/savings-goal-notices-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Mail\MonthlySavingsGoalReminderEmail;
use App\Models\Account;
use App\Models\Category;
use App\Models\SavingsGoal;
use App\Models\SavingsGoalPeriod;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Services\SavingsGoals\SavingsGoalPeriodService;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
Http::fake(['*' => Http::response([], 404)]);
mt_srand(20261221);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

/** The tables the command reads and writes, dumped whole before every step: each scenario starts empty and rolls back. */
$tables = ['users', 'user_settings', 'suppressed_email_addresses', 'spaces', 'space_user', 'accounts', 'categories',
    'transactions', 'labels', 'label_transaction', 'savings_goals', 'savings_goal_periods', 'notifications'];

$snapshot = function () use ($tables): array {
    $pdo = DB::getPdo();
    $sql = [];
    foreach ($tables as $table) {
        $rows = DB::table($table)->get();
        if ($rows->isEmpty()) {
            $sql[$table] = null;

            continue;
        }
        $generated = DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)
            ->where('extra', 'like', '%GENERATED%')->pluck('COLUMN_NAME')->all();
        $columns = array_values(array_diff(array_keys((array) $rows->first()), $generated));
        $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
            fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
            $columns,
        )).')');
        $sql[$table] = 'INSERT INTO `'.$table.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
    }

    return $sql;
};

/** The tables of `$before` that differ from `$after`: all of them when there is no `$after`. */
$changed = fn (array $before, ?array $after): array => $after === null
    ? $before
    : array_filter($before, fn (?string $rows, string $table): bool => $rows !== $after[$table], ARRAY_FILTER_USE_BOTH);

/** The bell rows, without their own id and stamps. */
$bell = fn (): array => DB::table('notifications')->orderBy('notifiable_id')->orderBy('data')->get()
    ->map(fn (object $row): array => ['type' => $row->type, 'notifiable_id' => $row->notifiable_id, 'data' => json_decode($row->data, true)])
    ->all();

$periods = fn (): array => SavingsGoalPeriod::query()->orderBy('savings_goal_id')->orderBy('month')->get()
    ->map(fn (SavingsGoalPeriod $period): array => [
        'savings_goal_id' => $period->savings_goal_id,
        'month' => $period->month->toDateString(),
        'resolved_target_amount' => $period->resolved_target_amount,
        'income_base' => $period->income_base,
        'closed_at' => $period->closed_at?->format('Y-m-d H:i:s'),
        'closed_notified_at' => $period->closed_notified_at?->format('Y-m-d H:i:s'),
        'reminder_notified_at' => $period->reminder_notified_at?->format('Y-m-d H:i:s'),
    ])->all();

/** Periods by goal and month: Rust opens its own, under ids of its own. */
$periodKeys = fn (array $ids): array => SavingsGoalPeriod::query()->whereKey($ids)->get()
    ->map(fn (SavingsGoalPeriod $period): string => $period->savings_goal_id.' '.$period->month->toDateString())
    ->sort()->values()->all();

$markdown = app(Markdown::class);
$mails = function () use ($markdown, $periodKeys): array {
    $sent = [];
    foreach (Mail::queued(MonthlySavingsGoalReminderEmail::class) as $mail) {
        $sent[] = $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown, $periodKeys): array {
            $envelope = $mail->envelope();
            $content = $mail->content();

            return [
                'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
                'from' => [$envelope->from->address, $envelope->from->name],
                'subject' => $envelope->subject,
                'html' => (string) $mail->render(),
                'text' => (string) $markdown->renderText($content->markdown, $mail->buildViewData()),
                'goals' => $mail->goals,
                'days_left' => $mail->daysLeft,
                'claimed' => $periodKeys($mail->periodIds),
            ];
        });
    }

    return $sent;
};

$seedUser = function (Carbon $month) use ($pick, $maybe): User {
    $names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b', 'Émile :name'];
    $createdAt = $month->copy()->subMonths(mt_rand(1, 5))->addDays(mt_rand(0, 27));
    $user = User::factory()->create([
        'name' => $pick($names),
        'email' => 'saver'.mt_rand(1000, 99999).'@example.test',
        'locale' => $pick(['en', 'es', 'fr', null]),
        'timezone' => $pick([null, 'UTC', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland', 'Asia/Kolkata', 'Not/AZone']),
        'currency_code' => $pick(['EUR', 'USD']),
        'created_at' => $createdAt,
        'updated_at' => $createdAt,
        'onboarded_at' => $createdAt,
    ]);
    if ($maybe(8)) {
        SuppressedEmailAddress::factory()->create(['email' => $user->email]);
    }

    return $user;
};

/** A month's income, so a share-of-income target has something to stand on. */
$earn = function (User $user, Carbon $month) use ($maybe): void {
    $account = Account::factory()->for($user)->create(['currency_code' => $user->currency_code, 'type' => AccountType::Checking]);
    $salary = Category::factory()->for($user)->create(['type' => CategoryType::Income]);
    foreach (range(1, 4) as $back) {
        if ($maybe(70)) {
            Transaction::factory()->for($user)->create([
                'account_id' => $account->id, 'category_id' => $salary->id, 'currency_code' => $user->currency_code,
                'description' => 'Salary', 'notes' => null, 'amount' => mt_rand(50000, 400000),
                'transaction_date' => $month->copy()->subMonthsNoOverflow($back - 1)->startOfMonth()->addDays(mt_rand(0, 20))->toDateString(),
            ]);
        }
    }
};

/** Money set aside for the goal, tagged with its label, in this month or the last. */
$save = function (SavingsGoal $goal, Carbon $month) use ($maybe): void {
    if ($goal->label_id === null) {
        return;
    }
    $user = $goal->user()->withTrashed()->first();
    $account = Account::query()->where('user_id', $user->id)->where('type', AccountType::Savings)->first()
        ?? Account::factory()->for($user)->create(['currency_code' => $user->currency_code, 'type' => AccountType::Savings]);
    $day = $maybe(70) ? $month->copy()->addDays(mt_rand(0, $month->daysInMonth - 1)) : $month->copy()->subMonthNoOverflow()->addDays(mt_rand(0, 27));
    Transaction::factory()->for($user)->create([
        'account_id' => $account->id, 'currency_code' => $user->currency_code, 'category_id' => null,
        'description' => 'Saving', 'notes' => null,
        'amount' => $maybe(85) ? mt_rand(1000, 40000) : -mt_rand(1000, 10000),
        'transaction_date' => $day->toDateString(),
    ])->labels()->attach($goal->label_id);
};

$seedGoal = function (User $user, Carbon $month) use ($pick, $maybe, $save): SavingsGoal {
    $createdAt = match ($pick(['before', 'before', 'before', 'late', 'this month'])) {
        'late' => $month->copy()->endOfMonth()->subDays(mt_rand(0, 6))->startOfDay()->addMinutes(mt_rand(0, 1439)),
        'this month' => $month->copy()->addDays(mt_rand(0, 20))->addMinutes(mt_rand(0, 1439)),
        default => $month->copy()->subMonths(mt_rand(1, 4))->addDays(mt_rand(0, 27)),
    };
    Carbon::setTestNow($createdAt);
    $factory = SavingsGoal::factory()->for($user);
    $factory = match ($pick(['amount', 'amount', 'amount', 'zero', 'income', 'income', 'one-off'])) {
        'zero' => $factory->monthly(0),
        'income' => $factory->incomeRate((float) $pick([5, 12.5, 20, 33.3, 50])),
        'one-off' => $factory,
        default => $factory->monthly(mt_rand(5, 600) * 100),
    };
    $goal = $factory->create([
        'name' => $pick(['Emergency fund', 'Japan <trip>', 'Coche & casa', 'Ñandú', 'Fund *1*']).' '.mt_rand(1, 99),
        'notify_on_month_end_reminder' => $maybe(80),
        'created_at' => $createdAt,
        'updated_at' => $createdAt,
    ]);
    if ($goal->kind->value === 'monthly' && $maybe(80)) {
        app(SavingsGoalPeriodService::class)->advance($goal->load('user'));
    }
    foreach (range(1, mt_rand(0, 4)) as $ignored) {
        $save($goal, $month);
    }
    if ($maybe(8)) {
        $goal->forceFill(['archived_at' => $maybe(50) ? $month->copy()->addDays(mt_rand(0, 25)) : $createdAt->copy()->addDay(), 'archived_saved_amount' => 0])->save();
    }
    if ($maybe(4)) {
        $goal->delete();
    }

    return $goal;
};

/** Something a user does between two runs. */
$changeSomething = function (array $users, array $goals, Carbon $month) use ($pick, $maybe, $save): void {
    $goal = $pick($goals);
    $user = $pick($users);
    switch ($pick(['save', 'save', 'reminder', 'archive', 'timezone', 'leave', 'come back'])) {
        case 'save':
            $save($goal, $month);
            break;
        case 'reminder':
            $goal->forceFill(['notify_on_month_end_reminder' => ! $goal->notify_on_month_end_reminder])->save();
            break;
        case 'archive':
            $goal->forceFill(['archived_at' => now(), 'archived_saved_amount' => 0])->save();
            break;
        case 'timezone':
            $user->forceFill(['timezone' => $pick([null, 'UTC', 'Europe/Madrid', 'America/Los_Angeles', 'Pacific/Auckland'])])->saveQuietly();
            break;
        case 'leave':
            $user->forceFill(['deleted_at' => now()])->saveQuietly();
            break;
        case 'come back':
            $user->forceFill(['deleted_at' => null])->saveQuietly();
            break;
    }
};

$scenarios = [];
foreach (range(1, 200) as $index) {
    DB::beginTransaction();
    // Each scenario starts from empty tables, so names only need to be unique within it.
    fake()->unique(true);
    $month = Carbon::create(2026, mt_rand(1, 12), 1, 0, 0, 0, 'UTC');
    Carbon::setTestNow($month->copy()->subMonths(6));
    $users = [];
    $goals = [];
    foreach (range(1, mt_rand(1, 2)) as $ignored) {
        $user = $seedUser($month);
        if ($maybe(60)) {
            $earn($user, $month);
        }
        foreach (range(1, mt_rand(1, 3)) as $ignored2) {
            $goals[] = $seedGoal($user, $month);
        }
        if ($maybe(5)) {
            $user->forceFill(['deleted_at' => $month->copy()->addDays(10)])->saveQuietly();
        }
        $users[] = $user;
    }

    // Runs from a week before the month's end to a few days into the next, some at the edge of
    // the reminder's morning hour on a user's clock.
    $end = $month->copy()->endOfMonth()->startOfDay();
    $instants = collect(range(1, mt_rand(4, 8)))
        ->map(fn (): Carbon => $end->copy()->subDays($maybe(70) ? mt_rand(0, 5) : mt_rand(-3, 7))->addSeconds(mt_rand(0, 86399)))
        ->sortBy(fn (Carbon $instant): int => $instant->getTimestamp())
        ->values();

    $steps = [];
    $after = null;
    foreach ($instants as $instant) {
        Carbon::setTestNow($instant);
        if ($maybe(30)) {
            $changeSomething($users, $goals, $month);
        }
        Mail::fake();
        $before = $snapshot();
        Artisan::call('savings-goals:generate-periods');
        $queued = Mail::queued(MonthlySavingsGoalReminderEmail::class);
        $steps[] = ['kind' => 'command', 'now' => now()->toIso8601String(), 'sql' => (object) $changed($before, $after), 'mails' => $mails(),
            'bell' => $bell(), 'periods' => $periods(), 'output' => Artisan::output()];
        $after = $snapshot();

        // What SendQueuedMailable does once its retries run out.
        foreach ($queued as $mail) {
            if ($maybe(20)) {
                $givenUp = $periodKeys($mail->periodIds);
                $mail->failed(new RuntimeException('smtp down'));
                $steps[] = ['kind' => 'give up', 'now' => now()->toIso8601String(), 'sql' => (object) [], 'given_up' => $givenUp,
                    'mails' => [], 'bell' => $bell(), 'periods' => $periods()];
                $after = $snapshot();
            }
        }
    }

    foreach (array_reverse(array_keys($steps)) as $at) {
        foreach (['bell', 'periods'] as $key) {
            if ($at > 0 && $steps[$at][$key] === $steps[$at - 1][$key]) {
                $steps[$at][$key] = null;
            }
        }
    }
    $scenarios[] = ['steps' => $steps];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
