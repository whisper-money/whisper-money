import { ComparedChange } from '@/components/cashflow/compared-change';
import { WholeAmount } from '@/components/cashflow/summary-card-parts';
import { Badge } from '@/components/ui/badge';
import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
} from '@/components/ui/card';
import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import { Skeleton } from '@/components/ui/skeleton';
import {
    StatTile,
    StatTileLabel,
    StatTileSkeleton,
    StatTileTrend,
    StatTileValue,
} from '@/components/ui/stat-tile';
import {
    fetchComparedChildren,
    useComparedBreakdown,
} from '@/hooks/use-cashflow-comparison';
import {
    type BreakdownItem,
    CashflowSummary,
    breakdownRowKey as rowKey,
} from '@/hooks/use-cashflow-data';
import {
    type ExpandableCategories,
    useExpandableCategories,
} from '@/hooks/use-expandable-categories';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { type DateRange, rangeQuery } from '@/lib/cashflow-view';
import { chartRoleColors } from '@/lib/chart-colors';
import { cn } from '@/lib/utils';
import { type Category } from '@/types/category';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { ChevronDown, ChevronRight, Loader2 } from 'lucide-react';
import {
    type CSSProperties,
    type ReactNode,
    useCallback,
    useEffect,
} from 'react';

interface CashflowComparisonProps {
    range: DateRange;
    rangeLabel: string;
    previousLabel: string;
    summary: { current: CashflowSummary; previous: CashflowSummary };
    summaryLoading: boolean;
    currency: string;
    isolatedCategoryId: string | null;
    onIsolate: (categoryId: string | null) => void;
    /** The isolated category's one-line answer, between the totals and the table. */
    answer?: ReactNode;
}

/**
 * The page with "Compare with previous period" on: income, expenses and net
 * against the period before, then every expense category with both periods
 * side by side. A row isolates its category across the page.
 */
export function CashflowComparison({
    range,
    rangeLabel,
    previousLabel,
    summary,
    summaryLoading,
    currency,
    isolatedCategoryId,
    onIsolate,
    answer,
}: CashflowComparisonProps) {
    return (
        <div className="flex flex-col gap-6">
            <ComparedTotals
                summary={summary}
                loading={summaryLoading}
                currency={currency}
                previousLabel={previousLabel}
            />
            {answer}
            <ComparedCategories
                range={range}
                rangeLabel={rangeLabel}
                previousLabel={previousLabel}
                currency={currency}
                isolatedCategoryId={isolatedCategoryId}
                onIsolate={onIsolate}
            />
        </div>
    );
}

const TOTALS = [
    { key: 'income', label: 'Income', riseIsFavorable: true },
    { key: 'expense', label: 'Expenses', riseIsFavorable: false },
    { key: 'net', label: 'Net Cashflow', riseIsFavorable: true },
] as const;

function ComparedTotals({
    summary,
    loading,
    currency,
    previousLabel,
}: {
    summary: { current: CashflowSummary; previous: CashflowSummary };
    loading: boolean;
    currency: string;
    previousLabel: string;
}) {
    const { formatAmount } = useFormatAmount();

    return (
        <div className="grid gap-4 sm:grid-cols-3">
            {TOTALS.map(({ key, label, riseIsFavorable }) =>
                loading ? (
                    <StatTileSkeleton
                        key={key}
                        variant="muted"
                        size="lg"
                        withTrend
                    />
                ) : (
                    <StatTile key={key} variant="muted" size="lg">
                        <StatTileLabel>{__(label)}</StatTileLabel>
                        <StatTileValue>
                            <WholeAmount
                                amountInCents={summary.current[key]}
                                currencyCode={currency}
                            />
                        </StatTileValue>
                        <StatTileTrend className="flex-row flex-wrap items-center gap-x-1.5">
                            <ComparedChange
                                current={summary.current[key]}
                                previous={summary.previous[key]}
                                currency={currency}
                                riseIsFavorable={riseIsFavorable}
                            />
                            <span className="text-muted-foreground">
                                {__('vs :amount in :period', {
                                    amount: formatAmount(
                                        summary.previous[key],
                                        currency,
                                        { fractionDigits: 0 },
                                    ),
                                    period: previousLabel,
                                })}
                            </span>
                        </StatTileTrend>
                    </StatTile>
                ),
            )}
        </div>
    );
}

const ROW_GRID =
    'grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 md:grid-cols-[minmax(9rem,1.3fr)_minmax(6rem,2fr)_6rem_6rem_10rem]';

function ComparedCategories({
    range,
    rangeLabel,
    previousLabel,
    currency,
    isolatedCategoryId,
    onIsolate,
}: Omit<CashflowComparisonProps, 'summary' | 'summaryLoading' | 'answer'>) {
    const { data, isLoading, hasError } = useComparedBreakdown(range);
    const fetchChildren = useCallback(
        async (parentId: string) =>
            (await fetchComparedChildren(range, parentId)).data,
        [range],
    );
    const expandable = useExpandableCategories<BreakdownItem>(
        fetchChildren,
        `${rangeQuery(range).from}:${rangeQuery(range).to}`,
    );
    const rows = data?.data ?? [];
    useRevealIsolated(expandable, isolatedCategoryId, data !== null);
    const scale = Math.max(
        1,
        ...rows.map((row) => Math.max(row.amount, row.previous_amount)),
    );

    return (
        <Card>
            <CardHeader className="flex flex-col gap-3 md:flex-row md:items-start md:justify-between">
                <div className="flex flex-col gap-1">
                    <CardTitle className="text-base">
                        {__('Expenses by category')}
                    </CardTitle>
                    <CardDescription>
                        {__(
                            'Click a subcategory to isolate it in every chart on this page.',
                        )}
                    </CardDescription>
                </div>
                <div className="flex flex-col gap-1 text-xs text-muted-foreground">
                    <LegendItem
                        swatchStyle={{
                            backgroundColor:
                                chartRoleColors.cashflowExpenseColor,
                        }}
                        label={rangeLabel}
                    />
                    <LegendItem
                        swatchClassName="bg-muted-foreground/35"
                        label={__(':period (previous period)', {
                            period: previousLabel,
                        })}
                    />
                </div>
            </CardHeader>
            <CardContent>
                {isLoading ? (
                    <div className="flex flex-col gap-3">
                        {[0, 1, 2, 3].map((index) => (
                            <Skeleton key={index} className="h-8 w-full" />
                        ))}
                    </div>
                ) : hasError ? (
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__(
                                'We could not load these figures. Try again in a moment.',
                            )}
                        </EmptyStateDescription>
                    </EmptyState>
                ) : rows.length === 0 ? (
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__('No expenses in either period')}
                        </EmptyStateDescription>
                    </EmptyState>
                ) : (
                    <div role="table" className="flex flex-col">
                        <div
                            role="row"
                            className={cn(
                                ROW_GRID,
                                'hidden border-b pb-2 text-xs text-muted-foreground md:grid',
                            )}
                        >
                            <span role="columnheader">{__('Category')}</span>
                            <span role="columnheader" />
                            <span role="columnheader" className="text-right">
                                {__('This period')}
                            </span>
                            <span role="columnheader" className="text-right">
                                {__('Previous period')}
                            </span>
                            <span role="columnheader" className="text-right">
                                {__('Difference')}
                            </span>
                        </div>
                        {rows.map((row) => (
                            <ComparedCategoryRows
                                key={rowKey(row)}
                                row={row}
                                depth={0}
                                scale={scale}
                                currency={currency}
                                expandable={expandable}
                                isolatedCategoryId={isolatedCategoryId}
                                onIsolate={onIsolate}
                            />
                        ))}
                    </div>
                )}
            </CardContent>
        </Card>
    );
}

/**
 * Opens the parents of the isolated category, so its row (and its "Isolated"
 * badge) is on screen when the page opens on a shared link.
 */
function useRevealIsolated(
    expandable: ExpandableCategories<BreakdownItem>,
    isolatedCategoryId: string | null,
    rowsLoaded: boolean,
) {
    const categories = (usePage().props.categories as Category[]) ?? [];
    const parentOf = new Map(
        categories.map((category) => [category.id, category.parent_id]),
    );
    const ancestors: string[] = [];
    let parentId = isolatedCategoryId ? parentOf.get(isolatedCategoryId) : null;

    while (parentId && !ancestors.includes(parentId)) {
        ancestors.unshift(parentId);
        parentId = parentOf.get(parentId);
    }

    const ancestorsKey = ancestors.join(',');

    useEffect(() => {
        if (!rowsLoaded) {
            return;
        }

        ancestorsKey
            .split(',')
            .filter((id) => id && !expandable.isExpanded(id))
            .forEach((id) => expandable.toggle(id));
        // Only when the isolated category or the rows change: re-running on
        // every expand would reopen a parent the user just closed.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [ancestorsKey, rowsLoaded]);
}

function LegendItem({
    label,
    swatchClassName,
    swatchStyle,
}: {
    label: string;
    swatchClassName?: string;
    swatchStyle?: CSSProperties;
}) {
    return (
        <span className="inline-flex items-center gap-1.5">
            <span
                className={cn('size-2.5 rounded-sm', swatchClassName)}
                style={swatchStyle}
                aria-hidden="true"
            />
            {label}
        </span>
    );
}

interface ComparedCategoryRowsProps {
    row: BreakdownItem;
    depth: number;
    scale: number;
    currency: string;
    expandable: ExpandableCategories<BreakdownItem>;
    isolatedCategoryId: string | null;
    onIsolate: (categoryId: string | null) => void;
}

/** One category's row, and its subcategories' rows while it is expanded. */
function ComparedCategoryRows({
    row,
    depth,
    scale,
    currency,
    expandable,
    isolatedCategoryId,
    onIsolate,
}: ComparedCategoryRowsProps) {
    const id = row.category_id;
    const canExpand = Boolean(id && row.has_children && !row.is_direct);
    const expanded = canExpand && expandable.isExpanded(id!);
    const isolated = id !== null && !row.is_direct && id === isolatedCategoryId;
    const name = row.category?.name ?? __('Uncategorized');

    return (
        <>
            <div
                role="row"
                data-testid="compared-category-row"
                className={cn(
                    ROW_GRID,
                    'border-b py-2.5 last:border-b-0',
                    isolated && 'rounded-md bg-muted/60',
                )}
            >
                <div
                    role="cell"
                    className="order-1 flex min-w-0 items-center gap-1.5 md:order-none"
                    style={{ paddingLeft: `${depth * 1.25}rem` }}
                >
                    {canExpand ? (
                        <button
                            type="button"
                            onClick={() => expandable.toggle(id!)}
                            aria-expanded={expanded}
                            aria-label={
                                expanded
                                    ? __('Hide subcategories')
                                    : __('Show subcategories')
                            }
                            className="flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground"
                        >
                            {expandable.isLoading(id!) ? (
                                <Loader2 className="size-3.5 animate-spin" />
                            ) : expanded ? (
                                <ChevronDown className="size-3.5" />
                            ) : (
                                <ChevronRight className="size-3.5" />
                            )}
                        </button>
                    ) : (
                        <span className="size-6 shrink-0" />
                    )}
                    {id && !row.is_direct ? (
                        <button
                            type="button"
                            onClick={() => onIsolate(isolated ? null : id)}
                            aria-pressed={isolated}
                            className="min-w-0 truncate text-left text-sm font-medium hover:underline"
                        >
                            {name}
                        </button>
                    ) : (
                        <span className="min-w-0 truncate text-sm font-medium">
                            {name}
                        </span>
                    )}
                    {isolated && (
                        <Badge variant="secondary" className="shrink-0">
                            {__('Isolated')}
                        </Badge>
                    )}
                </div>
                <ComparedBars row={row} scale={scale} />
                <div
                    role="cell"
                    className="order-4 col-span-2 text-xs text-muted-foreground tabular-nums md:hidden"
                >
                    <WholeAmount
                        amountInCents={row.amount}
                        currencyCode={currency}
                        className="text-foreground"
                    />
                    <span aria-hidden="true"> · </span>
                    {__('Previous period')}:{' '}
                    <WholeAmount
                        amountInCents={row.previous_amount}
                        currencyCode={currency}
                    />
                </div>
                <div
                    role="cell"
                    className="hidden text-right text-sm tabular-nums md:block"
                >
                    <WholeAmount
                        amountInCents={row.amount}
                        currencyCode={currency}
                    />
                </div>
                <div
                    role="cell"
                    className="hidden text-right text-sm text-muted-foreground tabular-nums md:block"
                >
                    <WholeAmount
                        amountInCents={row.previous_amount}
                        currencyCode={currency}
                    />
                </div>
                <div
                    role="cell"
                    className="order-2 text-right text-xs md:order-none md:text-sm"
                >
                    <ComparedChange
                        current={row.amount}
                        previous={row.previous_amount}
                        currency={currency}
                        riseIsFavorable={false}
                        withAmount
                    />
                </div>
            </div>
            {expanded &&
                expandable
                    .getChildren(id!)
                    .map((child) => (
                        <ComparedCategoryRows
                            key={rowKey(child)}
                            row={child}
                            depth={depth + 1}
                            scale={scale}
                            currency={currency}
                            expandable={expandable}
                            isolatedCategoryId={isolatedCategoryId}
                            onIsolate={onIsolate}
                        />
                    ))}
        </>
    );
}

/** This period's bar over the previous one's, on the table's common scale. */
function ComparedBars({ row, scale }: { row: BreakdownItem; scale: number }) {
    // A refund can net a category below zero; a bar cannot be drawn backwards.
    const width = (amount: number) =>
        `${Math.max(0, Math.min(100, (amount / scale) * 100))}%`;

    return (
        <div
            role="cell"
            aria-hidden="true"
            className="order-3 col-span-2 flex flex-col gap-1 md:order-none md:col-span-1"
        >
            <div
                className="h-2 rounded-full"
                style={{
                    width: width(row.amount),
                    backgroundColor: chartRoleColors.cashflowExpenseColor,
                }}
            />
            <div
                className="h-2 rounded-full bg-muted-foreground/35"
                style={{ width: width(row.previous_amount) }}
            />
        </div>
    );
}
