import { summary as transactionsSummary } from '@/actions/App/Http/Controllers/Api/TransactionController';
import { index as transactionsIndex } from '@/actions/App/Http/Controllers/TransactionController';
import { useServerDaySummaries } from '@/hooks/use-day-summaries';
import { useReadOnly } from '@/hooks/use-read-only';
import {
    cashflowBlockFromParam,
    withoutDatelessCashflowBlock,
} from '@/lib/cashflow-block';
import {
    isCursorPaginatedResponse,
    type CursorPaginatedResponse,
} from '@/lib/cursor-pagination';
import { normalizeTransaction } from '@/lib/normalize-transaction';
import { isShowingCopy } from '@/lib/offline/install-offline-page-cache';
import { useCopyReplaced, usePageRefreshed } from '@/lib/page-refresh';
import { type ServerDayTotal } from '@/lib/transaction-day-groups';
import { serializeFilters } from '@/lib/transaction-filter-serialization';
import { type CategoryType } from '@/types/category';
import {
    type TransactionFilters as Filters,
    type ServerTransaction,
    type TransactionFilterSummary,
} from '@/types/transaction';
import { type TransactionTableSource } from '@/types/transaction-table-source';
import { toLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import axios from 'axios';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

/** The filters the server applied to the page it served. */
export interface AppliedFilters {
    date_from: string | null;
    date_to: string | null;
    amount_min: number | null;
    amount_max: number | null;
    category_ids: string[];
    category_types: CategoryType[];
    account_ids: string[];
    label_ids: string[];
    creditor_name: string;
    debtor_name: string;
    category_source: string | null;
    search: string;
    cashflow_block: string | null;
}

function serverToClientFilters(applied: AppliedFilters): Filters {
    return {
        dateFrom: applied.date_from ? toLocalDate(applied.date_from) : null,
        dateTo: applied.date_to ? toLocalDate(applied.date_to) : null,
        amountMin: applied.amount_min,
        amountMax: applied.amount_max,
        categoryIds: applied.category_ids,
        categoryTypes: applied.category_types,
        accountIds: applied.account_ids,
        labelIds: applied.label_ids,
        creditorName: applied.creditor_name,
        debtorName: applied.debtor_name,
        searchText: applied.search,
        aiCategorizedOnly: applied.category_source === 'ai',
        cashflowBlock: cashflowBlockFromParam(applied.cashflow_block),
    };
}

/**
 * The filters as the server reads them, in a bulk request's body: the saved
 * filter shape, plus the AI-only toggle no saved filter keeps.
 */
function clientFiltersToBackendFilters(
    filters: Filters,
): Record<string, unknown> {
    const { cashflow_block, ...serialized } = serializeFilters(filters);

    return {
        ...serialized,
        ...(filters.aiCategorizedOnly ? { category_source: 'ai' } : {}),
        ...(cashflow_block ? { cashflow_block } : {}),
    };
}

/** The same filters, as the page's URL query carries them. */
export function clientFiltersToQueryParams(
    filters: Filters,
): Record<string, string> {
    return Object.fromEntries(
        Object.entries(clientFiltersToBackendFilters(filters)).map(
            ([key, value]) => [
                key,
                Array.isArray(value) ? value.join(',') : String(value),
            ],
        ),
    );
}

/** How many transactions the server holds for a filter set, from its summary. */
async function countMatching(
    filters: Filters,
    signal: AbortSignal,
): Promise<number> {
    const { data } = await axios.get<TransactionFilterSummary>(
        transactionsSummary.url({
            query: clientFiltersToQueryParams(filters),
        }),
        { signal },
    );

    return data.count;
}

function onlySearchChanged(next: Filters, current: Filters): boolean {
    return (
        next.searchText !== current.searchText &&
        next.dateFrom === current.dateFrom &&
        next.dateTo === current.dateTo &&
        next.amountMin === current.amountMin &&
        next.amountMax === current.amountMax &&
        JSON.stringify(next.categoryIds) ===
            JSON.stringify(current.categoryIds) &&
        JSON.stringify(next.categoryTypes) ===
            JSON.stringify(current.categoryTypes) &&
        JSON.stringify(next.accountIds) ===
            JSON.stringify(current.accountIds) &&
        JSON.stringify(next.labelIds) === JSON.stringify(current.labelIds) &&
        next.creditorName === current.creditorName &&
        next.debtorName === current.debtorName
    );
}

/**
 * A transactions table the server pages through, newest first: filters live in
 * the URL and every change asks the server again, "load more" fetches the next
 * cursor page without touching the URL, and each day's count and total come
 * from the server, moved only by what the page changed since.
 */
export function useServerTransactionSource({
    transactions: serverTransactions,
    dayTotals: initialDayTotals,
    appliedFilters,
}: {
    transactions: CursorPaginatedResponse<ServerTransaction>;
    dayTotals: Record<string, ServerDayTotal>;
    appliedFilters: AppliedFilters;
}): TransactionTableSource & {
    /** The current query, for an export of exactly these rows. */
    queryParams: Record<string, string>;
} {
    const [allTransactions, setAllTransactions] = useState<ServerTransaction[]>(
        () => serverTransactions.data.map(normalizeTransaction),
    );
    const [nextCursor, setNextCursor] = useState<string | null>(
        serverTransactions.next_cursor,
    );
    // The rows exactly as served, beside the server's count and total of each
    // day they touch: the headers move those figures by local edits only.
    const [served, setServed] = useState(() => ({
        transactions: allTransactions,
        dayTotals: initialDayTotals,
    }));
    const [isLoadingMore, setIsLoadingMore] = useState(false);
    const [isWaitingForFresh, setIsWaitingForFresh] = useState(false);
    const isReadOnly = useReadOnly();
    const [isNavigating, setIsNavigating] = useState(false);
    const [queryKey, setQueryKey] = useState(0);

    const replaceLoadedRows = useCallback((props: Record<string, unknown>) => {
        const txns = props.transactions;

        if (!isCursorPaginatedResponse<ServerTransaction>(txns)) {
            return;
        }

        const rows = txns.data.map(normalizeTransaction);
        setAllTransactions(rows);
        setNextCursor(txns.next_cursor);
        setIsWaitingForFresh(false);
        setServed({
            transactions: rows,
            dayTotals:
                (props.dayTotals as Record<string, ServerDayTotal>) ?? {},
        });
    }, []);

    // None of the copy's rows stay: any of them may have changed since.
    useCopyReplaced(replaceLoadedRows);

    // The fresh first page goes over the rows it covers; the older ones loaded
    // after it stay, as does the cursor that follows them.
    usePageRefreshed((props, wasCopy) => {
        const txns = props.transactions;

        if (wasCopy || !isCursorPaginatedResponse<ServerTransaction>(txns)) {
            return;
        }

        const fresh = txns.data.map(normalizeTransaction);
        const lastCovered = allTransactions.findIndex(
            ({ id }) => id === fresh.at(-1)?.id,
        );

        // More news than a page holds: there would be a gap after it.
        if (lastCovered === -1) {
            replaceLoadedRows(props);

            return;
        }

        const older = allTransactions.slice(lastCovered + 1);
        const olderIds = new Set(older.map(({ id }) => id));
        const dayTotals =
            (props.dayTotals as Record<string, ServerDayTotal>) ?? {};

        setAllTransactions([...fresh, ...older]);
        setServed((previous) => ({
            // A fresh total already counts the edits made to that day's rows.
            transactions: [
                ...fresh,
                ...older.filter((row) => row.transaction_date in dayTotals),
                ...previous.transactions.filter(
                    (row) =>
                        olderIds.has(row.id) &&
                        !(row.transaction_date in dayTotals),
                ),
            ],
            dayTotals: { ...previous.dayTotals, ...dayTotals },
        }));
    });

    // Reset is handled explicitly via onSuccess in navigateWithFilters,
    // and append is handled via onSuccess in loadMore.
    // No useEffect watching serverTransactions — avoids race conditions.

    const [filters, setFilters] = useState<Filters>(() =>
        serverToClientFilters(appliedFilters),
    );

    useEffect(() => {
        setFilters(serverToClientFilters(appliedFilters));
    }, [appliedFilters]);

    const daySummaryOf = useServerDaySummaries({
        dayTotals: served.dayTotals,
        served: served.transactions,
        loaded: allTransactions,
    });

    const searchTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    const navigateWithFilters = useCallback(
        (newFilters: Filters, debounceMs = 0) => {
            if (searchTimerRef.current) {
                clearTimeout(searchTimerRef.current);
            }

            const doNavigate = () => {
                const params = clientFiltersToQueryParams(newFilters);
                setIsNavigating(true);
                setQueryKey((key) => key + 1);
                router.visit(transactionsIndex({ query: params }).url, {
                    preserveScroll: true,
                    preserveState: true,
                    onSuccess: (page) => replaceLoadedRows(page.props),
                    onFinish: () => setIsNavigating(false),
                });
            };

            if (debounceMs > 0) {
                searchTimerRef.current = setTimeout(doNavigate, debounceMs);
            } else {
                doNavigate();
            }
        },
        [replaceLoadedRows],
    );

    const onFiltersChange = useCallback(
        (changedFilters: Filters) => {
            const newFilters = withoutDatelessCashflowBlock(changedFilters);
            setFilters(newFilters);

            // Debounce search, immediate for other filters
            navigateWithFilters(
                newFilters,
                onlySearchChanged(newFilters, filters) ? 300 : 0,
            );
        },
        [filters, navigateWithFilters],
    );

    // Filters set offline never reached the server, nor the URL: ask again once
    // the connection is back, before the refresh of the page loses them.
    useEffect(() => {
        const applyPendingFilters = () => {
            const isPending =
                JSON.stringify(clientFiltersToQueryParams(filters)) !==
                JSON.stringify(
                    clientFiltersToQueryParams(
                        serverToClientFilters(appliedFilters),
                    ),
                );

            if (isPending) {
                navigateWithFilters(filters);
            }
        };

        window.addEventListener('online', applyPendingFilters);

        return () => window.removeEventListener('online', applyPendingFilters);
    }, [filters, appliedFilters, navigateWithFilters]);

    // Refresh the transaction list from the server (resets accumulated pages),
    // and the summary of what the filters match, which an edit can move.
    const reload = useCallback(() => {
        router.reload({
            only: ['transactions', 'dayTotals', 'filterSummary'],
            onSuccess: (page) => replaceLoadedRows(page.props),
        });
    }, [replaceLoadedRows]);

    // Load More with cursor pagination (fetch directly to avoid cursor in URL)
    const { component, version } = usePage();
    const loadMore = useCallback(async () => {
        if (!nextCursor || isLoadingMore || isWaitingForFresh) {
            return;
        }

        // The next page of a copy may not follow the fresh rows on their way:
        // it is asked for once they are here.
        if (isShowingCopy()) {
            setIsWaitingForFresh(true);

            return;
        }

        setIsLoadingMore(true);
        try {
            const params = clientFiltersToQueryParams(filters);
            params.cursor = nextCursor;
            const url = transactionsIndex({ query: params }).url;

            const response = await fetch(url, {
                headers: {
                    'X-Inertia': 'true',
                    'X-Inertia-Version': version ?? '',
                    'X-Inertia-Partial-Data': 'transactions,dayTotals',
                    'X-Inertia-Partial-Component': component,
                    Accept: 'text/html, application/xhtml+xml',
                },
            });

            const json = await response.json();
            const next = json.props.transactions;

            if (!isCursorPaginatedResponse<ServerTransaction>(next)) {
                return;
            }

            const rows = next.data.map(normalizeTransaction);
            setAllTransactions((prev) => [...prev, ...rows]);
            setNextCursor(next.next_cursor);
            // A day already shown keeps the figure it came with: the page's
            // own edits are measured against that one.
            setServed((previous) => ({
                transactions: [...previous.transactions, ...rows],
                dayTotals: { ...json.props.dayTotals, ...previous.dayTotals },
            }));
        } catch (error) {
            console.error('Failed to load more transactions:', error);
        } finally {
            setIsLoadingMore(false);
        }
    }, [
        nextCursor,
        isLoadingMore,
        isWaitingForFresh,
        filters,
        component,
        version,
    ]);

    const matchingFilters = useMemo(
        () => clientFiltersToBackendFilters(filters),
        [filters],
    );

    return {
        rows: allTransactions,
        heldRows: allTransactions,
        setRows: setAllTransactions,
        isLoading: isNavigating,
        filters,
        onFiltersChange,
        daySummaryOf,
        pagination: {
            displayedCount: allTransactions.length,
            rowCountLabel:
                allTransactions.length === 1
                    ? __('1 transaction loaded')
                    : __(':count transactions loaded', {
                          count: allTransactions.length,
                      }),
            hasMore: nextCursor !== null,
            isLoadingMore: isLoadingMore || (isWaitingForFresh && !isReadOnly),
            loadMore,
            loadsOnScroll: true,
        },
        reload,
        refreshRows: reload,
        countMatching,
        queryKey,
        matchingFilters,
        queryParams: clientFiltersToQueryParams(filters),
    };
}
