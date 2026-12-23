<?php

namespace App\Models;

use App\Enums\AccountType;
use App\Enums\CashflowBlock;
use App\Enums\CategorySource;
use App\Enums\CategoryType;
use App\Enums\LabelSource;
use App\Enums\RuleOrigin;
use App\Enums\TransactionSource;
use App\Events\TransactionCreated;
use App\Events\TransactionDeleted;
use App\Events\TransactionUpdated;
use App\Models\Concerns\BelongsToSpace;
use App\Services\BudgetTransactionService;
use App\Services\CashflowBlockQuery;
use App\Services\CategoryTree;
use App\Services\CurrencyOptions;
use App\Services\PeriodComparator;
use App\Support\OwnershipShare;
use Carbon\Carbon;
use Carbon\Exceptions\InvalidFormatException;
use Database\Factories\TransactionFactory;
use Illuminate\Contracts\Database\Query\Expression;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Casts\Attribute;
use Illuminate\Database\Eloquent\Collection as EloquentCollection;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Database\Eloquent\Relations\BelongsToMany;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Database\Eloquent\SoftDeletes;
use Illuminate\Support\Collection;
use Illuminate\Support\Facades\DB;
use LogicException;

/**
 * @property Carbon $transaction_date
 * @property ?Carbon $source_date
 * @property ?string $split_parent_id
 * @property int|float $total_amount
 * @property TransactionSource $source
 * @property ?CategorySource $category_source
 * @property ?float $ai_confidence
 * @property ?string $categorized_by_rule_id
 * @property ?string $ai_suggested_category_id
 * @property ?Carbon $ai_suggested_category_at
 * @property ?string $ai_model
 * @property ?string $import_id
 * @property ?string $source_description
 */
class Transaction extends Model
{
    /** @use HasFactory<TransactionFactory> */
    use BelongsToSpace, HasFactory, HasUuids, SoftDeletes;

    /** @var array<string, class-string> */
    protected $dispatchesEvents = [
        'created' => TransactionCreated::class,
        'updated' => TransactionUpdated::class,
        'deleted' => TransactionDeleted::class,
    ];

    protected $fillable = [
        'user_id',
        'space_id',
        'account_id',
        'split_parent_id',
        'category_id',
        'category_source',
        'ai_confidence',
        'categorized_by_rule_id',
        'ai_suggested_category_id',
        'ai_suggested_category_at',
        'ai_model',
        'description',
        'source_description',
        'original_description',
        'transaction_date',
        'amount',
        'ownership_percentage',
        'currency_code',
        'notes',
        'source',
        'external_transaction_id',
        'dedup_fingerprint',
        'raw_data',
        'creditor_name',
        'debtor_name',
        'import_id',
    ];

    /**
     * Internal columns that must never reach the frontend (raw bank payloads,
     * dedup metadata and the pre-formatting description).
     *
     * @var list<string>
     */
    protected $hidden = [
        'space_id',
        'original_description',
        'external_transaction_id',
        'dedup_fingerprint',
        'raw_data',
        'categorized_by_rule_id',
        'ai_model',
        'deleted_at',
        'import_id',
    ];

    protected function casts(): array
    {
        return [
            'transaction_date' => 'date:Y-m-d',
            'source_date' => 'date:Y-m-d',
            'amount' => 'integer',
            'ownership_percentage' => 'float',
            'source' => TransactionSource::class,
            'category_source' => CategorySource::class,
            'ai_confidence' => 'float',
            'ai_suggested_category_at' => 'datetime',
            'raw_data' => 'array',
        ];
    }

    /**
     * Keep what the source gave a row once the user edits it, so whatever
     * matches on the source's own data keeps doing so.
     *
     * The date: only the first move records it - the point is where the source
     * put the row, not where the user last had it - so the sync watermark and
     * the derived balance history stay on the source's timeline. Manual rows
     * have no source timeline to preserve, so they keep the column null.
     *
     * The description: every insert path (imports, bank syncs, manual
     * creation, splits, demo data) records what it stored, unless it set the
     * source description itself. A manual row has no source text of its own,
     * so renaming it renames its source too and it never reads as edited.
     */
    protected static function booted(): void
    {
        static::creating(function (Transaction $transaction): void {
            $transaction->source_description ??= $transaction->description;
        });

        static::updating(function (Transaction $transaction): void {
            if ($transaction->source === TransactionSource::ManuallyCreated && $transaction->isDirty('description')) {
                $transaction->source_description = $transaction->description;
            }
        });

        static::updating(function (Transaction $transaction): void {
            if ($transaction->source === TransactionSource::ManuallyCreated) {
                return;
            }

            if ($transaction->source_date !== null || ! $transaction->isDirty('transaction_date')) {
                return;
            }

            $transaction->source_date = $transaction->getOriginal('transaction_date');
        });

        // Budget amounts are snapshots taken when the transaction is assigned,
        // so a new share of it only reaches them if something rewrites them.
        // Hooked here rather than in the controller so every save is covered;
        // the bulk edit's mass update fires no event and reweighs itself.
        static::updated(function (Transaction $transaction): void {
            if ($transaction->wasChanged('ownership_percentage')) {
                app(BudgetTransactionService::class)->reweighTransactionSnapshots([$transaction->id]);
            }
        });
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class);
    }

    /** @return BelongsTo<Account, $this> */
    public function account(): BelongsTo
    {
        return $this->belongsTo(Account::class);
    }

    /**
     * The original this row was split off from. It is soft-deleted, so every
     * read of it needs `withTrashed()`.
     *
     * @return BelongsTo<Transaction, $this>
     */
    public function splitParent(): BelongsTo
    {
        return $this->belongsTo(self::class, 'split_parent_id');
    }

    /**
     * The parts this transaction was split into. Empty unless this row is a
     * split original.
     *
     * @return HasMany<Transaction, $this>
     */
    public function splits(): HasMany
    {
        return $this->hasMany(self::class, 'split_parent_id');
    }

    /**
     * The description as it arrived, falling back to the current one for rows
     * the source_description backfill has not reached yet.
     */
    public function sourceDescriptionOrDescription(): string
    {
        return (string) ($this->source_description ?? $this->description);
    }

    /**
     * Whether the user renamed this row away from the text it arrived with.
     */
    public function isDescriptionEdited(): bool
    {
        return $this->source_description !== null && $this->source_description !== $this->description;
    }

    /**
     * Whether this row is one part of a split rather than a transaction the
     * account produced on its own.
     */
    public function isSplitPart(): bool
    {
        return $this->split_parent_id !== null;
    }

    /**
     * Every part of the same split, this one included. Keyed on the shared
     * parent id, so explaining a part to the user costs no read of the
     * soft-deleted original: the parts add up to it by construction.
     *
     * @return HasMany<Transaction, $this>
     */
    public function splitSiblings(): HasMany
    {
        return $this->hasMany(self::class, 'split_parent_id', 'split_parent_id');
    }

    /**
     * What the table needs off each sibling. Scopes do not compose into a dotted
     * `with()` path, so nested eager loads spell the relation out and reuse this.
     */
    public const SPLIT_SIBLING_COLUMNS = 'id,split_parent_id,category_id,amount';

    /**
     * Load the other parts of a split onto whichever of these rows are parts.
     *
     * Deliberately not an eager load on the query: `with()` runs its statement
     * even when every `split_parent_id` is null, which is every page of every
     * user who has never split anything. This way the extra query happens only
     * when there is something to explain.
     *
     * @param  Collection<int, Transaction>|EloquentCollection<int, Transaction>  $transactions
     */
    public static function loadSplitSiblings($transactions): void
    {
        $parts = EloquentCollection::make(
            $transactions->filter(fn (Transaction $transaction): bool => $transaction->isSplitPart())->all()
        );

        if ($parts->isEmpty()) {
            return;
        }

        $parts->load('splitSiblings:'.self::SPLIT_SIBLING_COLUMNS);
    }

    /**
     * A transaction always lives in its account's space (the account is the
     * tenant anchor), so bank-sync inserts land in the right space regardless of
     * whichever space the syncing user is currently viewing.
     */
    protected function resolveDefaultSpaceId(): ?string
    {
        $accountId = $this->getAttribute('account_id');

        if ($accountId !== null) {
            $spaceId = Account::query()->whereKey($accountId)->value('space_id');

            if ($spaceId !== null) {
                return $spaceId;
            }
        }

        return $this->spaceIdFromUser();
    }

    /** @return BelongsTo<Category, $this> */
    public function category(): BelongsTo
    {
        return $this->belongsTo(Category::class);
    }

    /**
     * The type of the assigned category, resilient to phantom categories that
     * are force-filled with a raw string type (e.g. the synthetic
     * "uncategorized" rows the analytics controllers build).
     */
    public function categoryType(): ?CategoryType
    {
        $type = $this->category?->getAttribute('type');

        if ($type instanceof CategoryType) {
            return $type;
        }

        return is_string($type) ? CategoryType::tryFrom($type) : null;
    }

    /**
     * Whether this transaction sits on the income side of a cashflow split:
     * booked to an income category (a reversal there nets back out) or an
     * uncategorized inflow. Internal movements (transfer, savings, investment)
     * belong to neither side.
     *
     * Reads categoryType(), so callers should eager-load the category relation
     * when classifying a collection to avoid an N+1.
     */
    public function isIncomeSide(): bool
    {
        return $this->categoryType() === CategoryType::Income
            || ($this->category_id === null && $this->amount > 0);
    }

    /**
     * Whether this transaction sits on the expense side: booked to an expense
     * category (a refund there nets back out) or an uncategorized outflow.
     *
     * Reads categoryType(), so callers should eager-load the category relation
     * when classifying a collection to avoid an N+1.
     */
    public function isExpenseSide(): bool
    {
        return $this->categoryType() === CategoryType::Expense
            || ($this->category_id === null && $this->amount < 0);
    }

    /**
     * Whether this is a savings or investment row booked on a savings,
     * investment or retirement account, in either direction. That money is
     * already counted by the leg on the other account, so cashflow skips this
     * one — interest booked here included; that belongs in an income category.
     *
     * Reads the category and account relations, so eager-load both when
     * classifying a collection.
     */
    public function isSetAsideAccountLeg(): bool
    {
        return $this->categoryType()?->isSetAside() === true
            && $this->account?->type?->isSetAside() === true;
    }

    /**
     * The SQL twin of {@see self::isExpenseSide()}, for queries that filter or
     * paginate rather than classify loaded rows. Both must keep agreeing: the
     * cashflow summary adds up with one and the transactions list filters with
     * the other.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeExpenseSide(Builder $query): Builder
    {
        return $query->where(fn (Builder $side) => $side
            ->whereHas('category', fn (Builder $category) => $category->where('type', CategoryType::Expense))
            ->orWhere(fn (Builder $uncategorized) => $uncategorized
                ->whereNull('transactions.category_id')
                ->where('transactions.amount', '<', 0)));
    }

    /**
     * Rows the user typed in as round monthly figures during onboarding: they
     * carry the "Estimate" label, not a bank or a file behind them. The row
     * stays an estimate when the user deletes that label: it is soft-deleted
     * and the link to it survives, and the figure is still a round guess.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeEstimates(Builder $query): Builder
    {
        return $query->whereHas('labels', self::estimateLabel(...));
    }

    /**
     * Rows not carrying an Estimate-source label: everything but
     * {@see self::scopeEstimates()}, i.e. what came from a bank, a file or a
     * manual entry. What the AI can sort and Pro is worth paying for.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeWithoutEstimates(Builder $query): Builder
    {
        return $query->whereDoesntHave('labels', self::estimateLabel(...));
    }

    /**
     * @param  Builder<Label>  $label
     * @return Builder<Label>
     */
    private static function estimateLabel(Builder $label): Builder
    {
        return $label->withTrashed()->where('source', LabelSource::Estimate);
    }

    /**
     * Rows booked to a $type category, minus the legs
     * {@see self::isSetAsideAccountLeg()} skips: the SQL twin of what the
     * cashflow summary adds up as savings or investments.
     *
     * Only valid on queries that ran {@see self::scopeJoinOwningAccount()}. The
     * join ignores the account's soft-delete scope while the `account` relation
     * does not, so a trashed account's row is not skipped here either.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeSetAsideInto(Builder $query, CategoryType $type): Builder
    {
        $setAsideAccountTypes = array_values(array_filter(
            AccountType::cases(),
            fn (AccountType $accountType): bool => $accountType->isSetAside(),
        ));

        return $query
            ->whereHas('category', fn (Builder $category) => $category->where('type', $type))
            ->whereNot(fn (Builder $leg) => $leg
                ->whereNull('accounts.deleted_at')
                ->whereIn('accounts.type', $setAsideAccountTypes));
    }

    /** @return BelongsTo<AutomationRule, $this> */
    public function categorizedByRule(): BelongsTo
    {
        return $this->belongsTo(AutomationRule::class, 'categorized_by_rule_id');
    }

    /** @return BelongsTo<Category, $this> */
    public function suggestedCategory(): BelongsTo
    {
        return $this->belongsTo(Category::class, 'ai_suggested_category_id');
    }

    /**
     * Whether AI assigned this transaction's category — either directly or via an
     * AI-owned rule. Not appended by default; surfaces opt in (e.g. the index
     * controller eager-loads `categorizedByRule:id,origin` and appends this) so
     * the rule-origin check never triggers a lazy load.
     *
     * @return Attribute<bool, never>
     */
    protected function aiCategorized(): Attribute
    {
        return Attribute::make(get: function (): bool {
            if ($this->category_source === CategorySource::Ai) {
                return true;
            }

            if (! $this->relationLoaded('categorizedByRule')) {
                return false;
            }

            return $this->categorizedByRule?->origin === RuleOrigin::Ai;
        });
    }

    /** @return BelongsToMany<Label, $this, LabelTransaction, 'pivot'> */
    public function labels(): BelongsToMany
    {
        return $this->belongsToMany(Label::class)
            ->using(LabelTransaction::class)
            ->withTimestamps();
    }

    /**
     * The ids of the labels the transaction carries, read from the loaded
     * relation when there is one.
     *
     * @return list<string>
     */
    public function labelIds(): array
    {
        $labels = $this->relationLoaded('labels') ? $this->labels : $this->labels()->get(['labels.id']);

        return $labels->pluck('id')->values()->all();
    }

    /** @return HasMany<BudgetTransaction, $this> */
    public function budgetTransactions(): HasMany
    {
        return $this->hasMany(BudgetTransaction::class);
    }

    /**
     * Transactions the AI backfill can act on: still uncategorized.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopePendingAiCategorization(Builder $query): Builder
    {
        return $query->whereNull('category_id');
    }

    /**
     * The user's share of this transaction, in percent: its own override when
     * set, otherwise the share of its account, otherwise all of it. Appended
     * only where the account is loaded, so it never lazy-loads row by row.
     *
     * @return Attribute<float, never>
     */
    protected function effectiveOwnershipPercentage(): Attribute
    {
        return Attribute::get(fn (): float => OwnershipShare::effective($this->ownership_percentage, $this->account?->ownership_percentage));
    }

    /**
     * The owner's share of an amount this transaction holds, for the row-by-row
     * PHP paths: weighed by the transaction's own share when it has one,
     * otherwise by its account's. Falls back to the full amount when neither
     * is known, so a partial select never silently zeroes the figure.
     *
     * Balances never read this: they stay on the account's share, see
     * {@see Account::shareOfAmount()}.
     */
    public function ownerShareOf(int $amount): int
    {
        return OwnershipShare::of($amount, $this->effective_ownership_percentage);
    }

    /**
     * The owner's share of a transaction, in percent, in SQL: the
     * transaction's own override, else its account's share. The SQL twin of
     * {@see self::effectiveOwnershipPercentage()}.
     * Only valid on queries that ran {@see self::scopeJoinOwningAccount()}.
     */
    public const EFFECTIVE_SHARE_SQL = 'coalesce(transactions.ownership_percentage, accounts.ownership_percentage, 100)';

    /**
     * A transaction amount reduced to the owner's share of it, for SQL-side
     * aggregates. Rounds per row, matching {@see self::ownerShareOf()} (MySQL's
     * decimal arithmetic and {@see OwnershipShare} both round half away from
     * zero). Only valid on queries that ran {@see self::scopeJoinOwningAccount()}.
     */
    public const OWNED_AMOUNT_SQL = 'round(transactions.amount * '.self::EFFECTIVE_SHARE_SQL.' / 100)';

    /**
     * Join the owning account so aggregates can weigh each amount by the
     * owner's share of it ({@see self::EFFECTIVE_SHARE_SQL}). Pair it with {@see self::ownedAmount()}.
     *
     * `account_id` is NOT NULL and the join deliberately ignores the account's
     * soft-delete scope, so the row set is exactly what it was before the
     * ownership weighting existed.
     *
     * A query that adds up a period — spending, cash flow, a category total —
     * also wants {@see self::scopeWithoutArchivedAccountActivity()}, or an
     * archived account keeps feeding the figure. A running accumulation is the
     * exception: SavingsGoal's tagged contributions deliberately count archived
     * accounts, since money set aside stays set aside.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeJoinOwningAccount(Builder $query): Builder
    {
        return $query->join('accounts', 'accounts.id', '=', 'transactions.account_id');
    }

    /**
     * Drop what an archived account should no longer contribute: a transaction
     * dated on or after the day the account was archived. Earlier ones keep
     * counting, so archiving never moves the history retroactively. This mirrors
     * AccountMetricsService, which freezes an archived account's balance from the
     * same day, and BudgetTransactionService, where an archived budget stops
     * taking in new spending from its own archive date.
     *
     * Spelled out rather than via Account::scopeNotArchived, which would drop
     * the account's whole past too.
     *
     * The cutoff day is `archived_at` read in UTC, not in the user's timezone,
     * matching how the balance side reads it. At a non-zero offset that can land
     * a day either side of the user's own day; fixing it means fixing both paths
     * together, or they would disagree about when an account stopped counting.
     *
     * Only valid on queries that ran {@see self::scopeJoinOwningAccount()}.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeWithoutArchivedAccountActivity(Builder $query): Builder
    {
        return $query->where(function (Builder $group): void {
            // date() on archived_at: it carries a time of day, transaction_date
            // does not, so a raw comparison would let the archiving day through.
            $group->whereNull('accounts.archived_at')
                ->orWhereRaw('transactions.transaction_date < date(accounts.archived_at)');
        });
    }

    /**
     * Only the rows a period total should count: the same cutoff as
     * {@see self::scopeWithoutArchivedAccountActivity()}, packaged for the
     * queries that hydrate models and add up in PHP rather than in SQL.
     *
     * It re-selects `transactions.*` because the join drags the account's own
     * columns into the default `select *`, where `id`, `user_id` and
     * `currency_code` would overwrite the transaction's own values.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeCountingTowardsTotals(Builder $query): Builder
    {
        return $query
            ->joinOwningAccount()
            ->withoutArchivedAccountActivity()
            ->select('transactions.*');
    }

    /**
     * {@see self::OWNED_AMOUNT_SQL} as an expression, for `sum()` and friends.
     */
    public static function ownedAmount(): Expression
    {
        return DB::raw(self::OWNED_AMOUNT_SQL);
    }

    /**
     * Inclusive `transaction_date` range, either end optional.
     *
     * Plain comparisons rather than `whereDate()`: the column is already a
     * DATE, and MySQL wraps a `whereDate()` column in `cast(... as date)`,
     * which keeps the range off `idx_transactions_budget_lookup` and reads
     * every row the user has. Bounds are cut to `Y-m-d` first so a value with
     * a time of day (`2026-01-31 15:00`) still includes its own day.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeTransactionDateWithin(Builder $query, ?string $from, ?string $to): Builder
    {
        return $query
            ->when(filled($from), fn (Builder $q) => $q->where('transaction_date', '>=', self::dateBound($from)))
            ->when(filled($to), fn (Builder $q) => $q->where('transaction_date', '<=', self::dateBound($to)));
    }

    /**
     * An unparseable bound goes through untouched rather than throwing or being
     * dropped: dropping it would widen what a bulk update or rule re-evaluation
     * writes to, and MySQL matches nothing against it, as `whereDate()` did.
     */
    private static function dateBound(string $value): string
    {
        try {
            return Carbon::parse($value)->toDateString();
        } catch (InvalidFormatException) {
            return $value;
        }
    }

    /**
     * @param  Builder<Transaction>  $query
     * @param  array<string, mixed>  $filters
     * @return Builder<Transaction>
     */
    public function scopeApplyFilters(Builder $query, array $filters): Builder
    {
        $query
            ->transactionDateWithin($filters['date_from'] ?? null, $filters['date_to'] ?? null)
            ->when(isset($filters['amount_min']), fn (Builder $q) => $this->applyAmountFilter($q, (float) $filters['amount_min'], '>='))
            ->when(isset($filters['amount_max']), fn (Builder $q) => $this->applyAmountFilter($q, (float) $filters['amount_max'], '<='))
            ->when(! empty($filters['account_ids']), fn (Builder $q) => $q->whereIn('account_id', $filters['account_ids']))
            ->when(! empty($filters['category_types']), fn (Builder $q) => $q->whereHas('category', fn (Builder $category) => $category->whereIn('type', $filters['category_types'])))
            ->when(! empty($filters['category_source']), fn (Builder $q) => $q->where('category_source', $filters['category_source']))
            ->when(! empty($filters['creditor_name']), fn (Builder $q) => $q->where('creditor_name', 'LIKE', '%'.$filters['creditor_name'].'%'))
            ->when(! empty($filters['debtor_name']), fn (Builder $q) => $q->where('debtor_name', 'LIKE', '%'.$filters['debtor_name'].'%'))
            ->when(! empty($filters['search']), fn (Builder $q) => $q->where(
                fn (Builder $inner) => $inner
                    ->where('description', 'LIKE', '%'.$filters['search'].'%')
                    ->orWhere('source_description', 'LIKE', '%'.$filters['search'].'%')
                    ->orWhere('notes', 'LIKE', '%'.$filters['search'].'%')
                    ->orWhere('creditor_name', 'LIKE', '%'.$filters['search'].'%')
                    ->orWhere('debtor_name', 'LIKE', '%'.$filters['search'].'%')
            ));

        $this->applyCategoryAndLabelFilters($query, $filters);
        $this->applyCashflowBlockFilter($query, $filters);

        return $query;
    }

    /**
     * The transactions list's order: newest first, then `id` so rows of one
     * day keep one stable order across pages and exports.
     *
     * @param  Builder<Transaction>  $query
     * @return Builder<Transaction>
     */
    public function scopeSortedForList(Builder $query): Builder
    {
        return $query->orderByDesc('transaction_date')->orderByDesc('id');
    }

    /**
     * A cashflow block is only defined over a period, so the filter needs both
     * dates (the requests require them alongside it) and the owner whose
     * budgets decide the expense blocks.
     *
     * @param  Builder<Transaction>  $query
     * @param  array<string, mixed>  $filters
     */
    private function applyCashflowBlockFilter(Builder $query, array $filters): void
    {
        if (empty($filters['cashflow_block'])) {
            return;
        }

        if (! isset($filters['user_id'], $filters['date_from'], $filters['date_to'])) {
            throw new LogicException('The cashflow block filter needs user_id, date_from and date_to.');
        }

        app(CashflowBlockQuery::class)->apply(
            $query,
            CashflowBlock::from($filters['cashflow_block']),
            $filters['user_id'],
            PeriodComparator::fromRequest(['from' => $filters['date_from'], 'to' => $filters['date_to']]),
        );
    }

    /**
     * An amount filter arrives from the UI in major units, while the column holds
     * minor units at each currency's own scale. One threshold therefore becomes
     * one comparison per scale, ORed over the currencies that share it.
     *
     * @param  Builder<Transaction>  $query
     */
    private function applyAmountFilter(Builder $query, float $majorUnits, string $operator): void
    {
        $currencies = app(CurrencyOptions::class);
        $knownCodes = array_keys($currencies->decimalsMap());

        $query->where(function (Builder $group) use ($currencies, $knownCodes, $majorUnits, $operator): void {
            foreach ($currencies->codesByDecimals() as $decimals => $codes) {
                $group->orWhere(fn (Builder $scale) => $scale
                    ->whereIn('currency_code', $codes)
                    ->where('amount', $operator, (int) round($majorUnits * 10 ** $decimals)));
            }

            // A row in a currency the config no longer offers still has to be
            // filterable, and every such row predates the per-currency scale.
            // This holds only while no *rescaled* currency is dropped from the
            // config: retiring BTC from the offered list would leave its
            // 8-decimal rows here, read as 2-decimal. Retire the code from the
            // options but keep its `decimals` entry if that ever happens.
            $group->orWhere(fn (Builder $scale) => $scale
                ->whereNotIn('currency_code', $knownCodes)
                ->where('amount', $operator, (int) round($majorUnits * 10 ** CurrencyOptions::DEFAULT_DECIMALS)));
        });
    }

    /**
     * Categories and labels are one filter, not two: a transaction matches when it
     * sits in a wanted category OR carries a wanted label, so both sides are ORed
     * together inside a single group.
     *
     * @param  Builder<Transaction>  $query
     * @param  array<string, mixed>  $filters
     */
    private function applyCategoryAndLabelFilters(Builder $query, array $filters): void
    {
        $categoryIds = empty($filters['category_ids']) ? [] : collect($filters['category_ids']);
        $labelIds = empty($filters['label_ids']) ? [] : $filters['label_ids'];

        if ($categoryIds === [] && $labelIds === []) {
            return;
        }

        // "uncategorized" is a pseudo id the UI sends for transactions with no
        // category at all, so it can be picked alongside real categories.
        $wantsUncategorized = $categoryIds !== [] && $categoryIds->contains('uncategorized');
        $wantedCategoryIds = $categoryIds === []
            ? []
            : $this->expandToDescendants(
                $categoryIds->reject(fn ($id) => $id === 'uncategorized')->values()->all(),
                $filters['user_id'] ?? null,
            );

        $query->where(function (Builder $group) use ($wantedCategoryIds, $wantsUncategorized, $labelIds): void {
            if ($wantedCategoryIds !== []) {
                $group->whereIn('category_id', $wantedCategoryIds);
            }

            if ($wantsUncategorized) {
                $group->orWhereNull('category_id');
            }

            if ($labelIds !== []) {
                $group->orWhereHas('labels', fn (Builder $q) => $q->whereIn('labels.id', $labelIds));
            }
        });
    }

    /**
     * Picking a category means picking everything under it, so the selection is
     * widened to the whole subtree. Left as-is when the owner cannot be resolved.
     *
     * @param  list<string>  $categoryIds
     * @return list<string>
     */
    private function expandToDescendants(array $categoryIds, ?string $userId): array
    {
        if ($categoryIds === []) {
            return [];
        }

        $userId ??= Category::query()->whereIn('id', $categoryIds)->value('user_id');

        return $userId === null
            ? $categoryIds
            : app(CategoryTree::class)->expand($userId, $categoryIds);
    }
}
