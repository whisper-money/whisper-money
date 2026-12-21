<?php

namespace App\Http\Controllers\Api;

use App\Http\Controllers\Controller;
use App\Http\Requests\Api\BulkUpdateTransactionRequest;
use App\Http\Requests\Api\CheckDuplicateTransactionsRequest;
use App\Http\Requests\Api\IndexEstimateTransactionsRequest;
use App\Http\Requests\IndexTransactionRequest;
use App\Models\Transaction;
use App\Services\TransactionDuplicateMatcher;
use App\Services\TransactionFilterSummary;
use App\Services\Transactions\EstimateTransactions;
use Illuminate\Database\Eloquent\Collection as EloquentCollection;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;

class TransactionController extends Controller
{
    use AuthorizesRequests;

    /**
     * Return paginated transactions for the authenticated user with optional filters.
     */
    public function index(Request $request): JsonResponse
    {
        $query = $request->user()
            ->transactions()
            ->with('labels');

        if ($accountId = $request->query('account_id')) {
            $query->where('account_id', $accountId)
                ->orderBy('transaction_date', 'desc')
                ->orderBy('id', 'desc');
        }

        $perPage = min(max((int) $request->query('per_page', 100), 1), 100);

        $transactions = $query->simplePaginate($perPage);

        return response()->json($transactions);
    }

    /**
     * One of the user's transactions in the shape the transactions table
     * holds its rows, so the edit dialog can open on it from anywhere that
     * only knows its id (a row of a dashboard widget).
     */
    public function show(Transaction $transaction): JsonResponse
    {
        $this->authorize('update', $transaction);

        $transaction->load(['account.bank', 'category', 'labels', 'categorizedByRule:id,origin'])
            ->append(['ai_categorized', 'effective_ownership_percentage']);

        Transaction::loadSplitSiblings(EloquentCollection::make([$transaction]));

        return response()
            ->json(['data' => $transaction])
            ->header('Cache-Control', 'no-store, private');
    }

    /**
     * How many transactions match the transactions page's filters, for the
     * export dialog to say how big "all matching" is before downloading it.
     */
    public function count(IndexTransactionRequest $request): JsonResponse
    {
        $count = Transaction::query()
            ->where('user_id', $request->user()->id)
            ->applyFilters($request->filters())
            ->count();

        return response()->json(['count' => $count]);
    }

    /**
     * What the transactions matching the page's filters add up to: count,
     * total and average in the user's currency, and the six-month trend. For
     * a filter set that is not applied yet as much as for the one on screen.
     */
    public function summary(IndexTransactionRequest $request, TransactionFilterSummary $summary): JsonResponse
    {
        return response()
            ->json($summary->summarize($request->filters(), $request->user()->currency_code))
            ->header('Cache-Control', 'no-store, private');
    }

    /**
     * Flag which of the given (date, amount, description) tuples already exist
     * on the account. Replaces the old client-side IndexedDB duplicate check.
     * Returns a boolean per input transaction, in order.
     */
    public function checkDuplicates(CheckDuplicateTransactionsRequest $request, TransactionDuplicateMatcher $matcher): JsonResponse
    {
        $validated = $request->validated();
        $account = $request->user()->accounts()->findOrFail($validated['account_id']);

        return response()->json(['duplicates' => $matcher->flag($account, $validated['transactions'])]);
    }

    /**
     * The estimates already on the account in the months a file about to be
     * imported covers: the real movements would count those months twice, so
     * the importer offers to delete them.
     */
    public function estimates(IndexEstimateTransactionsRequest $request, EstimateTransactions $estimates): JsonResponse
    {
        $validated = $request->validated();
        $account = $request->user()->accounts()->findOrFail($validated['account_id']);

        return response()->json([
            'data' => $estimates->inMonths($account, array_values(array_unique($validated['months'])))
                ->map(fn (Transaction $transaction): array => [
                    'id' => $transaction->id,
                    'description' => $transaction->description,
                    'transaction_date' => $transaction->transaction_date->toDateString(),
                    'amount' => $transaction->amount,
                    'currency_code' => $transaction->currency_code,
                ])
                ->values(),
        ]);
    }

    /**
     * Bulk update transactions (used for decryption migration).
     */
    public function bulkUpdate(BulkUpdateTransactionRequest $request): JsonResponse
    {
        $validated = $request->validated();

        $transactionIds = collect($validated['transactions'])->pluck('id');

        $userTransactionIds = $request->user()
            ->transactions()
            ->whereIn('id', $transactionIds)
            ->pluck('id');

        if ($userTransactionIds->count() !== $transactionIds->count()) {
            abort(403, 'Some transactions do not belong to the authenticated user.');
        }

        $userId = $request->user()->id;

        foreach ($validated['transactions'] as $data) {
            $updateData = collect($data)->except('id')->toArray();

            // The decrypted text is what the row arrived as, not a rename.
            if (array_key_exists('description', $updateData)) {
                $updateData['source_description'] = $updateData['description'];
            }

            Transaction::query()
                ->where('id', $data['id'])
                ->where('user_id', $userId)
                ->toBase()
                ->update($updateData);
        }

        return response()->json(['message' => 'Transactions updated successfully.']);
    }
}
