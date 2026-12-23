<?php

namespace App\Http\Controllers;

use App\Enums\CategorySource;
use App\Enums\TransactionSource;
use App\Http\Requests\BulkUpdateTransactionsRequest;
use App\Http\Requests\IndexTransactionRequest;
use App\Http\Requests\StoreTransactionRequest;
use App\Http\Requests\UpdateTransactionRequest;
use App\Jobs\ClassifyRecurringChargesJob;
use App\Jobs\ReassignTransactionsToBudgets;
use App\Jobs\RecalculateHistoricalBalancesJob;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Bank;
use App\Models\Category;
use App\Models\Label;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Ai\AiCategorizationGate;
use App\Services\Ai\CategoryOverrideHandler;
use App\Services\Banking\BalanceSyncService;
use App\Services\BudgetTransactionService;
use App\Services\Forecast\RecurringCharges;
use App\Services\Forecast\RecurringChargesPresenter;
use App\Services\ManualBalanceAdjuster;
use App\Services\TransactionDayTotals;
use App\Services\TransactionFilterSummary;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Collection as SupportCollection;
use Inertia\Inertia;
use Inertia\Response;

class TransactionController extends Controller
{
    use AuthorizesRequests;

    public function index(IndexTransactionRequest $request, TransactionDayTotals $dayTotals, TransactionFilterSummary $filterSummary, RecurringChargesPresenter $recurring, AiCategorizationGate $aiGate): Response
    {
        $user = $request->user();
        $validated = $request->validated();

        $lastVisitAt = $user->transactions_last_visited_at;

        $perPage = (int) ($validated['per_page'] ?? 50);

        $filtered = Transaction::query()
            ->where('user_id', $user->id)
            ->applyFilters($request->filters());

        $transactions = (clone $filtered)
            ->with(['account.bank', 'category', 'labels', 'categorizedByRule:id,origin'])
            ->sortedForList()
            ->cursorPaginate($perPage)
            ->withQueryString();

        $transactions->getCollection()->each->append(['ai_categorized', 'effective_ownership_percentage']);

        Transaction::loadSplitSiblings($transactions->getCollection());

        $newestServed = $transactions->getCollection()->max('created_at');
        if ($newestServed && (! $lastVisitAt || $newestServed->gt($lastVisitAt))) {
            $user->forceFill(['transactions_last_visited_at' => $newestServed])->save();
        }

        $appliedFilters = [
            'date_from' => $validated['date_from'] ?? null,
            'date_to' => $validated['date_to'] ?? null,
            // The query string hands these over as strings; the page types them as numbers.
            'amount_min' => isset($validated['amount_min']) ? (float) $validated['amount_min'] : null,
            'amount_max' => isset($validated['amount_max']) ? (float) $validated['amount_max'] : null,
            'category_ids' => $validated['category_ids'] ?? [],
            'category_types' => $validated['category_types'] ?? [],
            'account_ids' => $validated['account_ids'] ?? [],
            'label_ids' => $validated['label_ids'] ?? [],
            'creditor_name' => $validated['creditor_name'] ?? '',
            'debtor_name' => $validated['debtor_name'] ?? '',
            'category_source' => $validated['category_source'] ?? null,
            'search' => $validated['search'] ?? '',
            'cashflow_block' => $validated['cashflow_block'] ?? null,
        ];

        $categories = Category::query()
            ->where('user_id', $user->id)
            ->forDisplay()
            ->get();

        $accounts = Account::query()
            ->where('user_id', $user->id)
            ->with('bank')
            ->orderBy('name')
            ->get();

        $labels = Label::query()
            ->where('user_id', $user->id)
            ->orderBy('name')
            ->get();

        $automationRules = AutomationRule::query()
            ->where('user_id', $user->id)
            ->with(['category', 'labels'])
            ->orderBy('priority')
            ->get();

        return Inertia::render('transactions/index', [
            'transactions' => $transactions,
            // Asked for beside `transactions` on every page load, it covers
            // the days that page touches.
            'dayTotals' => fn (): array => $dayTotals->forDays(
                $filtered,
                $transactions->getCollection()->map(fn (Transaction $transaction): string => $transaction->transaction_date->toDateString()),
                $user->currency_code,
            ),
            // Only a filtered list gets a summary, after the rows: it adds up
            // every matching row, not the page served.
            'filterSummary' => $request->hasFilters()
                ? Inertia::defer(fn (): array => $filterSummary->summarize($request->filters(), $user->currency_code))
                : null,
            'appliedFilters' => $appliedFilters,
            'categories' => $categories,
            'accounts' => $accounts,
            'banks' => $this->banksOf($accounts),
            'labels' => $labels,
            'automationRules' => $automationRules,
            'hasAiConsent' => $user->hasActiveAiConsent(),
            'aiConsentPromptDismissed' => $user->hasDismissedAiConsentPrompt(),
            'lastVisitAt' => $lastVisitAt?->toISOString(),
            // The "Recurring charges" panel, after the rows: it runs the
            // forecast's recurring detector live, and once per visit to the
            // page, since changing the filters does not change the charges (a
            // reload asking for it by name refreshes it).
            'recurringCharges' => Inertia::defer(fn (): array => $this->recurringCharges($user, $recurring, $aiGate), 'recurring-charges')->once(),
        ]);
    }

    public function categorize(Request $request): Response
    {
        $user = $request->user();

        $categories = Category::query()
            ->where('user_id', $user->id)
            ->forDisplay()
            ->get();

        $accounts = Account::query()
            ->where('user_id', $user->id)
            ->with('bank')
            ->orderBy('name')
            ->get();

        $labels = Label::query()
            ->where('user_id', $user->id)
            ->orderBy('name')
            ->get();

        $transactions = Transaction::query()
            ->where('user_id', $user->id)
            ->whereNull('category_id')
            ->with(['account.bank', 'labels'])
            ->orderBy('transaction_date', 'desc')
            ->orderBy('id', 'desc')
            ->get();

        return Inertia::render('transactions/categorize', [
            'categories' => $categories,
            'accounts' => $accounts,
            'banks' => $this->banksOf($accounts),
            'labels' => $labels,
            'transactions' => $transactions,
        ]);
    }

    /**
     * The banks behind the user's accounts, the only ones these pages look up
     * (a row's bank is its account's). The full list of public banks runs to
     * thousands of rows and made the page payload huge; the pickers that need
     * it search `settings/banks` instead.
     *
     * @param  Collection<int, Account>  $accounts
     * @return SupportCollection<int, Bank>
     */
    private function banksOf(Collection $accounts): SupportCollection
    {
        return $accounts->pluck('bank')->filter()->unique('id')->sortBy('name')->values();
    }

    public function store(StoreTransactionRequest $request, ManualBalanceAdjuster $balanceAdjuster, RecurringCharges $recurringCharges): JsonResponse
    {
        $data = $request->validated();
        $labelIds = $data['label_ids'] ?? null;
        unset($data['label_ids']);

        $transaction = new Transaction([
            ...$data,
            'user_id' => $request->user()->id,
        ]);

        if (isset($data['id'])) {
            $transaction->id = $data['id'];
            $transaction->exists = false;
        }

        $transaction->save();

        if ($labelIds !== null) {
            $transaction->labels()->sync($labelIds);
        }

        if ($request->boolean('update_balance')) {
            $balanceAdjuster->applyCreatedTransaction($transaction);
        }

        $this->recalculateBalanceHistoryIfBackdated($transaction);

        // A file import posts its rows one at a time: forgetting on each keeps
        // the recurring charges from being frozen on a partial history.
        if ($transaction->source === TransactionSource::Imported) {
            $recurringCharges->forget($request->user(), $transaction->space_id);
        }

        return response()->json([
            'data' => $transaction->load('labels'),
        ], 201);
    }

    /**
     * Queue a rebuild of a connected account's derived balance history when a
     * transaction lands on a day that history already covers.
     *
     * Those balances are walked backwards from the bank's latest figure, so a
     * row dated inside the walked range changes every earlier day. In practice
     * that means an import: the flow posts one row at a time, and the job is
     * unique per account, so months of rows collapse into a single run.
     */
    /**
     * The "Recurring charges" panel's charges. For a user the AI may work for,
     * charges nobody classified yet are sent to it to tell subscriptions from
     * fixed costs, which the next visit shows.
     *
     * @return array<string, mixed>
     */
    private function recurringCharges(User $user, RecurringChargesPresenter $recurring, AiCategorizationGate $aiGate): array
    {
        $spaceId = $user->activeSpace()->id;
        $charges = $recurring->present($user, $spaceId);
        $unclassified = array_filter($charges['charges'], fn (array $charge): bool => $charge['kindSource'] === null);

        if ($unclassified !== [] && $aiGate->allows($user)) {
            ClassifyRecurringChargesJob::dispatch($user, $spaceId);
        }

        return $charges;
    }

    private function recalculateBalanceHistoryIfBackdated(Transaction $transaction): void
    {
        $account = $transaction->account;

        if ($account === null || ! $account->isConnected()) {
            return;
        }

        if (! in_array($transaction->source, BalanceSyncService::WALKED_SOURCES, true)) {
            return;
        }

        $newestBalance = $account->balances()
            ->orderByDesc('balance_date')
            ->first();

        if ($newestBalance === null || ! $transaction->transaction_date->lt($newestBalance->balance_date)) {
            return;
        }

        RecalculateHistoricalBalancesJob::dispatch($account);
    }

    public function update(UpdateTransactionRequest $request, Transaction $transaction, ManualBalanceAdjuster $balanceAdjuster): JsonResponse
    {
        $this->authorize('update', $transaction);

        $data = $request->validated();
        $labelIds = $data['label_ids'] ?? null;
        $hasLabelUpdate = $request->has('label_ids');
        unset($data['label_ids']);

        $learnedRule = $request->has('category_id')
            ? $this->recordCategoryOverride($transaction, $data)
            : null;

        // Snapshot the pre-edit account/date/amount before filling, so a manual
        // account balance can be moved off the old values if the edit changes them.
        $originalSnapshot = clone $transaction;

        // Update attributes directly without firing events yet
        if (! empty($data)) {
            $transaction->fill($data);
        }

        $this->saveWithLabels($transaction, $labelIds, $hasLabelUpdate);

        // Move the manual account balance to match an edited amount/date/account/
        // currency: strip the pre-edit contribution (exactly as a deletion would)
        // and apply the new one (exactly as a creation would), both cascading
        // forward. Like create/delete, this trusts the opt-in flag and keeps no
        // record of whether creation adjusted the balance, so mixing the flag
        // across create and edit can drift; a transaction-derived balance would
        // remove that trust. Connected accounts, and credit cards under the credit
        // card feature, are skipped inside the adjuster.
        if ($request->boolean('update_balance') && $transaction->wasChanged(ManualBalanceAdjuster::BALANCE_AFFECTING_ATTRIBUTES)) {
            $balanceAdjuster->reverseDeletedTransaction($originalSnapshot);
            $balanceAdjuster->applyCreatedTransaction($transaction->load('account'));
        }

        return response()->json([
            'data' => $transaction->fresh()->load('labels'),
            'learned_rule' => $learnedRule === null ? null : [
                'id' => $learnedRule->id,
                'title' => $learnedRule->title,
                'category_id' => $learnedRule->action_category_id,
            ],
        ]);
    }

    /**
     * Persist the edit, labels included.
     *
     * A pivot change leaves the model itself clean, so labels-only edits are
     * touched into dirtiness on purpose: the `updated` event is what the
     * listeners downstream run on, and they have to see the new labels.
     *
     * @param  list<string>|null  $labelIds
     */
    private function saveWithLabels(Transaction $transaction, ?array $labelIds, bool $hasLabelUpdate): void
    {
        if ($hasLabelUpdate) {
            $transaction->labels()->sync($labelIds ?? []);
            // Reload labels so the event listener has fresh data
            $transaction->load('labels');
        }

        if ($transaction->isDirty() || $hasLabelUpdate) {
            if (! $transaction->isDirty()) {
                $transaction->touch();
            }
            $transaction->save();
        }
    }

    /**
     * A user-set category overrides any AI assignment: learn the correction as a
     * forward-looking rule, log/self-heal as needed, and reset the provenance
     * columns on `$data` so the save carries them.
     *
     * @param  array<string, mixed>  $data
     */
    private function recordCategoryOverride(Transaction $transaction, array &$data): ?AutomationRule
    {
        $newCategoryId = $data['category_id'] ?? null;

        if ($newCategoryId === $transaction->category_id) {
            return null;
        }

        $data['category_source'] = $newCategoryId === null ? null : CategorySource::Manual->value;
        $data['ai_confidence'] = null;
        $data['categorized_by_rule_id'] = null;

        return app(CategoryOverrideHandler::class)->record($transaction, $newCategoryId);
    }

    public function destroy(Request $request, Transaction $transaction, ManualBalanceAdjuster $balanceAdjuster): JsonResponse
    {
        $this->authorize('delete', $transaction);

        // Removing one part on its own would leave the rest no longer adding up
        // to what the account actually moved.
        if ($transaction->isSplitPart()) {
            return response()->json([
                'message' => 'This transaction is part of a split. Merge the split back before deleting it.',
            ], 422);
        }

        if ($request->boolean('update_balance')) {
            $balanceAdjuster->reverseDeletedTransaction($transaction);
        }

        $transaction->delete();

        return response()->json([
            'message' => 'Transaction deleted successfully',
        ]);
    }

    public function bulkUpdate(BulkUpdateTransactionsRequest $request, BudgetTransactionService $budgetTransactions): JsonResponse
    {
        // The request rules make transaction_ids either absent or a non-empty
        // array (`['array', 'min:1']`), so null here means "no explicit
        // selection" and the filters decide.
        $transactionIds = $request->input('transaction_ids');

        $transactions = $request->selection()->get();

        // Ids the user does not own are silently dropped by the user_id scope, so a
        // short result means they asked for someone else's rows.
        if ($transactionIds !== null && $transactions->count() !== count($transactionIds)) {
            return response()->json([
                'message' => 'Some transactions were not found or do not belong to you.',
            ], 403);
        }

        $updateData = $this->bulkUpdateAttributes($request, $transactions);
        $hasLabelUpdate = $request->has('label_ids');

        if ($updateData === [] && ! $hasLabelUpdate) {
            return response()->json([
                'message' => 'No update data provided.',
            ], 400);
        }

        if ($updateData !== []) {
            $request->selection()->update($updateData);
        }

        // The mass update skips Transaction's `updated` hook, which re-weighs
        // the budget snapshots of a transaction whose share changed.
        if (array_key_exists('ownership_percentage', $updateData)) {
            $budgetTransactions->reweighTransactionSnapshots($transactions->modelKeys());
        }

        if ($hasLabelUpdate) {
            $this->syncLabels($transactions, $request->input('label_ids') ?? []);
        }

        // Neither branch above fires a model event — the category goes through a
        // query-builder mass update and the labels through the pivot — so nothing
        // else would re-derive which budgets now track these transactions.
        // Silently: editing existing rows is not new spending.
        ReassignTransactionsToBudgets::dispatch($transactions->pluck('id')->all(), notify: false);

        return response()->json([
            'message' => 'Transactions updated successfully',
            'count' => $transactions->count(),
        ]);
    }

    /**
     * The columns a bulk update writes, taken from the fields the request carries.
     *
     * A new category is a manual assignment, so any AI or rule provenance is
     * cleared. The previous value is recorded first, while the rows still hold it,
     * so the learning pipeline sees the correction.
     *
     * @param  Collection<int, Transaction>  $transactions
     * @return array<string, mixed>
     */
    private function bulkUpdateAttributes(BulkUpdateTransactionsRequest $request, Collection $transactions): array
    {
        $updateData = [];

        if ($request->has('category_id')) {
            $newCategoryId = $request->input('category_id');
            $overrideHandler = app(CategoryOverrideHandler::class);

            foreach ($transactions as $transaction) {
                $overrideHandler->record($transaction, $newCategoryId);
            }

            $updateData['category_id'] = $newCategoryId;
            $updateData['category_source'] = $newCategoryId === null ? null : CategorySource::Manual->value;
            $updateData['ai_confidence'] = null;
            $updateData['categorized_by_rule_id'] = null;
        }

        if ($request->has('notes')) {
            $updateData['notes'] = $request->input('notes');
        }

        if ($request->setsTransactionShare()) {
            $updateData['ownership_percentage'] = $request->validated('ownership_percentage');
        }

        return $updateData;
    }

    /**
     * Labels are a relation, so they are replaced row by row rather than in the
     * mass update.
     *
     * The sync fires no model event, and neither does the save() — these models
     * were loaded before the mass update and nothing dirties them, so save() skips
     * performUpdate() entirely. bulkUpdate() queues the budget reassignment that
     * the missing event would have triggered.
     *
     * @param  Collection<int, Transaction>  $transactions
     * @param  list<string>  $labelIds
     */
    private function syncLabels(Collection $transactions, array $labelIds): void
    {
        foreach ($transactions as $transaction) {
            $transaction->labels()->sync($labelIds);
            $transaction->save();
        }
    }
}
