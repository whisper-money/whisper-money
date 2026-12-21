<?php

namespace App\Services\Transactions;

use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use App\Rules\StorableDate;
use App\Services\SpaceResolver;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Support\Fluent;

/**
 * The transaction filters shared by the search_transactions MCP tool and
 * `GET /api/v1/transactions`. Each caller adds its own ordering and limit:
 * the tool returns up to its `limit` by date, the endpoint pages through the
 * results with a cursor.
 */
class TransactionSearch
{
    /**
     * The rules every caller validates the filters with.
     *
     * @return array<string, array<mixed>>
     */
    public static function rules(): array
    {
        return [
            'from' => ['sometimes', 'date', new StorableDate],
            'to' => ['sometimes', 'date', new StorableDate],
        ];
    }

    /**
     * $user's own transactions of $space matching $filters, as the app only
     * ever shows a user their own: `query` (matched against the description,
     * the text it arrived with and the counterparty names), `account_id`,
     * `category_id`, `account_ids` and `category_ids` (any of them),
     * `label_ids` (any of them, already checked to be the user's own in the
     * space), `from`, `to`, `min_amount` and `max_amount`.
     *
     * @param  array<string, mixed>  $filters
     * @return Builder<Transaction>
     */
    public function query(User $user, Space $space, array $filters): Builder
    {
        $filters = new Fluent($filters);
        $labelIds = (array) $filters->get('label_ids', []);
        $accountIds = (array) $filters->get('account_ids', []);
        $categoryIds = (array) $filters->get('category_ids', []);

        return app(SpaceResolver::class)->ownedInSpace(Transaction::query(), $user, $space)
            ->when($filters->string('query')->toString() !== '', function (Builder $query) use ($filters): void {
                $term = '%'.$filters->string('query')->toString().'%';
                $query->where(function (Builder $q) use ($term): void {
                    $q->where('transactions.description', 'like', $term)
                        ->orWhere('transactions.source_description', 'like', $term)
                        ->orWhere('transactions.creditor_name', 'like', $term)
                        ->orWhere('transactions.debtor_name', 'like', $term);
                });
            })
            ->when($filters->string('account_id')->toString() !== '', fn (Builder $query) => $query->where('transactions.account_id', $filters->string('account_id')->toString()))
            ->when($filters->string('category_id')->toString() !== '', fn (Builder $query) => $query->where('transactions.category_id', $filters->string('category_id')->toString()))
            ->when($accountIds !== [], fn (Builder $query) => $query->whereIn('transactions.account_id', $accountIds))
            ->when($categoryIds !== [], fn (Builder $query) => $query->whereIn('transactions.category_id', $categoryIds))
            ->when($labelIds !== [], fn (Builder $query) => $query->whereHas('labels', fn (Builder $q) => $q->whereIn('labels.id', $labelIds)))
            ->transactionDateWithin($filters->string('from')->toString(), $filters->string('to')->toString())
            ->when($filters->has('min_amount'), fn (Builder $query) => $query->where('transactions.amount', '>=', $filters->integer('min_amount')))
            ->when($filters->has('max_amount'), fn (Builder $query) => $query->where('transactions.amount', '<=', $filters->integer('max_amount')));
    }
}
