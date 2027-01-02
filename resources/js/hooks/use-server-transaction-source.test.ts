import { type CursorPaginatedResponse } from '@/lib/cursor-pagination';
import {
    announceCopyReplaced,
    announcePageRefreshed,
} from '@/lib/page-refresh';
import {
    type ServerTransaction,
    type TransactionFilters,
} from '@/types/transaction';
import type { PageProps } from '@inertiajs/core';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    clientFiltersToQueryParams,
    useServerTransactionSource,
    type AppliedFilters,
} from './use-server-transaction-source';

const { visit, reload, get, isShowingCopy } = vi.hoisted(() => ({
    isShowingCopy: vi.fn(() => false),
    visit: vi.fn(),
    reload: vi.fn(),
    get: vi.fn(),
}));

vi.mock('@/lib/offline/install-offline-page-cache', () => ({ isShowingCopy }));

vi.mock('axios', () => ({ default: { get } }));

vi.mock('@/actions/App/Http/Controllers/Api/TransactionController', () => ({
    summary: {
        url: ({ query }: { query: Record<string, string> }) =>
            `/api/transactions/summary?${new URLSearchParams(query)}`,
    },
}));

vi.mock('@inertiajs/react', () => ({
    router: { visit, reload },
    usePage: () => ({
        component: 'transactions/index',
        version: 'v1',
        props: { auth: { user: { currency_code: 'EUR' } } },
    }),
}));

vi.mock('@/actions/App/Http/Controllers/TransactionController', () => ({
    index: ({ query }: { query: Record<string, string> }) => ({
        url: `/transactions?${new URLSearchParams(query)}`,
    }),
}));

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

function row(id: string, transaction_date = '2026-10-01'): ServerTransaction {
    return {
        id,
        transaction_date: `${transaction_date}T00:00:00.000000Z`,
        amount: -100,
        currency_code: 'EUR',
        labels: [{ id: 'label' }],
        account: { bank: { id: 'bank' } },
    } as unknown as ServerTransaction;
}

function page(
    rows: ServerTransaction[],
    next_cursor: string | null,
): CursorPaginatedResponse<ServerTransaction> {
    return {
        data: rows,
        next_cursor,
        next_page_url: null,
        prev_cursor: null,
        prev_page_url: null,
        per_page: 50,
    };
}

function renderSource(nextCursor: string | null = 'cursor-2') {
    const appliedFilters = { ...NO_FILTERS };
    const transactions = page([row('a')], nextCursor);
    const dayTotals = { '2026-10-01': { count: 4, total: -400 } };

    return renderHook(() =>
        useServerTransactionSource({
            transactions,
            dayTotals,
            appliedFilters,
        }),
    );
}

describe('clientFiltersToQueryParams', () => {
    it('writes only the filters in use', () => {
        const filters = {
            dateFrom: new Date(2026, 9, 1),
            dateTo: null,
            amountMin: 0,
            amountMax: null,
            categoryIds: ['food', 'fuel'],
            categoryTypes: ['expense', 'savings'],
            accountIds: [],
            labelIds: [],
            creditorName: '',
            debtorName: '',
            searchText: 'coffee',
            aiCategorizedOnly: true,
        } as TransactionFilters;

        expect(clientFiltersToQueryParams(filters)).toEqual({
            date_from: '2026-10-01',
            amount_min: '0',
            category_ids: 'food,fuel',
            category_types: 'expense,savings',
            search: 'coffee',
            category_source: 'ai',
        });
    });
});

describe('useServerTransactionSource', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.clearAllMocks();
    });

    afterEach(() => vi.useRealTimers());

    it('serves the rows trimmed to their day, with labels as ids too', () => {
        const { result } = renderSource();

        expect(result.current.rows[0]).toMatchObject({
            transaction_date: '2026-10-01',
            label_ids: ['label'],
            bank: { id: 'bank' },
        });
        expect(result.current.pagination).toMatchObject({
            displayedCount: 1,
            hasMore: true,
            loadsOnScroll: true,
        });
        expect(result.current.daySummaryOf('2026-10-01')).toEqual({
            count: 4,
            total: { status: 'ready', amount: -400 },
        });
    });

    it('asks the server again on a new filter and starts a new query', () => {
        const { result } = renderSource();

        act(() =>
            result.current.onFiltersChange({
                ...result.current.filters,
                aiCategorizedOnly: true,
            }),
        );

        expect(visit).toHaveBeenCalledWith(
            '/transactions?category_source=ai',
            expect.objectContaining({ preserveState: true }),
        );
        expect(result.current.isLoading).toBe(true);
        expect(result.current.queryKey).toBe(1);
    });

    it('asks again for the filters set offline once the connection is back', () => {
        const { result } = renderSource();

        window.dispatchEvent(new Event('online'));
        expect(visit).not.toHaveBeenCalled();

        act(() =>
            result.current.onFiltersChange({
                ...result.current.filters,
                aiCategorizedOnly: true,
            }),
        );
        visit.mockClear();
        act(() => void window.dispatchEvent(new Event('online')));

        expect(visit).toHaveBeenCalledExactlyOnceWith(
            '/transactions?category_source=ai',
            expect.objectContaining({ preserveState: true }),
        );
    });

    it('waits for a pause in typing before searching', () => {
        const { result } = renderSource();

        act(() =>
            result.current.onFiltersChange({
                ...result.current.filters,
                searchText: 'cof',
            }),
        );
        expect(visit).not.toHaveBeenCalled();

        act(() => vi.advanceTimersByTime(300));

        expect(visit).toHaveBeenCalledOnce();
        expect(visit.mock.calls[0][0]).toBe('/transactions?search=cof');
    });

    it('appends the next page and keeps the figure of a day already shown', async () => {
        vi.useRealTimers();
        const fetchMock = vi.fn().mockResolvedValue({
            json: async () => ({
                props: {
                    transactions: page(
                        [row('b'), row('c', '2026-09-30')],
                        null,
                    ),
                    dayTotals: {
                        '2026-10-01': { count: 99, total: -9900 },
                        '2026-09-30': { count: 1, total: -100 },
                    },
                },
            }),
        });
        vi.stubGlobal('fetch', fetchMock);
        const { result } = renderSource();

        await act(() => result.current.pagination.loadMore());

        expect(fetchMock.mock.calls[0][0]).toBe(
            '/transactions?cursor=cursor-2',
        );
        expect(result.current.rows.map((loaded) => loaded.id)).toEqual([
            'a',
            'b',
            'c',
        ]);
        expect(result.current.pagination.hasMore).toBe(false);
        // The server's 4 already counted the row the next page brings; the
        // later page's 99 for the same day must not replace it.
        expect(result.current.daySummaryOf('2026-10-01').count).toBe(4);
        expect(result.current.daySummaryOf('2026-09-30').count).toBe(1);
        vi.unstubAllGlobals();
    });

    it('reloads only the rows, the day totals and the filter summary', () => {
        const { result } = renderSource();

        act(() => result.current.reload());

        expect(reload).toHaveBeenCalledWith(
            expect.objectContaining({
                only: ['transactions', 'dayTotals', 'filterSummary'],
            }),
        );
    });

    it('counts a filter set from the summary, without visiting', async () => {
        get.mockResolvedValue({ data: { count: 21 } });
        const { result } = renderSource();
        const signal = new AbortController().signal;

        await expect(
            result.current.countMatching(
                {
                    ...result.current.filters,
                    categoryIds: ['food', 'home'],
                    aiCategorizedOnly: true,
                },
                signal,
            ),
        ).resolves.toBe(21);

        expect(get).toHaveBeenCalledWith(
            '/api/transactions/summary?category_ids=food%2Chome&category_source=ai',
            { signal },
        );
        expect(visit).not.toHaveBeenCalled();
    });

    it('asks for more rows of a stored copy only once the fresh ones are here', async () => {
        vi.useRealTimers();
        const fetchMock = vi.fn().mockResolvedValue({
            json: async () => ({
                props: {
                    transactions: page([row('c')], null),
                    dayTotals: {},
                },
            }),
        });
        vi.stubGlobal('fetch', fetchMock);
        isShowingCopy.mockReturnValue(true);
        const { result } = renderSource('cursor-of-the-copy');

        await act(async () => result.current.pagination.loadMore());
        expect(fetchMock).not.toHaveBeenCalled();
        expect(result.current.pagination.isLoadingMore).toBe(true);

        isShowingCopy.mockReturnValue(false);
        act(() =>
            announceCopyReplaced({
                transactions: page([row('b')], 'fresh-cursor'),
                dayTotals: { '2026-10-01': { count: 1, total: -100 } },
            } as unknown as PageProps),
        );
        // Without the copy's row, which may be gone.
        expect(result.current.rows.map(({ id }) => id)).toEqual(['b']);
        expect(result.current.daySummaryOf('2026-10-01').count).toBe(1);
        expect(result.current.pagination.isLoadingMore).toBe(false);

        await act(async () => result.current.pagination.loadMore());
        expect(fetchMock.mock.calls[0][0]).toBe(
            '/transactions?cursor=fresh-cursor',
        );
        expect(result.current.rows.map(({ id }) => id)).toEqual(['b', 'c']);
        vi.unstubAllGlobals();
    });

    it('takes the rows of a page refreshed under it, keeping the older ones loaded', async () => {
        const refreshed = {
            transactions: page([row('new'), row('a')], 'cursor-2'),
            dayTotals: { '2026-10-01': { count: 5, total: -500 } },
        } as unknown as PageProps;
        const { result } = renderSource();

        act(() => announcePageRefreshed(refreshed));
        expect(result.current.rows.map(({ id }) => id)).toEqual(['new', 'a']);

        vi.stubGlobal(
            'fetch',
            vi.fn().mockResolvedValue({
                json: async () => ({
                    props: {
                        transactions: page([row('b')], null),
                        dayTotals: {},
                    },
                }),
            }),
        );
        await act(async () => result.current.pagination.loadMore());
        act(() =>
            announcePageRefreshed({
                ...refreshed,
                transactions: page([row('newer'), row('new')], 'cursor-3'),
            } as unknown as PageProps),
        );

        expect(result.current.rows.map(({ id }) => id)).toEqual([
            'newer',
            'new',
            'a',
            'b',
        ]);
    });
});
