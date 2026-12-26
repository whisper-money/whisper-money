import { AvailableCard } from '@/components/cashflow/available-card';
import { BreakdownCard } from '@/components/cashflow/breakdown-card';
import { type CashflowBlockHrefs } from '@/components/cashflow/cashflow-blocks';
import { CashflowComparison } from '@/components/cashflow/cashflow-comparison';
import { CashflowDetailsDrawer } from '@/components/cashflow/cashflow-details-drawer';
import { ExpensesCard } from '@/components/cashflow/expenses-card';
import { ForecastRestOfMonthCard } from '@/components/cashflow/forecast-rest-of-month-card';
import { IsolatedCategoryAnswer } from '@/components/cashflow/isolated-category-answer';
import { MonthlySavingsCashflowCard } from '@/components/cashflow/monthly-savings-cashflow-card';
import { NetCashflowCard } from '@/components/cashflow/net-cashflow-card';
import { PeriodNavigation } from '@/components/cashflow/period-navigation';
import { SavedInvestedCard } from '@/components/cashflow/saved-invested-card';
import { CashflowTrendChart, SankeyChart } from '@/components/charts';
import { PageHeader } from '@/components/page-header';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
} from '@/components/ui/card';
import { Label } from '@/components/ui/label';
import { Switch } from '@/components/ui/switch';
import { useIsolatedCategory } from '@/hooks/use-cashflow-comparison';
import { useCashflowData } from '@/hooks/use-cashflow-data';
import { useCashflowUrlSync } from '@/hooks/use-cashflow-url-sync';
import { useLocale } from '@/hooks/use-locale';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import {
    CASHFLOW_BLOCKS,
    cashflowBlockTransactionsUrl,
} from '@/lib/cashflow-block';
import {
    budgetReserveView,
    calendarPeriodRange,
    type CashflowPeriodType,
    type CashflowUrlState,
    cashflowViewFor,
    type DateRange,
    previousRange,
    rangeQuery,
} from '@/lib/cashflow-view';
import { monthKey } from '@/lib/monthly-savings';
import { formatPeriodParam, parsePeriodParam } from '@/lib/period-param';
import { periodLabel } from '@/lib/transaction-period';
import { cashflow } from '@/routes';
import { BreadcrumbItem } from '@/types';
import { type ForecastRestOfMonthData } from '@/types/forecast-entry';
import { toLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Head, usePage } from '@inertiajs/react';
import { TriangleAlertIcon } from 'lucide-react';
import { useMemo, useState } from 'react';

const breadcrumbs: BreadcrumbItem[] = [
    {
        title: 'Cashflow',
        href: cashflow().url,
    },
];

type CashflowPageProps = CashflowUrlState & {
    auth: { user: { currency_code: string } };
    /** Behind the Forecast flag: absent without it, null with no line. */
    forecastRestOfMonth?: ForecastRestOfMonthData | null;
};

/** The custom range the page opens on: the URL's, or the calendar period's. */
function initialCustomRange(props: CashflowUrlState): DateRange {
    if (props.periodType === 'custom' && props.from && props.to) {
        return { from: toLocalDate(props.from), to: toLocalDate(props.to) };
    }

    return calendarPeriodRange(new Date(), 'month');
}

/**
 * Each block's transactions over the range the summary covers, so the list a
 * link opens adds up to the figure next to it.
 */
function blockTransactionsHrefs(period: {
    from: Date;
    to: Date;
}): CashflowBlockHrefs {
    return Object.fromEntries(
        CASHFLOW_BLOCKS.map((block) => [
            block,
            cashflowBlockTransactionsUrl(block, period.from, period.to),
        ]),
    );
}

export default function CashflowPage() {
    const { props: pageProps, url } = usePage<CashflowPageProps>();
    const { auth, forecastRestOfMonth } = pageProps;
    const view = cashflowViewFor(url, pageProps);

    const [periodType, setPeriodType] = useState<CashflowPeriodType>(
        view.periodType,
    );

    const [currentDate, setCurrentDate] = useState<Date>(() =>
        parsePeriodParam(
            view.period,
            view.periodType === 'custom' ? 'month' : view.periodType,
        ),
    );
    const [customRange, setCustomRange] = useState<DateRange>(() =>
        initialCustomRange(view),
    );
    const [compare, setCompare] = useState(Boolean(view.compare));
    const [isolatedCategoryId, setIsolatedCategoryId] = useState<string | null>(
        view.compare ? (view.category ?? null) : null,
    );

    // Memoized so children (e.g. the Sankey drill-down fetch) don't see a new
    // object identity on every render.
    const period = useMemo(
        () =>
            periodType === 'custom'
                ? customRange
                : calendarPeriodRange(currentDate, periodType),
        [currentDate, customRange, periodType],
    );
    const previousPeriod = useMemo(() => previousRange(period), [period]);

    const {
        summary,
        sankey,
        trend,
        incomeBreakdown,
        expenseBreakdown,
        isLoading,
        hasError,
        refetch,
    } = useCashflowData({
        ...period,
        periodType,
        categoryId: isolatedCategoryId,
    });
    const isolated = useIsolatedCategory(period, isolatedCategoryId);
    // Only once the answer is about the category isolated now, not the last one.
    const isolatedName =
        isolated.data?.category_id === isolatedCategoryId
            ? isolated.data.name
            : null;
    const isolationNote = isolatedName
        ? __('Only :category, month by month', { category: isolatedName })
        : undefined;

    // The figures in state after a failed load are either zeros or the period the
    // user navigated away from, so every card below stays in its placeholder while
    // the banner explains why. Showing them would be answering a question about
    // someone's money with a number we do not have.
    const showPlaceholders = isLoading || hasError;
    const [detailsOpen, setDetailsOpen] = useState(false);
    const locale = useLocale();
    const blockHrefs = useMemo(() => blockTransactionsHrefs(period), [period]);
    const rangeLabel = periodLabel(period.from, period.to, locale);
    const previousLabel = periodLabel(
        previousPeriod.from,
        previousPeriod.to,
        locale,
    );

    useCashflowUrlSync(
        {
            periodType,
            period:
                periodType === 'custom'
                    ? null
                    : formatPeriodParam(currentDate, periodType),
            ...(periodType === 'custom'
                ? rangeQuery(customRange)
                : { from: null, to: null }),
            compare,
            category: isolatedCategoryId,
        },
        view,
    );

    const handlePeriodTypeChange = (next: CashflowPeriodType) => {
        if (next === 'custom' && periodType !== 'custom') {
            // Custom opens on what is on screen, ready to be stretched.
            setCustomRange(period);
        } else if (next !== 'custom' && periodType === 'custom') {
            setCurrentDate(customRange.to);
        }

        setPeriodType(next);
    };

    const handleCompareChange = (next: boolean) => {
        setCompare(next);

        // Isolating lives in the comparison: turning it off shows everything.
        if (!next) {
            setIsolatedCategoryId(null);
        }
    };

    return (
        <AppSidebarLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Cashflow')} />

            <div className="space-y-6 p-6">
                <PageHeader
                    title={__('Cashflow')}
                    description={__('Track your income, expenses, and savings')}
                    actionsClassName="w-full sm:w-auto"
                    actions={
                        <div className="flex w-full flex-col gap-3 sm:w-auto sm:flex-row sm:flex-wrap sm:items-center sm:justify-end">
                            <PeriodNavigation
                                currentDate={currentDate}
                                periodType={periodType}
                                onDateChange={setCurrentDate}
                                onPeriodTypeChange={handlePeriodTypeChange}
                                customRange={customRange}
                                onCustomRangeChange={setCustomRange}
                            />
                            <div className="flex items-center gap-2">
                                <Switch
                                    id="cashflow-compare"
                                    checked={compare}
                                    onCheckedChange={handleCompareChange}
                                />
                                <Label
                                    htmlFor="cashflow-compare"
                                    className="font-normal"
                                >
                                    {__('Compare with previous period')}
                                </Label>
                            </div>
                        </div>
                    }
                />

                {hasError && (
                    <Alert variant="destructive">
                        <TriangleAlertIcon />
                        <AlertDescription className="flex flex-wrap items-center gap-3">
                            <span>
                                {__(
                                    'We could not load these figures. Try again in a moment.',
                                )}
                            </span>
                            <Button
                                variant="outline"
                                size="sm"
                                onClick={refetch}
                            >
                                {__('Try again')}
                            </Button>
                        </AlertDescription>
                    </Alert>
                )}

                {compare && (
                    <CashflowComparison
                        range={period}
                        rangeLabel={rangeLabel}
                        previousLabel={previousLabel}
                        summary={summary}
                        summaryLoading={showPlaceholders}
                        currency={auth.user.currency_code}
                        isolatedCategoryId={isolatedCategoryId}
                        onIsolate={setIsolatedCategoryId}
                        answer={
                            isolatedCategoryId && (
                                <IsolatedCategoryAnswer
                                    comparison={isolated.data}
                                    loading={isolated.isLoading}
                                    hasError={isolated.hasError}
                                    range={period}
                                    rangeLabel={rangeLabel}
                                    currency={auth.user.currency_code}
                                    onClear={() => setIsolatedCategoryId(null)}
                                />
                            )
                        }
                    />
                )}

                {/* Summary Cards */}
                <div className="grid gap-6 md:grid-cols-2 xl:grid-cols-4">
                    <NetCashflowCard
                        current={summary.current}
                        previous={summary.previous}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                    />

                    <SavedInvestedCard
                        current={summary.current}
                        previous={summary.previous}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                    />

                    <AvailableCard
                        current={summary.current}
                        previous={summary.previous}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                    />
                    <ExpensesCard
                        current={summary.current}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                        hrefs={blockHrefs}
                        onViewDetails={() => setDetailsOpen(true)}
                    />
                </div>

                <CashflowDetailsDrawer
                    // Closed while the figures load or fail: it would
                    // otherwise answer with the zeros in their place.
                    open={detailsOpen && !showPlaceholders}
                    onOpenChange={setDetailsOpen}
                    current={summary.current}
                    previous={summary.previous}
                    currency={auth.user.currency_code}
                    periodType={
                        periodType === 'custom'
                            ? budgetReserveView(period)
                            : periodType
                    }
                    hrefs={blockHrefs}
                    periodLabel={rangeLabel}
                />

                {/* Only a month lines up with a monthly goal's target. */}
                {periodType === 'month' && (
                    <MonthlySavingsCashflowCard
                        month={currentDate}
                        net={showPlaceholders ? null : summary.current.net}
                        currencyCode={auth.user.currency_code}
                    />
                )}

                {/* Trend Chart */}
                <CashflowTrendChart
                    data={trend}
                    loading={showPlaceholders}
                    currency={auth.user.currency_code}
                    periodType={periodType}
                    description={isolationNote}
                />

                {/* Sankey Diagram */}
                <Card>
                    <CardHeader className="gap-1 pb-4">
                        <CardTitle className="text-base">
                            {__('Money Flow')}
                        </CardTitle>
                        {isolatedName && (
                            <CardDescription>
                                {__('Only :category', {
                                    category: isolatedName,
                                })}
                            </CardDescription>
                        )}
                    </CardHeader>
                    <CardContent>
                        {showPlaceholders ? (
                            <div className="h-[400px] animate-pulse rounded bg-gray-200 dark:bg-gray-700" />
                        ) : (
                            <SankeyChart
                                data={sankey}
                                height={400}
                                currency={auth.user.currency_code}
                                period={period}
                                centerLabel={__('Available')}
                                categoryId={isolatedCategoryId}
                            />
                        )}
                    </CardContent>
                </Card>

                {/* Breakdown Cards */}
                <div className="grid grid-cols-1 gap-6 md:grid-cols-2">
                    <BreakdownCard
                        type="income"
                        data={incomeBreakdown}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                        period={period}
                    />

                    <BreakdownCard
                        type="expense"
                        data={expenseBreakdown}
                        loading={showPlaceholders}
                        currency={auth.user.currency_code}
                        period={period}
                    />
                </div>

                {/* Only the month in progress has a rest to forecast. */}
                {forecastRestOfMonth &&
                    periodType === 'month' &&
                    monthKey(currentDate) === forecastRestOfMonth.month && (
                        <ForecastRestOfMonthCard rest={forecastRestOfMonth} />
                    )}
            </div>
        </AppSidebarLayout>
    );
}
