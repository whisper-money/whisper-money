import { type Account, type Bank } from './account';
import { type Category, type CategoryType } from './category';
import { type Label } from './label';
import { UUID } from './uuid';

// Mirrors `TransactionSource` in rust/src/enums/transaction_source.rs. Keep
// both in sync.
export type TransactionSource =
    'manually_created' | 'imported' | 'enablebanking' | 'wise';

export type CategorySource = 'manual' | 'rule' | 'ai' | 'bank';

/**
 * One part of a split, as it arrives on every part of the same split (itself
 * included). Enough to explain the split without reading the original, which is
 * soft-deleted server-side.
 */
export interface TransactionSplitSibling {
    id: UUID;
    split_parent_id: UUID;
    category_id: UUID | null;
    amount: number;
}

export interface Transaction {
    id: UUID;
    user_id: UUID;
    account_id: UUID;
    /** Set when this transaction is one part of a split. Absent on payloads the app sends. */
    split_parent_id?: UUID | null;
    /** Every part of the same split, this one included. Loaded where the table needs it. */
    split_siblings?: TransactionSplitSibling[];
    category_id: UUID | null;
    description: string;
    /**
     * The description the bank sync or the import stored, kept as it was when
     * `description` is renamed. Null until the backfill reaches the row: fall
     * back to `description`. Absent on payloads the app sends.
     */
    source_description?: string | null;
    transaction_date: string;
    /** Where the bank or the import file dated this row, kept once the user moved it. Null when never moved. */
    source_date?: string | null;
    amount: number;
    /**
     * The user's share of this row in percent (0–100, two decimals), overriding
     * its account's share. Null inherits `account.ownership_percentage`.
     */
    ownership_percentage?: number | null;
    /**
     * The share that applies: the override, else the account's, else 100.
     * Served with the transactions page rows and `GET /api/transactions/{id}`.
     */
    effective_ownership_percentage?: number;
    currency_code: string;
    notes: string | null;
    creditor_name?: string | null;
    debtor_name?: string | null;
    source: TransactionSource;
    category_source?: CategorySource | null;
    ai_confidence?: number | null;
    ai_categorized?: boolean;
    label_ids?: UUID[];
    created_at: string;
    updated_at: string;
}

export interface ServerTransaction extends Transaction {
    account?: Account;
    category?: Category | null;
    bank?: Bank;
    labels?: Label[];
}

/**
 * A block of the cashflow screen whose transactions the list can show.
 * Mirrors `CashflowBlock` in rust/src/enums/budget.rs.
 */
export type CashflowBlock =
    'fixed' | 'variable' | 'general' | 'saved' | 'invested';

export interface TransactionFilters {
    dateFrom: Date | null;
    dateTo: Date | null;
    amountMin: number | null;
    amountMax: number | null;
    categoryIds: UUID[];
    /** Rows whose category has one of these types; uncategorized rows never match. */
    categoryTypes: CategoryType[];
    accountIds: UUID[];
    labelIds: UUID[];
    creditorName: string;
    debtorName: string;
    searchText: string;
    aiCategorizedOnly: boolean;
    /** Only arrives from a cashflow link; never picked from the filter menu. */
    cashflowBlock?: CashflowBlock | null;
}

/**
 * What every transaction a filter set matches adds up to, in the user's
 * currency (`TransactionFilterSummary` on the server). `total` and `average`
 * are null when an amount has no rate to convert it with.
 */
export interface TransactionFilterSummary {
    count: number;
    total: number | null;
    average: number | null;
    /** All expenses, all income, or both (then `total` is the net). */
    kind: 'expense' | 'income' | 'mixed';
    currency: string;
    /** The same filters month by month, oldest first, ending in the filter's last month. */
    trend: { month: string; total: number | null }[];
    /**
     * The same figures over the period of the same length just before the
     * filter's date range, or null without a range with both ends.
     */
    previous: TransactionFilterPreviousPeriod | null;
}

/**
 * The period a date-range filter is compared with: as many whole months back
 * when the range is whole months (`months` set), as many days back otherwise.
 */
export interface TransactionFilterPreviousPeriod {
    date_from: string;
    date_to: string;
    months: number | null;
    days: number;
    count: number;
    total: number | null;
    average: number | null;
}
