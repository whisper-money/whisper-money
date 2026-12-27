import {
    breakdown as cashflowBreakdown,
    category as cashflowCategory,
} from '@/actions/App/Http/Controllers/Api/CashflowAnalyticsController';
import { type BreakdownData } from '@/hooks/use-cashflow-data';
import {
    type JsonResource,
    useJsonResources,
} from '@/hooks/use-json-resources';
import { type DateRange, rangeQuery } from '@/lib/cashflow-view';
import { fetchJson } from '@/lib/fetch-json';

/** A `YYYY-MM-DD` range as the server sends it. */
export interface DateStringRange {
    from: string;
    to: string;
}

/**
 * The expense breakdown of a compared period: every category with money in
 * either period, and which range "previous" was.
 */
export type ComparedBreakdown = BreakdownData & {
    previous_period: DateStringRange;
};

/** One category, subcategories included, against the period before. */
export interface IsolatedCategoryComparison {
    category_id: string;
    name: string;
    amount: number;
    previous_amount: number;
    transactions_count: number;
    previous_period: DateStringRange;
}

/** {@link useJsonResources} for a single URL, or none. */
function useJsonResource<T>(url: string | null): JsonResource<T> {
    const { data, isLoading, hasError } = useJsonResources<[T]>(
        url === null ? [] : [url],
    );

    return { data: data?.[0] ?? null, isLoading, hasError };
}

/** Each expense category in `range` next to the period before. */
export function useComparedBreakdown(
    range: DateRange,
): JsonResource<ComparedBreakdown> {
    return useJsonResource<ComparedBreakdown>(
        cashflowBreakdown.url({
            query: { ...rangeQuery(range), type: 'expense', compare: 1 },
        }),
    );
}

/** The isolated category in `range` next to the period before, if any. */
export function useIsolatedCategory(
    range: DateRange,
    categoryId: string | null,
): JsonResource<IsolatedCategoryComparison> {
    return useJsonResource<IsolatedCategoryComparison>(
        categoryId
            ? cashflowCategory.url({
                  query: { ...rangeQuery(range), category_id: categoryId },
              })
            : null,
    );
}

/** The children of an expense category in a compared period. */
export function fetchComparedChildren(
    range: DateRange,
    parentId: string,
): Promise<ComparedBreakdown> {
    return fetchJson<ComparedBreakdown>(
        cashflowBreakdown.url({
            query: {
                ...rangeQuery(range),
                type: 'expense',
                compare: 1,
                parent: parentId,
            },
        }),
    );
}
