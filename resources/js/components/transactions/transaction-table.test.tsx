import { type AppTable } from '@/lib/table-features';
import { type ServerTransaction } from '@/types/transaction';
import { type TransactionTableSource } from '@/types/transaction-table-source';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TransactionTable } from './transaction-table';

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));

const viewport = vi.hoisted(() => ({ isMobile: false }));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => viewport.isMobile }));

// The heavy pieces have tests of their own; here they only show what the
// shell hands them.
vi.mock('@/components/transactions/responsive-transaction-table', () => ({
    ResponsiveTransactionTable: ({
        table,
        topRow,
    }: {
        table: AppTable<ServerTransaction>;
        topRow?: React.ReactNode;
    }) => (
        <div data-testid="table">
            {topRow}
            {table.getRowModel().rows.map((row) => (
                <button key={row.id} onClick={() => row.toggleSelected()}>
                    tick {row.id}
                </button>
            ))}
        </div>
    ),
}));
vi.mock('@/components/transactions/bulk-actions-bar', () => ({
    BulkActionsBar: ({ selectedCount }: { selectedCount: number }) => (
        <div data-testid="bulk-bar">{selectedCount} selected</div>
    ),
}));
vi.mock('@/components/transactions/transaction-filters', () => ({
    TransactionFilters: ({
        actions,
        trailing,
    }: {
        actions: React.ReactNode;
        trailing: React.ReactNode;
    }) => (
        <div data-testid="filters">
            <div data-testid="page-toolbar">{actions}</div>
            <div data-testid="filters-trailing">{trailing}</div>
        </div>
    ),
}));
vi.mock('@/components/transactions/transaction-row-dialogs', () => ({
    TransactionRowDialogs: ({
        onRuleApplied,
        onDuplicated,
        onSplitChanged,
    }: {
        onRuleApplied: () => void;
        onDuplicated: () => void;
        onSplitChanged?: () => void;
    }) => (
        <>
            <button onClick={onRuleApplied}>rule applied</button>
            <button onClick={onDuplicated}>duplicated</button>
            <button onClick={onSplitChanged}>split changed</button>
        </>
    ),
}));
vi.mock('@/components/transactions/transaction-delete-dialogs', () => ({
    TransactionDeleteDialogs: () => null,
}));
vi.mock('@/components/transactions/transaction-columns', () => ({
    createTransactionColumns: () => [
        { id: 'description', accessorKey: 'description' },
    ],
}));

const ROWS = [
    { id: 'a', description: 'Coffee', transaction_date: '2026-10-01' },
    { id: 'b', description: 'Bakery', transaction_date: '2026-10-01' },
] as ServerTransaction[];

function source(
    overrides: Partial<TransactionTableSource> = {},
): TransactionTableSource {
    return {
        rows: ROWS,
        heldRows: ROWS,
        setRows: vi.fn(),
        isLoading: false,
        filters: {} as TransactionTableSource['filters'],
        onFiltersChange: vi.fn(),
        daySummaryOf: () => ({ count: 0, total: { status: 'pending' } }),
        pagination: {
            displayedCount: 2,
            rowCountLabel: '2 transactions loaded',
            hasMore: true,
            isLoadingMore: false,
            loadMore: vi.fn(),
            loadsOnScroll: false,
        },
        reload: vi.fn(),
        countMatching: vi.fn().mockResolvedValue(0),
        queryKey: 0,
        ...overrides,
    };
}

function renderTable(tableSource: TransactionTableSource) {
    return render(
        <TransactionTable
            source={tableSource}
            categories={[]}
            accounts={[]}
            banks={[]}
            labels={[]}
            automationRules={[]}
            renderToolbar={({ columnPicker, clearSelection }) => (
                <>
                    <button onClick={clearSelection}>clear selection</button>
                    {columnPicker}
                </>
            )}
            topRow={<p>banner</p>}
            footerActions={<a href="/elsewhere">elsewhere</a>}
        />,
    );
}

describe('TransactionTable', () => {
    let observe: ReturnType<typeof vi.fn>;

    beforeEach(() => {
        observe = vi.fn();
        vi.stubGlobal(
            'IntersectionObserver',
            vi.fn(function () {
                return { observe, disconnect: vi.fn() };
            }),
        );
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        viewport.isMobile = false;
    });

    it('draws the source rows, the page toolbar, banner and footer', () => {
        renderTable(source());

        expect(screen.getByText('clear selection')).toBeTruthy();
        expect(screen.getByRole('button', { name: /columns/i })).toBeTruthy();
        expect(screen.getByText('banner')).toBeTruthy();
        expect(screen.getByText('tick a')).toBeTruthy();
        expect(screen.getByText('2 transactions loaded')).toBeTruthy();
        expect(screen.getByText('elsewhere')).toBeTruthy();
    });

    it('closes the filters toolbar with the column picker on desktop', () => {
        renderTable(source());

        expect(
            within(screen.getByTestId('filters-trailing')).getByRole('button', {
                name: /columns/i,
            }),
        ).toBeTruthy();
        expect(
            within(screen.getByTestId('page-toolbar')).queryByRole('button', {
                name: /columns/i,
            }),
        ).toBeNull();
    });

    it('hands the column picker to the page toolbar on a phone', () => {
        viewport.isMobile = true;
        renderTable(source());

        expect(
            within(screen.getByTestId('page-toolbar')).getByRole('button', {
                name: /columns/i,
            }),
        ).toBeTruthy();
        expect(screen.getByTestId('filters-trailing').textContent).toBe('');
    });

    it('draws the skeleton while the source loads', () => {
        renderTable(source({ isLoading: true }));

        expect(screen.queryByTestId('table')).toBeNull();
        expect(screen.queryByText('Load more')).toBeNull();
    });

    it('drops the ticked rows when the source starts a new query', () => {
        const first = source();
        const { rerender } = renderTable(first);

        fireEvent.click(screen.getByText('tick a'));
        expect(screen.getByTestId('bulk-bar').textContent).toBe('1 selected');

        rerender(
            <TransactionTable
                source={{ ...first, queryKey: 1 }}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                automationRules={[]}
                renderToolbar={() => null}
            />,
        );

        expect(screen.getByTestId('bulk-bar').textContent).toBe('0 selected');
    });

    it('leaves the filters out with hideFilters, and needs no toolbar', () => {
        render(
            <TransactionTable
                source={source()}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                automationRules={[]}
                hideFilters
            />,
        );

        expect(screen.queryByTestId('filters')).toBeNull();
        expect(screen.queryByRole('button', { name: /columns/i })).toBeNull();
        expect(screen.getByText('tick a')).toBeTruthy();
    });

    it('says how many rows are ticked, and draws its bar in the page layout when asked', () => {
        const onSelectionChange = vi.fn();
        const layout = document.createElement('div');
        layout.dataset.slot = 'sidebar-wrapper';
        document.body.append(layout);

        const { container } = render(
            <TransactionTable
                source={source()}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                automationRules={[]}
                hideFilters
                portalBulkActionsBar
                onSelectionChange={onSelectionChange}
            />,
        );

        fireEvent.click(screen.getByText('tick a'));

        expect(onSelectionChange).toHaveBeenLastCalledWith(1);
        expect(within(layout).getByTestId('bulk-bar')).toBeTruthy();
        expect(within(container).queryByTestId('bulk-bar')).toBeNull();
        layout.remove();
    });

    it('lets the toolbar clear the ticked rows', () => {
        renderTable(source());

        fireEvent.click(screen.getByText('tick b'));
        act(() => fireEvent.click(screen.getByText('clear selection')));

        expect(screen.getByTestId('bulk-bar').textContent).toBe('0 selected');
    });

    it('loads more by itself only when the source pages that way', () => {
        const loadMore = vi.fn();
        const onScroll = source();
        onScroll.pagination = {
            ...onScroll.pagination,
            loadMore,
            loadsOnScroll: true,
        };

        const { unmount } = renderTable(source());
        expect(observe).not.toHaveBeenCalled();
        unmount();

        renderTable(onScroll);
        expect(observe).toHaveBeenCalledOnce();

        fireEvent.click(screen.getByText('Load more'));
        expect(loadMore).toHaveBeenCalledOnce();
    });

    it('fetches the rows again once a rule is applied to existing transactions', () => {
        const refreshRows = vi.fn();
        const reload = vi.fn();
        renderTable(source({ refreshRows, reload }));

        fireEvent.click(screen.getByText('rule applied'));

        expect(refreshRows).toHaveBeenCalledOnce();
        expect(reload).not.toHaveBeenCalled();
    });

    it('fetches the source rows again once a row is duplicated, never the whole page', () => {
        const reload = vi.fn();
        const pageReload = vi.fn();
        vi.stubGlobal('location', { ...window.location, reload: pageReload });
        renderTable(source({ reload }));

        fireEvent.click(screen.getByText('duplicated'));

        expect(reload).toHaveBeenCalledOnce();
        expect(pageReload).not.toHaveBeenCalled();
    });

    it('asks the server for the rows again after a split only when the source pages from it', () => {
        const refreshRows = vi.fn();
        const reload = vi.fn();
        const pageReload = vi.fn();
        vi.stubGlobal('location', { ...window.location, reload: pageReload });
        const { unmount } = renderTable(source({ refreshRows, reload }));

        fireEvent.click(screen.getByText('split changed'));

        expect(refreshRows).toHaveBeenCalledOnce();
        unmount();

        // Rows held in memory were already swapped in place; a budget's
        // would only come back once a queued job has linked the parts.
        renderTable(source({ reload }));
        fireEvent.click(screen.getByText('split changed'));

        expect(reload).not.toHaveBeenCalled();
        expect(pageReload).not.toHaveBeenCalled();
    });

    it('reloads the rows a source holds in memory once a rule is applied', () => {
        const reload = vi.fn();
        renderTable(source({ reload }));

        fireEvent.click(screen.getByText('rule applied'));

        expect(reload).toHaveBeenCalledOnce();
    });
});
