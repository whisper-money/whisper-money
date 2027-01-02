import { useInMemoryTransactionSource } from '@/hooks/use-in-memory-transaction-source';
import {
    useServerTransactionSource,
    type AppliedFilters,
} from '@/hooks/use-server-transaction-source';
import { type ServerTransaction } from '@/types/transaction';
import { type TransactionTableSource } from '@/types/transaction-table-source';
import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { TransactionTable } from './transaction-table';

vi.mock('@inertiajs/react', () => ({
    router: { visit: vi.fn(), reload: vi.fn() },
    usePage: () => ({
        component: 'transactions/index',
        version: 'v1',
        props: { auth: { user: { currency_code: 'EUR' } } },
    }),
}));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }));
vi.mock('@/components/transactions/responsive-transaction-table', () => ({
    ResponsiveTransactionTable: () => null,
}));
vi.mock('@/components/transactions/bulk-actions-bar', () => ({
    BulkActionsBar: () => null,
}));
vi.mock('@/components/transactions/transaction-filters', () => ({
    TransactionFilters: () => null,
}));
vi.mock('@/components/transactions/transaction-row-dialogs', () => ({
    TransactionRowDialogs: () => null,
}));
vi.mock('@/components/transactions/transaction-delete-dialogs', () => ({
    TransactionDeleteDialogs: () => null,
}));
vi.mock('@/components/transactions/transaction-columns', () => ({
    createTransactionColumns: () => [
        { id: 'description', accessorKey: 'description' },
    ],
}));

const ROWS = ['a', 'b'].map((id) => ({
    id,
    description: id,
    transaction_date: '2026-10-01',
    amount: -100,
    currency_code: 'EUR',
    labels: [],
})) as unknown as ServerTransaction[];

const NO_FILTERS: AppliedFilters = {
    date_from: null,
    date_to: null,
    amount_min: null,
    amount_max: null,
    category_ids: [],
    category_types: [],
    account_ids: [],
    label_ids: [],
    creditor_name: '',
    debtor_name: '',
    category_source: null,
    search: '',
    cashflow_block: null,
};

const PAGES = [0, 1, 2].map((count) => ({
    data: ROWS.slice(0, count),
    next_cursor: null,
    next_page_url: null,
    prev_cursor: null,
    prev_page_url: null,
    per_page: 50,
}));
const NO_DAY_TOTALS = {};
const NO_CATEGORIES: [] = [];

function Table({ source }: { source: TransactionTableSource }) {
    return (
        <TransactionTable
            source={source}
            categories={[]}
            accounts={[]}
            banks={[]}
            labels={[]}
            automationRules={[]}
        />
    );
}

function ServerTable({ count }: { count: number }) {
    return (
        <Table
            source={useServerTransactionSource({
                transactions: PAGES[count],
                dayTotals: NO_DAY_TOTALS,
                appliedFilters: NO_FILTERS,
            })}
        />
    );
}

function InMemoryTable({ count }: { count: number }) {
    return (
        <Table
            source={useInMemoryTransactionSource({
                transactions: PAGES[count].data,
                categories: NO_CATEGORIES,
            })}
        />
    );
}

describe('the count under the transactions table', () => {
    it.each([
        ['server', ServerTable, 1, '1 transaction loaded'],
        ['server', ServerTable, 2, '2 transactions loaded'],
        ['in-memory', InMemoryTable, 1, '1 of 1 transaction total'],
        ['in-memory', InMemoryTable, 2, '2 of 2 transactions total'],
    ])('reads right from the %s source', (_, SourceTable, count, label) => {
        render(<SourceTable count={count} />);

        expect(screen.getByText(label)).toBeTruthy();
    });

    it.each([
        ['server', ServerTable],
        ['in-memory', InMemoryTable],
    ])('is left out with no rows from the %s source', (_, SourceTable) => {
        render(<SourceTable count={0} />);

        expect(screen.queryByText(/transactions? (loaded|total)/)).toBeNull();
    });
});
