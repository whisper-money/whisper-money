import { AmountDisplay } from '@/components/ui/amount-display';
import { Skeleton } from '@/components/ui/skeleton';
import {
    StatTile,
    StatTileLabel,
    StatTileTrend,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { PHONE_INSET } from '@/lib/compact-list-style';
import { cn } from '@/lib/utils';
import {
    type TransactionFilterPreviousPeriod as PreviousPeriod,
    type TransactionFilterSummary as Summary,
    type TransactionFilters,
} from '@/types/transaction';
import { formatDayRange } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { formatPercent } from '@/utils/percent';
import { ArrowDown, ArrowUp, ChevronRight } from 'lucide-react';
import { useState } from 'react';
import { TransactionAnalysisDrawer } from './transaction-analysis-drawer';

interface TransactionFilterSummaryProps {
    /** Undefined while the server is still adding it up. */
    summary: Summary | undefined;
    filters: TransactionFilters;
    /** The active filters in a few words, for the phone's caption. */
    filterDescription: string[];
}

/** Bars the phone's analysis row draws; the desktop button draws the whole trend. */
const PHONE_TREND_BARS = 5;

/** Three figures and the wider analysis button, for the card and its skeleton. */
const DESKTOP_GRID =
    'grid grid-cols-[repeat(3,minmax(0,1fr))_minmax(0,1.25fr)] rounded-xl';

/**
 * What a filtered list adds up to (how many rows, their total and average)
 * and the way into the analysis of those same filters. One card of four cells
 * on desktop; a caption, the total and the average over a full-width analysis
 * row on a phone. With a date range, each figure also reads against the
 * period of the same length just before it.
 */
export function TransactionFilterSummary({
    summary,
    filters,
    filterDescription,
}: TransactionFilterSummaryProps) {
    const isMobile = useIsMobile();
    const [analysisOpen, setAnalysisOpen] = useState(false);

    if (summary === undefined) {
        return (
            <TransactionFilterSummarySkeleton
                isMobile={isMobile}
                withComparison={Boolean(filters.dateFrom && filters.dateTo)}
            />
        );
    }

    const openAnalysis = () => setAnalysisOpen(true);

    return (
        <>
            {isMobile ? (
                <PhoneSummary
                    summary={summary}
                    filterDescription={filterDescription}
                    onOpenAnalysis={openAnalysis}
                />
            ) : (
                <DesktopSummary
                    summary={summary}
                    onOpenAnalysis={openAnalysis}
                />
            )}

            <TransactionAnalysisDrawer
                open={analysisOpen}
                onOpenChange={setAnalysisOpen}
                filters={filters}
            />
        </>
    );
}

interface SummaryLayoutProps {
    summary: Summary;
    onOpenAnalysis: () => void;
}

function DesktopSummary({ summary, onOpenAnalysis }: SummaryLayoutProps) {
    const { previous } = summary;

    return (
        <section
            aria-label={__('Filter summary')}
            className="flex flex-col overflow-hidden rounded-xl border bg-card"
        >
            <div className={DESKTOP_GRID}>
                <SummaryCell
                    label={__('Transactions')}
                    comparison={
                        previous &&
                        __(':count in previous period', {
                            count: previous.count,
                        })
                    }
                >
                    {summary.count}
                </SummaryCell>
                <SummaryCell
                    label={totalLabel(summary.kind)}
                    comparison={
                        previous && (
                            <TotalChange
                                summary={summary}
                                previous={previous}
                            />
                        )
                    }
                >
                    <Amount value={summary.total} currency={summary.currency} />
                </SummaryCell>
                <SummaryCell
                    label={__('Average per transaction')}
                    comparison={
                        previous !== null &&
                        previous.count > 0 && (
                            <span>
                                <Amount
                                    value={previous.average}
                                    currency={summary.currency}
                                />{' '}
                                {__('in previous period')}
                            </span>
                        )
                    }
                >
                    <Amount
                        value={summary.average}
                        currency={summary.currency}
                    />
                </SummaryCell>
                <button
                    type="button"
                    onClick={onOpenAnalysis}
                    className="flex items-center gap-3.5 bg-muted px-4 py-3 text-left transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none focus-visible:ring-inset"
                >
                    <TrendBars
                        trend={summary.trend}
                        className="h-[34px] w-16 gap-[3px] [&>span]:rounded-t-[2px]"
                    />
                    <span className="flex min-w-0 flex-col gap-px">
                        <span className="font-semibold">
                            {__('View analysis')}
                        </span>
                        <span className="text-xs text-muted-foreground">
                            {__('6-month trend and breakdown')}
                        </span>
                    </span>
                    <ChevronRight
                        aria-hidden
                        className="ml-auto size-4 shrink-0"
                    />
                </button>
            </div>
            {previous && <ComparedWith previous={previous} />}
        </section>
    );
}

/** Which period the figures above are read against, and its dates. */
function ComparedWith({ previous }: { previous: PreviousPeriod }) {
    const locale = useLocale();

    return (
        <p className="flex flex-wrap gap-x-1.5 border-t px-[18px] py-2.5 text-xs">
            <span className="text-muted-foreground">{__('Compared with')}</span>
            <span>
                {previousPeriodName(previous)} (
                {formatDayRange(previous.date_from, previous.date_to, locale)})
            </span>
        </p>
    );
}

function SummaryCell({
    label,
    comparison,
    children,
}: {
    label: string;
    /** The same figure in the previous period, when there is one. */
    comparison?: React.ReactNode;
    children: React.ReactNode;
}) {
    return (
        <StatTile className="min-w-0 border-r px-[18px] py-3.5">
            <StatTileLabel>{label}</StatTileLabel>
            <StatTileValue className="truncate">{children}</StatTileValue>
            {comparison && (
                <StatTileTrend className="text-muted-foreground">
                    {comparison}
                </StatTileTrend>
            )}
        </StatTile>
    );
}

function PhoneSummary({
    summary,
    filterDescription,
    onOpenAnalysis,
}: SummaryLayoutProps & { filterDescription: string[] }) {
    const caption = [countLabel(summary), filterDescription.join(', ')]
        .filter(Boolean)
        .join(' · ');

    return (
        <section
            aria-label={__('Filter summary')}
            // As far from the screen's edges as the list below it.
            className={cn(
                PHONE_INSET,
                'overflow-hidden rounded-[14px] border bg-card',
            )}
        >
            <div className="flex items-end justify-between gap-3 px-3.5 py-3">
                <span className="flex min-w-0 flex-col gap-px">
                    <span className="truncate text-[13px] text-muted-foreground">
                        {caption}
                    </span>
                    <Amount
                        value={summary.total}
                        currency={summary.currency}
                        className="text-[22px] font-semibold"
                    />
                    {summary.previous && (
                        <TotalChange
                            summary={summary}
                            previous={summary.previous}
                            className="text-xs"
                        />
                    )}
                </span>
                <span className="flex shrink-0 flex-col items-end">
                    <span className="text-[13px] text-muted-foreground">
                        {__('Average')}
                    </span>
                    <Amount
                        value={summary.average}
                        currency={summary.currency}
                        className="font-medium"
                    />
                </span>
            </div>
            <button
                type="button"
                onClick={onOpenAnalysis}
                className="flex min-h-11 w-full items-center gap-2.5 border-t bg-muted px-3.5 text-left text-sm font-medium transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none focus-visible:ring-inset"
            >
                <TrendBars
                    trend={summary.trend.slice(-PHONE_TREND_BARS)}
                    className="h-5 w-7 gap-0.5 [&>span]:rounded-[1px]"
                />
                {__('View analysis')}
                <span className="truncate text-[13px] font-normal text-muted-foreground">
                    · {__('trend and breakdown')}
                </span>
                <ChevronRight aria-hidden className="ml-auto size-4 shrink-0" />
            </button>
        </section>
    );
}

/**
 * How far the total moved from the previous period's, in money and percent,
 * read the way the reader thinks of it: for spending, spending more is up.
 * Favourable in `success`, unfavourable in the muted grey, never red.
 */
function TotalChange({
    summary,
    previous,
    className,
}: {
    summary: Summary;
    previous: PreviousPeriod;
    className?: string;
}) {
    const locale = useLocale();
    const change = totalChange(summary, previous);

    // A change from nothing has no size worth reading: say so instead.
    if (previous.count === 0) {
        return (
            <span
                data-testid="total-change"
                className={cn('text-muted-foreground', className)}
            >
                {__('No transactions in previous period')}
            </span>
        );
    }

    if (change === null) {
        return null;
    }

    const Arrow = change.amount < 0 ? ArrowDown : ArrowUp;

    return (
        <span
            data-testid="total-change"
            className={cn(
                'flex min-w-0 flex-wrap items-center gap-x-1',
                change.isFavourable ? 'text-success' : 'text-muted-foreground',
                className,
            )}
        >
            <span className="inline-flex items-center gap-1 font-medium whitespace-nowrap">
                {change.amount !== 0 && (
                    <Arrow aria-hidden className="size-3 shrink-0" />
                )}
                <AmountDisplay
                    amountInCents={change.amount}
                    currencyCode={summary.currency}
                    showSign
                    monospace
                />
                {change.percent !== null &&
                    ` (${formatPercent(change.percent, locale, { signed: true })})`}
            </span>
            <span className="text-muted-foreground">
                {versusPreviousPeriod(previous)}
            </span>
        </span>
    );
}

/**
 * The total's change against the previous period, or null when either total
 * had no rate to convert it with. For an all-expense filter the change is in
 * what was spent (more spending is positive and unfavourable); otherwise it
 * is the net figure's (more is positive and favourable). The percentage is
 * left out when the previous total was zero.
 */
export function totalChange(
    summary: Pick<Summary, 'total' | 'kind'>,
    previous: Pick<PreviousPeriod, 'total'>,
): { amount: number; percent: number | null; isFavourable: boolean } | null {
    if (summary.total === null || previous.total === null) {
        return null;
    }

    const isSpending = summary.kind === 'expense';
    // Already turned to what was spent, so the percentage is of that change
    // too: from -100 to -150 is +50 spent, +50%.
    const amount = (summary.total - previous.total) * (isSpending ? -1 : 1);

    return {
        amount,
        percent:
            previous.total === 0
                ? null
                : (amount / Math.abs(previous.total)) * 100,
        isFavourable: isSpending ? amount < 0 : amount > 0,
    };
}

/** "Previous 3 months", "Previous 7 days": what the range is compared with. */
function previousPeriodName({ months, days }: PreviousPeriod): string {
    if (months !== null) {
        return months === 1
            ? __('Previous month')
            : __('Previous :count months', { count: months });
    }

    return days === 1
        ? __('Previous day')
        : __('Previous :count days', { count: days });
}

/** "vs previous 3 months", after the total's change. */
function versusPreviousPeriod({ months, days }: PreviousPeriod): string {
    if (months !== null) {
        return months === 1
            ? __('vs previous month')
            : __('vs previous :count months', { count: months });
    }

    return days === 1
        ? __('vs previous day')
        : __('vs previous :count days', { count: days });
}

/**
 * An amount in the summary's currency, or a dash when one of the rows had no
 * rate to convert it with.
 */
function Amount({
    value,
    currency,
    className,
}: {
    value: number | null;
    currency: string;
    className?: string;
}) {
    if (value === null) {
        return (
            <span
                className={cn('font-mono', className)}
                title={__('No exchange rate for some of these amounts')}
            >
                —
            </span>
        );
    }

    return (
        <AmountDisplay
            amountInCents={value}
            currencyCode={currency}
            monospace
            className={className}
        />
    );
}

/**
 * The trend as tiny bars, each as tall as its month's figure next to the
 * biggest, the last one (the filter's own month) drawn darker.
 */
function TrendBars({
    trend,
    className,
}: {
    trend: Summary['trend'];
    className?: string;
}) {
    const sizes = trend.map((month) => Math.abs(month.total ?? 0));
    const biggest = Math.max(...sizes, 1);

    return (
        <span
            aria-hidden
            data-testid="trend-bars"
            className={cn('flex shrink-0 items-end', className)}
        >
            {sizes.map((size, index) => (
                <span
                    key={trend[index].month}
                    className={cn(
                        'flex-1',
                        index === sizes.length - 1
                            ? 'bg-foreground'
                            : 'bg-neutral-300 dark:bg-neutral-600',
                    )}
                    style={{
                        height: `${Math.max((size / biggest) * 100, 8)}%`,
                    }}
                />
            ))}
        </span>
    );
}

function TransactionFilterSummarySkeleton({
    isMobile,
    withComparison,
}: {
    isMobile: boolean;
    /** A date range: the figures will each carry a line on the previous period. */
    withComparison: boolean;
}) {
    return (
        <div
            data-testid="filter-summary-skeleton"
            className={cn(
                'overflow-hidden border bg-card',
                isMobile
                    ? cn(
                          PHONE_INSET,
                          'flex flex-col gap-2 rounded-[14px] px-3.5 py-3',
                      )
                    : cn(DESKTOP_GRID, 'gap-6 px-[18px] py-3.5'),
            )}
        >
            {Array.from({ length: isMobile ? 2 : 4 }, (_, index) => (
                <div key={index} className="flex flex-col gap-2">
                    <Skeleton className="h-3 w-24" />
                    <Skeleton className="h-6 w-20" />
                    {withComparison && <Skeleton className="h-3 w-28" />}
                </div>
            ))}
        </div>
    );
}

function totalLabel(kind: Summary['kind']): string {
    switch (kind) {
        case 'expense':
            return __('Total spending');
        case 'income':
            return __('Total income');
        default:
            return __('Total');
    }
}

/** How many rows, named for what they are: expenses, income or both. */
function countLabel({ count, kind }: Summary): string {
    if (kind === 'expense') {
        return count === 1 ? __('1 expense') : __(':count expenses', { count });
    }

    if (kind === 'income') {
        return count === 1 ? __('1 income') : __(':count incomes', { count });
    }

    return count === 1
        ? __('1 transaction')
        : __(':count transactions', { count });
}
