import type {
    Budget,
    BudgetCategory,
    BudgetLabel,
    BudgetPeriod,
} from '@/types/budget';
import type { Transaction } from '@/types/transaction';
import Dexie, { type EntityTable } from 'dexie';
import type { CachedPage } from './offline/page-cache';

export interface SyncMetadata {
    key: string;
    value: string;
}

type WhisperMoneyDB = Dexie & {
    transactions: EntityTable<Transaction, 'id'>;
    budgets: EntityTable<Budget, 'id'>;
    budget_categories: EntityTable<BudgetCategory, 'id'>;
    budget_labels: EntityTable<BudgetLabel, 'id'>;
    budget_periods: EntityTable<BudgetPeriod, 'id'>;
    sync_metadata: EntityTable<SyncMetadata, 'key'>;
    inertia_pages: EntityTable<CachedPage, 'key'>;
};

let dbInstance: WhisperMoneyDB | null = null;

function initializeDatabase(): WhisperMoneyDB {
    const database = new Dexie('whisper_money') as WhisperMoneyDB;

    database.version(5).stores({
        transactions: 'id, user_id, account_id, updated_at',
        accounts: 'id, user_id, bank_id, updated_at',
        categories: 'id, user_id, updated_at',
        banks: 'id, user_id, updated_at',
        automation_rules: 'id, user_id, priority, updated_at',
        account_balances: 'id, account_id, balance_date, updated_at',
        sync_metadata: 'key',
        pending_changes: '++id, store, timestamp',
    });

    database.version(6).stores({
        transactions: 'id, user_id, account_id, updated_at',
        accounts: 'id, user_id, bank_id, updated_at',
        categories: 'id, user_id, updated_at',
        labels: 'id, user_id, updated_at',
        banks: 'id, user_id, updated_at',
        automation_rules: 'id, user_id, priority, updated_at',
        account_balances: 'id, account_id, balance_date, updated_at',
        sync_metadata: 'key',
        pending_changes: '++id, store, timestamp',
    });

    // Version 7: Remove all tables except transactions and sync_metadata
    database.version(7).stores({
        transactions: 'id, user_id, account_id, updated_at',
        sync_metadata: 'key',
        // Delete removed tables
        accounts: null,
        categories: null,
        labels: null,
        banks: null,
        automation_rules: null,
        account_balances: null,
        pending_changes: null,
    });

    // Version 8: Ensure clean state (no schema changes, just trigger upgrade)
    database.version(8).stores({
        transactions: 'id, user_id, account_id, updated_at',
        sync_metadata: 'key',
    });

    // Version 9: Add budget tables
    database.version(9).stores({
        transactions: 'id, user_id, account_id, updated_at',
        budgets: 'id, user_id, updated_at',
        budget_categories: 'id, budget_id, updated_at',
        budget_periods: 'id, budget_id, start_date, updated_at',
        budget_period_allocations:
            'id, budget_period_id, budget_category_id, updated_at',
        sync_metadata: 'key',
    });

    // Version 10: Multi-category/label budgets share a single pool, so the
    // per-category allocations table is dropped and a budget_labels pivot added.
    database.version(10).stores({
        transactions: 'id, user_id, account_id, updated_at',
        budgets: 'id, user_id, updated_at',
        budget_categories: 'id, budget_id, updated_at',
        budget_labels: 'id, budget_id, updated_at',
        budget_periods: 'id, budget_id, start_date, updated_at',
        budget_period_allocations: null,
        sync_metadata: 'key',
    });

    // Version 11: money is now stored at each currency's own scale, so amounts
    // cached under the old fixed two decimals are wrong by a power of ten. The
    // rescale migration deliberately left `updated_at` alone, so the sync cursor
    // would never re-pull them — drop the cache and the cursor with it.
    database
        .version(11)
        .stores({
            transactions: 'id, user_id, account_id, updated_at',
            budgets: 'id, user_id, updated_at',
            budget_categories: 'id, budget_id, updated_at',
            budget_labels: 'id, budget_id, updated_at',
            budget_periods: 'id, budget_id, start_date, updated_at',
            sync_metadata: 'key',
        })
        .upgrade(async (transaction) => {
            await transaction.table('transactions').clear();
            await transaction.table('budget_periods').clear();
            await transaction.table('sync_metadata').clear();
        });

    // Version 12: the offline page cache (lib/offline), complete Inertia pages
    // of the main views keyed by user, space and URL. Nothing else changes.
    database.version(12).stores({
        transactions: 'id, user_id, account_id, updated_at',
        budgets: 'id, user_id, updated_at',
        budget_categories: 'id, budget_id, updated_at',
        budget_labels: 'id, budget_id, updated_at',
        budget_periods: 'id, budget_id, start_date, updated_at',
        sync_metadata: 'key',
        inertia_pages: 'key, user_id, cached_at',
    });

    return database;
}

export const db = new Proxy({} as WhisperMoneyDB, {
    get(_target, prop) {
        if (!dbInstance) {
            dbInstance = initializeDatabase();
        }
        return dbInstance[prop as keyof WhisperMoneyDB];
    },
});

/**
 * Whether IndexedDB is usable in the current context. Some browsers do not
 * expose the `indexedDB` global at all — Chrome on iOS in certain webviews,
 * private/locked-down modes — so any Dexie operation throws
 * "ReferenceError: Can't find variable: indexedDB" (see PHP-LARAVEL-43). Checked
 * via `globalThis` so referencing the global never throws, and wrapped
 * defensively against exotic throwing getters.
 */
export function isIndexedDbAvailable(): boolean {
    try {
        return (
            typeof globalThis.indexedDB !== 'undefined' &&
            globalThis.indexedDB !== null
        );
    } catch {
        return false;
    }
}

/**
 * Run a Dexie operation, degrading to `fallback` when IndexedDB is unavailable
 * or the operation fails. IndexedDB is only an offline cache here (the API is
 * the source of truth), so a missing or broken store must never crash the app —
 * it just means no local cache. Pass ONLY Dexie work in `operation`; keep API
 * calls outside so they always run. The closure defers `db` access (which lazily
 * opens Dexie) until after the availability check passes.
 */
export async function withDb<T>(
    operation: () => Promise<T>,
    fallback: T,
): Promise<T> {
    if (!isIndexedDbAvailable()) {
        return fallback;
    }

    try {
        return await operation();
    } catch (error) {
        console.debug('IndexedDB operation failed; using fallback', error);

        return fallback;
    }
}
