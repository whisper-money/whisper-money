<?php

namespace App\Services\SavingsGoals;

use App\Enums\AccountType;
use App\Enums\LabelColor;
use App\Enums\LabelSource;
use App\Enums\MonthlyTargetType;
use App\Enums\RuleOrigin;
use App\Enums\SavingsGoalKind;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\SavingsGoal;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use App\Notifications\MonthlySavingsGoalClosed;
use App\Services\AutomationRuleService;
use App\Services\SpaceResolver;
use Illuminate\Support\Facades\DB;

/**
 * Creating, editing and retiring a savings goal, shared by the web controller
 * and the MCP tools so both surfaces create the label, open the first month and
 * carry an edited target the same way.
 */
class SavingsGoalService
{
    public function __construct(
        private SavingsGoalPeriodService $periods,
        private AutomationRuleService $rules,
    ) {}

    /**
     * Create a goal from validated input, in $space or the user's active one:
     * the goal, its label and its auto-tag rule all live there. Given
     * `auto_tag_account_id` (a savings account of that space), a rule tags the
     * transfers into it. A monthly goal opens its first month, and its rule
     * also picks up the transfers already made this month. A one-off goal
     * counts the account's growth from now on only: its balance today counts
     * as already saved when `count_current_balance` says so, and never twice.
     *
     * @param  array<string, mixed>  $input
     */
    public function createFromInput(User $user, array $input, ?Space $space = null): SavingsGoal
    {
        $space ??= $user->activeSpace();

        return DB::transaction(function () use ($user, $input, $space): SavingsGoal {
            $account = filled($input['auto_tag_account_id'] ?? null)
                ? app(SpaceResolver::class)->ownedInSpace(Account::query(), $user, $space)->findOrFail($input['auto_tag_account_id'])
                : null;

            if (($input['kind'] ?? null) !== SavingsGoalKind::Monthly->value) {
                $goal = $this->create($user, $space, [
                    'name' => $input['name'],
                    'target_amount' => $input['target_amount'],
                    // Nullable input coerced to 0 cents: the column is NOT NULL.
                    'initial_amount' => $account !== null && ($input['count_current_balance'] ?? false) && $this->countsInGoalCurrency($user, $account)
                        ? $account->currentBalance()
                        : (int) ($input['initial_amount'] ?? 0),
                    'target_date' => $input['target_date'] ?? null,
                ]);

                if ($account !== null) {
                    $this->createAutoTagRule($goal, $account, includeThisMonth: false);
                }

                return $goal;
            }

            $goal = $this->create($user, $space, $this->monthlyAttributes($input, $user->wantsSavingsGoalRemindersByDefault()));
            $this->periods->openPeriod($goal, $goal->ownerToday());

            if ($account !== null) {
                $this->createAutoTagRule($goal, $account, includeThisMonth: true);
            }

            return $goal;
        });
    }

    /**
     * Change how a one-off goal counts what is saved: follow $account from now
     * on, or, with null, only the transactions tagged by hand. The rule that
     * watched the previous account goes; what it already tagged stays, since
     * that money was set aside. With $countBalance what the goal has saved
     * becomes the account's balance today.
     */
    public function changeCounting(SavingsGoal $goal, ?string $accountId, bool $countBalance): SavingsGoal
    {
        $account = $accountId !== null
            ? app(SpaceResolver::class)->ownedInSpace(Account::query(), $goal->user, $goal->space)->findOrFail($accountId)
            : null;

        DB::transaction(function () use ($goal, $account, $countBalance): void {
            if ($goal->auto_tag_account_id !== $account?->id) {
                $this->retireAutoTagRule($goal);

                if ($account !== null) {
                    $this->createAutoTagRule($goal, $account, includeThisMonth: false);
                }
            }

            // Saved becomes the balance today: what the goal already counts
            // from tagged transactions is in that balance, so it comes off the
            // starting amount rather than being counted twice.
            if ($account !== null && $countBalance && $this->countsInGoalCurrency($goal->user, $account)) {
                $tagged = $goal->savedAmountInCents() - $goal->initial_amount;
                $goal->update(['initial_amount' => $account->currentBalance() - $tagged]);
            }
        });

        return $goal;
    }

    /**
     * Whether $account's balance is in the money the user's goals are kept
     * in. One in another currency cannot be taken as already saved: its
     * figure would be read in the wrong currency.
     */
    private function countsInGoalCurrency(User $user, Account $account): bool
    {
        return $account->currency_code === ($user->currency_code ?? 'USD');
    }

    /**
     * The savings accounts of $space a goal's auto-tag rule can watch, each
     * with its balance today and the running goal it already feeds, other
     * than $except. The same set the forms validate the choice against.
     *
     * @return list<array{id: string, name: string, bank: array{name: string}|null, balance: int, currency_code: string, used_by: string|null}>
     */
    public function autoTagAccounts(User $user, Space $space, ?SavingsGoal $except = null): array
    {
        $usedBy = SavingsGoal::query()
            ->where('user_id', $user->id)
            ->notArchived()
            ->whereNotNull('auto_tag_account_id')
            ->when($except, fn ($query) => $query->whereKeyNot($except->id))
            ->pluck('name', 'auto_tag_account_id');

        // ponytail: one balance query per savings account; a user has a handful.
        return app(SpaceResolver::class)->ownedInSpace(Account::query(), $user, $space)
            ->where('type', AccountType::Savings->value)
            ->whereNull('archived_at')
            ->with('bank:id,name')
            ->orderBy('name')
            ->get(['id', 'name', 'bank_id', 'user_id', 'currency_code'])
            ->map(fn (Account $account): array => [
                'id' => $account->id,
                'name' => $account->name,
                'bank' => $account->bank ? ['name' => $account->bank->name] : null,
                'balance' => $account->setRelation('user', $user)->currentBalance(),
                'currency_code' => $account->currency_code,
                'used_by' => $usedBy->get($account->id),
            ])
            ->all();
    }

    /**
     * @param  array<string, mixed>  $attributes
     */
    private function create(User $user, Space $space, array $attributes): SavingsGoal
    {
        $label = $user->labels()->create([
            'space_id' => $space->id,
            'name' => $attributes['name'],
            'color' => LabelColor::Emerald->value,
            'source' => LabelSource::SavingsGoal,
        ]);

        // The owner is at hand: reading their calendar costs no query.
        return $user->savingsGoals()
            ->create([...$attributes, 'space_id' => $space->id, 'label_id' => $label->id])
            ->setRelation('user', $user);
    }

    /**
     * A monthly goal's attributes, normalised: the one-off fields are zeroed and
     * only the value its target type uses is kept.
     *
     * @param  array<string, mixed>  $input
     * @param  bool  $remindByDefault  the user's default, for a caller that does not say
     * @return array<string, mixed>
     */
    private function monthlyAttributes(array $input, bool $remindByDefault): array
    {
        return [
            'name' => $input['name'],
            'kind' => SavingsGoalKind::Monthly,
            // A monthly goal has no total to reach; the column is not nullable.
            'target_amount' => 0,
            'initial_amount' => 0,
            'target_date' => null,
            ...self::monthlyTarget(MonthlyTargetType::from($input['monthly_target_type']), $input),
            'notify_on_month_end_reminder' => (bool) ($input['notify_on_month_end_reminder'] ?? $remindByDefault),
        ];
    }

    /**
     * @param  array<string, mixed>  $input
     * @return array{monthly_target_type: MonthlyTargetType, monthly_target_amount: ?int, monthly_target_rate: ?float}
     */
    private static function monthlyTarget(MonthlyTargetType $type, array $input): array
    {
        return [
            'monthly_target_type' => $type,
            'monthly_target_amount' => $type === MonthlyTargetType::Amount ? (int) $input['monthly_target_amount'] : null,
            'monthly_target_rate' => $type === MonthlyTargetType::IncomeRate ? (float) $input['monthly_target_rate'] : null,
        ];
    }

    /**
     * Edit a goal. A monthly goal's new target applies to the month in progress
     * only: the months already over keep the target they were held to.
     *
     * @param  array<string, mixed>  $input
     */
    public function update(SavingsGoal $goal, array $input): SavingsGoal
    {
        DB::transaction(function () use ($goal, $input): void {
            $goal->update($goal->isMonthly() ? $this->monthlyChanges($input) : array_intersect_key($input, array_flip(['name', 'target_amount', 'initial_amount', 'target_date'])));

            if (array_key_exists('name', $input)) {
                $goal->label?->update(['name' => $input['name']]);
            }

            if ($goal->isMonthly() && $goal->wasChanged(['monthly_target_type', 'monthly_target_amount', 'monthly_target_rate'])) {
                $this->periods->syncCurrentPeriod($goal);
            }
        });

        return $goal;
    }

    /**
     * @param  array<string, mixed>  $input
     * @return array<string, mixed>
     */
    private function monthlyChanges(array $input): array
    {
        $changes = array_intersect_key($input, array_flip(['name', 'notify_on_month_end_reminder']));

        if (! array_key_exists('monthly_target_type', $input)) {
            return $changes;
        }

        return [...$changes, ...self::monthlyTarget(MonthlyTargetType::from($input['monthly_target_type']), $input)];
    }

    /**
     * Archiving is one-way and freezes the goal.
     *
     * Its label goes with it — the goal is done, so the label must never be
     * pickable again, and soft-deleting it takes it out of every picker at once
     * through the global scope. That also means the saved amount can no longer
     * be derived (the sum would collapse to the starting balance, and re-tagging
     * one of those transactions later would move a final figure), so it is
     * snapshotted here. A monthly goal also closes its open months, so a
     * share-of-income target stops following the income that comes after.
     * Everything shares one transaction: a goal that is half-archived has no
     * meaning.
     */
    public function archive(SavingsGoal $goal): void
    {
        DB::transaction(function () use ($goal): void {
            // Read before the archive date is written: savedAmountInCents()
            // switches to the snapshot the moment the goal counts as archived.
            $saved = $goal->savedAmountInCents();

            $goal->update([
                'archived_at' => now(),
                'archived_saved_amount' => $saved,
            ]);

            if ($goal->isMonthly()) {
                // Persist any month a read only showed, so the archive month
                // exists and is closed with the rest.
                $this->periods->advance($goal);
                $this->periods->closeOpenPeriods($goal);
            }

            $this->retireLabel($goal);
        });
    }

    public function delete(SavingsGoal $goal): void
    {
        DB::transaction(function () use ($goal): void {
            $this->retireLabel($goal);
            // Its bell rows would lead nowhere.
            $goal->user->notifications()
                ->where('type', MonthlySavingsGoalClosed::class)
                ->where('data->savings_goal_id', $goal->id)
                ->delete();
            $goal->delete();
        });
    }

    /**
     * Soft-delete the goal's label and take it off every automation rule. A rule
     * that did nothing but tag the goal — the one a monthly goal can create —
     * goes too, rather than staying behind in the rules list doing nothing.
     */
    private function retireLabel(SavingsGoal $goal): void
    {
        if ($goal->label_id === null) {
            return;
        }

        AutomationRule::query()
            ->where('user_id', $goal->user_id)
            ->whereHas('labels', fn ($query) => $query->whereKey($goal->label_id))
            ->with('labels')
            ->get()
            ->each(fn (AutomationRule $rule) => $this->takeLabelOffRule($rule, $goal->label_id));

        $goal->label?->delete();
    }

    /**
     * Stop following the goal's savings account: its auto-tag rule no longer
     * tags the goal, and goes if that was all it did. A rule the user has
     * since given other actions keeps them.
     */
    private function retireAutoTagRule(SavingsGoal $goal): void
    {
        $rule = $goal->auto_tag_rule_id !== null
            ? AutomationRule::query()->with('labels')->find($goal->auto_tag_rule_id)
            : null;

        if ($rule !== null && $goal->label_id !== null) {
            $this->takeLabelOffRule($rule, $goal->label_id);
        }

        $goal->update(['auto_tag_account_id' => null, 'auto_tag_rule_id' => null]);
    }

    /**
     * Take $labelId off $rule, deleting the rule when tagging with it was the
     * only thing it did, rather than leaving it in the rules list doing nothing.
     */
    private function takeLabelOffRule(AutomationRule $rule, string $labelId): void
    {
        // Counted before the detach: the label being taken off is one of them.
        $rule->loadMissing('labels');
        $rule->labels()->detach($labelId);

        if ($rule->labels->count() === 1 && $rule->action_category_id === null && blank($rule->action_note)) {
            $rule->delete();
        }
    }

    /**
     * Tag every transfer that lands in $account with the goal's label from now
     * on. With $includeThisMonth, a monthly goal's, also the ones already in it
     * since the goal's first month that no other goal counts, so the month in
     * progress starts with what was already moved. A one-off goal leaves them
     * out: they are part of the balance, which counts only when the user says.
     *
     * Rules can only tell accounts apart by name, so the bank's name is matched
     * too: a checking account somewhere else that happens to share the name
     * would otherwise count its income as a contribution.
     *
     * The rule goes last in the user's order. Rules stop at the first match,
     * and putting this one first would take those transfers away from a rule
     * that already categorizes them, leaving them uncategorized income. When
     * such a rule exists the transfers have to be linked from the goal's page.
     */
    private function createAutoTagRule(SavingsGoal $goal, Account $account, bool $includeThisMonth): AutomationRule
    {
        $account->loadMissing('bank');

        $rule = $goal->user->automationRules()->create([
            'space_id' => $goal->space_id,
            'title' => __('Contributions to :goal', ['goal' => $goal->name]),
            'priority' => (int) $goal->user->automationRules()->max('priority') + 1,
            'origin' => RuleOrigin::User->value,
            'rules_json' => ['and' => array_values(array_filter([
                ['==' => [['var' => 'account_name'], mb_strtolower(trim($account->name))]],
                $account->bank ? ['==' => [['var' => 'bank_name'], mb_strtolower($account->bank->name)]] : null,
                ['>' => [['var' => 'amount'], 0]],
            ]))],
        ]);

        $rule->labels()->sync([$goal->label_id]);
        $goal->update(['auto_tag_account_id' => $account->id, 'auto_tag_rule_id' => $rule->id]);

        if (! $includeThisMonth) {
            return $rule;
        }

        // A transfer already counting for another goal stays with it: one euro
        // set aside cannot fill two goals.
        $existing = Transaction::query()
            ->where('account_id', $account->id)
            ->where('amount', '>', 0)
            ->where('transaction_date', '>=', $goal->createdMonth()->toDateString())
            ->whereDoesntHave('labels', fn ($query) => $query->where('source', LabelSource::SavingsGoal->value))
            ->get()
            ->filter(fn (Transaction $transaction): bool => $this->rules->ruleMatches($rule, $transaction));

        $this->rules->applyRuleActionsToTransactions($existing, $rule);

        return $rule;
    }
}
