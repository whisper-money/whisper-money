import { update as updateLoanPreference } from '@/actions/App/Http/Controllers/Settings/NetWorthChartLoanPreferenceController';
import { update as updateRealEstatePreference } from '@/actions/App/Http/Controllers/Settings/NetWorthChartRealEstatePreferenceController';
import {
    type ChartGranularity,
    ChartGranularityToggle,
    ChartSettingsPopover,
    ChartViewToggle,
    MoMChart,
    MoMPercentChart,
} from '@/components/charts';
import { PrivacyRevealButton } from '@/components/privacy-reveal-button';
import { AmountDisplay } from '@/components/ui/amount-display';
import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
} from '@/components/ui/card';
import { ChartConfig } from '@/components/ui/chart';
import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import { StackedAreaChart } from '@/components/ui/stacked-area-chart';
import { StackedBarChart } from '@/components/ui/stacked-bar-chart';
import { useChartViews } from '@/hooks/use-chart-views';
import {
    NetWorthEvolutionData,
    OriginalAmount,
} from '@/hooks/use-dashboard-data';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import {
    AccountInfo,
    computeNetWorthBarScaling,
    isLiabilityType,
    netWorthContribution,
} from '@/lib/chart-calculations';
import { chartRoleColors } from '@/lib/chart-colors';
import { fetchJson } from '@/lib/fetch-json';
import {
    calculateNetWorthTrend,
    netWorthHistorySpan,
} from '@/lib/net-worth-history';
import { cn } from '@/lib/utils';
import { SharedData } from '@/types';
import {
    formatDate,
    formatDayFromDate,
    formatMonthFromYearMonth,
} from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import { format, subDays } from 'date-fns';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { PercentageTrendIndicator } from './percentage-trend-indicator';

interface NetWorthChartProps {
    data: NetWorthEvolutionData;
    loading?: boolean;
    showLegend?: boolean;
    /**
     * The day the user started tracking, while they have no real movement yet
     * (only balances, or only onboarding estimates): a chart of one month then
     * says how it becomes a line.
     */
    firstReading?: { date: string; isToday: boolean } | null;
}

const DAILY_DAYS = 30;

/**
 * Synthetic data key holding a period's negative net worth so the bar chart
 * can draw it as a single downward bar (assets can't stack to a negative
 * total).
 */
const NET_WORTH_DEFICIT_KEY = '__net_worth_deficit';

/**
 * The monthly branch used to be a hand-rolled copy of
 * {@see formatMonthFromYearMonth}, which is how this chart alone kept printing
 * "oct 25" for a prior year after every other one started writing it out.
 */
function formatXAxisLabel(
    value: string,
    locale: string = 'en-US',
    granularity: ChartGranularity = 'monthly',
): string {
    return granularity === 'daily'
        ? formatDayFromDate(value, locale)
        : formatMonthFromYearMonth(value, locale);
}

/**
 * What the long trend covers: the whole range, or, when the history is
 * shorter than that, the time since its first period with data.
 */
function formatLongTrendLabel(
    historyStart: string | null,
    locale: string,
    granularity: ChartGranularity,
): string {
    if (historyStart === null) {
        return granularity === 'daily'
            ? __('for the last 30 days')
            : __('for the last 12 months');
    }

    return __('since :date', {
        date:
            granularity === 'daily'
                ? formatDate(historyStart, 'MMM d, yyyy', locale)
                : formatDate(`${historyStart}-01`, 'MMM yyyy', locale),
    });
}

/**
 * The months (or days) the chart shows before the first one with data, as
 * "Dec – May", for the dashed placeholder drawn in their place.
 */
function formatUnknownRange(
    periods: string[],
    locale: string,
    granularity: ChartGranularity,
): string {
    const first = formatXAxisLabel(periods[0], locale, granularity);
    const last = formatXAxisLabel(
        periods[periods.length - 1],
        locale,
        granularity,
    );

    return periods.length === 1 ? first : `${first} – ${last}`;
}

export function NetWorthChart({
    data: monthlyData,
    loading,
    showLegend = false,
    firstReading = null,
}: NetWorthChartProps) {
    const { props } = usePage<SharedData>();
    const locale = useLocale();
    const isMobile = useIsMobile();
    const { liabilityDotColor } = chartRoleColors;
    const [granularity, setGranularity] = useState<ChartGranularity>('monthly');
    const [dailyData, setDailyData] = useState<NetWorthEvolutionData | null>(
        null,
    );
    const [isDailyLoading, setIsDailyLoading] = useState(false);
    const includeLoansInNetWorthChart =
        props.includeLoansInNetWorthChart ?? false;
    const includeRealEstateInNetWorthChart =
        props.includeRealEstateInNetWorthChart ?? false;

    const fetchDailyData = useCallback(async () => {
        setIsDailyLoading(true);
        try {
            const now = new Date();
            const to = format(now, 'yyyy-MM-dd');
            const from = format(subDays(now, DAILY_DAYS), 'yyyy-MM-dd');
            const params = new URLSearchParams({ from, to });
            const data = await fetchJson<NetWorthEvolutionData>(
                `/api/dashboard/net-worth-daily-evolution?${params.toString()}`,
            );

            // Normalize daily data: rename "date" key to "month" so it works
            // uniformly with useChartViews and the rest of the component.
            const normalizedData = data.data.map((point) => {
                const { date, ...rest } = point as Record<string, unknown> & {
                    date: string;
                };
                return { ...rest, month: date };
            }) as Array<Record<string, string | number | OriginalAmount>>;

            setDailyData({
                data: normalizedData,
                accounts: data.accounts,
                currency_code: data.currency_code,
            });
        } catch (error) {
            console.error('Failed to fetch daily net worth data:', error);
        } finally {
            setIsDailyLoading(false);
        }
    }, []);

    useEffect(() => {
        if (granularity === 'daily' && !dailyData) {
            fetchDailyData();
        }
    }, [granularity, dailyData, fetchDailyData]);

    const activeData =
        granularity === 'daily' && dailyData ? dailyData : monthlyData;

    const userCurrency = activeData.currency_code || 'USD';

    const {
        scaledChartData,
        rawChartData,
        dataKeys,
        chartConfig,
        shortTrend,
        longTrend,
        totalAmount,
        accountCurrencies,
        accountsForHook,
        hasLiabilities,
        historySpan,
    } = useMemo(() => {
        const accounts = activeData.accounts || {};
        const chartDataArray = activeData.data || [];

        // All accounts included based on the toggles – used for totals & trends.
        const includedAccounts = Object.fromEntries(
            Object.entries(accounts).filter(([, account]) => {
                // Credit cards are spending accounts, never part of net worth.
                if (account.type === 'credit_card') {
                    return false;
                }
                if (!includeLoansInNetWorthChart && account.type === 'loan') {
                    return false;
                }
                if (
                    !includeRealEstateInNetWorthChart &&
                    account.type === 'real_estate'
                ) {
                    return false;
                }
                return true;
            }),
        );

        // Split into assets (chart segments) and liabilities (affect totals only).
        const assetAccounts = Object.fromEntries(
            Object.entries(includedAccounts).filter(
                ([, account]) => !isLiabilityType(account.type),
            ),
        );
        const liabilityAccountIds = Object.keys(includedAccounts).filter((id) =>
            isLiabilityType(includedAccounts[id].type),
        );
        const hasLiabs = liabilityAccountIds.length > 0;

        // Sort asset accounts by descending average balance so the largest
        // accounts are at the bottom of the stacked chart and smallest on top.
        const chartAccountIds = Object.keys(assetAccounts).sort((a, b) => {
            const valuesA = chartDataArray
                .map((p) => p[a])
                .filter((v): v is number => typeof v === 'number');
            const avgA =
                valuesA.length > 0
                    ? valuesA.reduce((s, v) => s + v, 0) / valuesA.length
                    : 0;

            const valuesB = chartDataArray
                .map((p) => p[b])
                .filter((v): v is number => typeof v === 'number');
            const avgB =
                valuesB.length > 0
                    ? valuesB.reduce((s, v) => s + v, 0) / valuesB.length
                    : 0;

            return avgB - avgA;
        });

        const config: ChartConfig = {};
        const currencies: Record<string, string> = {};
        const hookAccounts: Record<string, AccountInfo> = {};

        // Build config and currencies only for asset accounts (chart segments).
        chartAccountIds.forEach((id) => {
            const account = assetAccounts[id];
            config[id] = {
                label: account ? account.name : id,
            };
            if (account?.currency_code) {
                currencies[id] = account.currency_code;
            }
            if (account) {
                hookAccounts[id] = {
                    id: account.id,
                    type: account.type,
                    currency_code: account.currency_code,
                };
            }
        });

        // Also register liability accounts so the useChartViews MoM/percent
        // series and calculateTrend include them in net worth.
        const allIncludedIds = Object.keys(includedAccounts);
        const allHookAccounts: Record<string, AccountInfo> = {
            ...hookAccounts,
        };
        allIncludedIds.forEach((id) => {
            if (!allHookAccounts[id]) {
                const account = includedAccounts[id];
                if (account) {
                    allHookAccounts[id] = {
                        id: account.id,
                        type: account.type,
                        currency_code: account.currency_code,
                    };
                }
            }
        });

        // Build scaled chart data:
        // - Each asset value is proportionally scaled so total bar height = net worth
        // - Original values stored as `${id}_display` for tooltip display
        // - Liability total and net worth stored as metadata
        const scaled = chartDataArray.map((point) => {
            const newPoint: Record<string, string | number | OriginalAmount> =
                {};

            // Copy non-account fields
            if (point.month !== undefined) newPoint.month = point.month;
            if (point.timestamp !== undefined)
                newPoint.timestamp = point.timestamp;

            // Compute totals for this data point
            let totalAssets = 0;
            let totalLiabilities = 0;

            chartAccountIds.forEach((id) => {
                const value = point[id];
                if (typeof value === 'number') {
                    totalAssets += value;
                }
            });

            liabilityAccountIds.forEach((id) => {
                const value = point[id];
                if (typeof value === 'number') {
                    totalLiabilities += Math.abs(value);
                }
            });

            const netWorth = totalAssets - totalLiabilities;
            const { scaleFactor, deficit } = computeNetWorthBarScaling(
                totalAssets,
                totalLiabilities,
                hasLiabs,
            );

            // Negative net worth can't be a stack of positive asset segments,
            // so draw it as a single downward bar from the zero baseline.
            if (deficit !== null) {
                newPoint[NET_WORTH_DEFICIT_KEY] = deficit;
            }

            // Asset values: scaled for rendering, original for tooltip
            chartAccountIds.forEach((id) => {
                const value = point[id];
                if (typeof value === 'number') {
                    newPoint[id] = value * scaleFactor;
                    if (hasLiabs) {
                        newPoint[`${id}_display`] = value;
                    }
                }

                // Copy _original entries for multi-currency display
                const originalKey = `${id}_original`;
                if (point[originalKey] !== undefined) {
                    newPoint[originalKey] = point[originalKey];
                }
            });

            // Per-liability account data for tooltip (one row per loan)
            if (hasLiabs) {
                const liabilities: Array<{ name: string; amount: number }> = [];
                liabilityAccountIds.forEach((id) => {
                    const value = point[id];
                    if (typeof value === 'number' && Math.abs(value) > 0) {
                        const account = includedAccounts[id];
                        liabilities.push({
                            name: account.name,
                            amount: Math.abs(value),
                        });
                    }
                });
                // Store as JSON string since data points only hold primitives
                newPoint.__liabilities = JSON.stringify(liabilities);
                newPoint.__liabilities_total = totalLiabilities;
                newPoint.__net_worth = netWorth;
            }

            return newPoint;
        });

        // Compute the signed total across ALL included accounts.
        let total = 0;
        if (chartDataArray.length > 0) {
            const lastDataPoint = chartDataArray[chartDataArray.length - 1];
            allIncludedIds.forEach((id) => {
                const value = lastDataPoint[id];
                if (typeof value === 'number') {
                    const account = includedAccounts[id];
                    total += netWorthContribution(account.type, value);
                }
            });
        }

        return {
            scaledChartData: scaled,
            rawChartData: chartDataArray,
            dataKeys: chartAccountIds,
            chartConfig: config,
            shortTrend: calculateNetWorthTrend(
                chartDataArray,
                allHookAccounts,
                1,
            ),
            longTrend: calculateNetWorthTrend(
                chartDataArray,
                allHookAccounts,
                chartDataArray.length - 1,
            ),
            historySpan: netWorthHistorySpan(chartDataArray, allIncludedIds),
            totalAmount: total,
            accountCurrencies: currencies,
            accountsForHook: allHookAccounts,
            hasLiabilities: hasLiabs,
        };
    }, [
        activeData,
        includeLoansInNetWorthChart,
        includeRealEstateInNetWorthChart,
    ]);

    const { chartStart, seriesStart, unknownPeriods, historyStart } =
        historySpan;

    const chartViews = useChartViews({
        data: rawChartData.slice(seriesStart) as Array<
            Record<string, string | number>
        >,
        accounts: accountsForHook,
        initialView: 'stacked',
        hasStackedView: true,
        netWorthOptions: {
            includeLoanAccounts: includeLoansInNetWorthChart,
            includeRealEstateAccounts: includeRealEstateInNetWorthChart,
        },
    });

    const handleIncludeLoansChange = useCallback((includeLoans: boolean) => {
        router.patch(
            updateLoanPreference.url(),
            {
                include_loans_in_net_worth_chart: includeLoans,
            },
            {
                preserveScroll: true,
                preserveState: true,
                only: ['includeLoansInNetWorthChart'],
            },
        );
    }, []);

    const handleIncludeRealEstateChange = useCallback(
        (includeRealEstate: boolean) => {
            router.patch(
                updateRealEstatePreference.url(),
                {
                    include_real_estate_in_net_worth_chart: includeRealEstate,
                },
                {
                    preserveScroll: true,
                    preserveState: true,
                    only: ['includeRealEstateInNetWorthChart'],
                },
            );
        },
        [],
    );

    const settingsToggles = useMemo(
        () => [
            {
                id: 'include-real-estate-in-net-worth-chart',
                label: __('Include real estate'),
                description: __(
                    'Include real estate assets in the net worth totals and chart',
                ),
                checked: includeRealEstateInNetWorthChart,
                onChange: handleIncludeRealEstateChange,
            },
        ],
        [includeRealEstateInNetWorthChart, handleIncludeRealEstateChange],
    );

    const valueFormatter = useMemo(() => {
        return (value: number): React.ReactNode => {
            return (
                <AmountDisplay
                    amountInCents={value}
                    currencyCode={userCurrency}
                />
            );
        };
    }, [userCurrency]);

    const shortTrendLabel =
        granularity === 'daily' ? __('today') : __('this month');
    const longTrendLabel = formatLongTrendLabel(
        historyStart,
        locale,
        granularity,
    );

    if (loading || (granularity === 'daily' && isDailyLoading)) {
        return (
            <Card className="col-span-3">
                <CardHeader>
                    <CardTitle>{__('Net Worth Evolution')}</CardTitle>
                    <CardDescription>
                        <div className="h-4 w-48 animate-pulse rounded bg-gray-200 dark:bg-gray-700" />
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <div className="h-[300px] w-full animate-pulse rounded bg-gray-200 dark:bg-gray-700" />
                </CardContent>
            </Card>
        );
    }

    // Render the chart when there are asset segments to stack, or liabilities
    // to draw as a downward deficit — a debtor with only a loan still has data.
    if (dataKeys.length === 0 && !hasLiabilities) {
        return (
            <Card className="col-span-3">
                <CardHeader>
                    <CardTitle>{__('Net Worth Evolution')}</CardTitle>
                </CardHeader>
                <CardContent>
                    <EmptyState size="inline" className="h-[300px]">
                        <EmptyStateDescription>
                            {__('No account data available')}
                        </EmptyStateDescription>
                    </EmptyState>
                </CardContent>
            </Card>
        );
    }

    const xAxisFormatter = (value: string) =>
        formatXAxisLabel(value, locale, granularity);

    const knownChartData = scaledChartData.slice(chartStart);
    const stackedChartProps = {
        data: knownChartData,
        dataKeys,
        config: chartConfig,
        xAxisKey: 'month',
        xAxisFormatter,
        valueFormatter,
        accountCurrencies,
        displayCurrency: userCurrency,
        className: 'h-full w-full',
        showLegend,
        netWorthMode: hasLiabilities
            ? {
                  liabilityTypeLabel: __('Loan'),
                  liabilityDotColor,
                  deficitKey: NET_WORTH_DEFICIT_KEY,
              }
            : undefined,
        hideZeroValues: true,
    };

    return (
        <Card className="group">
            <CardHeader>
                <div className="flex flex-row items-start justify-between gap-4">
                    <div className="flex min-w-0 flex-col gap-2">
                        <CardTitle>{__('Net Worth Evolution')}</CardTitle>
                        <CardDescription className="flex flex-col gap-1 text-sm">
                            <div className="text-foreground">
                                <AmountDisplay
                                    amountInCents={totalAmount}
                                    currencyCode={userCurrency}
                                    variant="large"
                                />
                            </div>
                            {firstReading &&
                                granularity === 'monthly' &&
                                knownChartData.length === 1 && (
                                    <span>
                                        {firstReading.isToday
                                            ? __(
                                                  'First reading, today. Update your balances once a month and this becomes a line.',
                                              )
                                            : __(
                                                  'First reading, :date. Update your balances once a month and this becomes a line.',
                                                  {
                                                      date: formatDayFromDate(
                                                          firstReading.date,
                                                          locale,
                                                      ),
                                                  },
                                              )}
                                    </span>
                                )}
                            <PercentageTrendIndicator
                                trend={shortTrend?.percentage ?? null}
                                label={shortTrendLabel}
                                previousAmount={shortTrend?.previousAmount}
                                currentAmount={shortTrend?.currentAmount}
                                currencyCode={userCurrency}
                            />

                            <PercentageTrendIndicator
                                trend={longTrend?.percentage ?? null}
                                label={longTrendLabel}
                                previousAmount={longTrend?.previousAmount}
                                currentAmount={longTrend?.currentAmount}
                                currencyCode={userCurrency}
                            />
                        </CardDescription>
                    </div>

                    <div className="flex items-center gap-2">
                        <PrivacyRevealButton withSeparator />
                        {isMobile ? (
                            <ChartSettingsPopover
                                granularity={granularity}
                                onGranularityChange={setGranularity}
                                currentView={chartViews.currentView}
                                onViewChange={chartViews.setCurrentView}
                                availableViews={chartViews.availableViews}
                                includeLoansLabel={__('Include loans')}
                                includeLoans={includeLoansInNetWorthChart}
                                onIncludeLoansChange={handleIncludeLoansChange}
                                toggles={settingsToggles}
                            />
                        ) : (
                            <>
                                <ChartGranularityToggle
                                    value={granularity}
                                    onValueChange={setGranularity}
                                />
                                <ChartViewToggle
                                    value={chartViews.currentView}
                                    onValueChange={chartViews.setCurrentView}
                                    availableViews={chartViews.availableViews}
                                    granularity={granularity}
                                />
                                <ChartSettingsPopover
                                    granularity={granularity}
                                    onGranularityChange={setGranularity}
                                    currentView={chartViews.currentView}
                                    onViewChange={chartViews.setCurrentView}
                                    availableViews={chartViews.availableViews}
                                    showChartControls={false}
                                    includeLoansLabel={__('Include loans')}
                                    includeLoans={includeLoansInNetWorthChart}
                                    onIncludeLoansChange={
                                        handleIncludeLoansChange
                                    }
                                    toggles={settingsToggles}
                                />
                            </>
                        )}
                    </div>
                </div>
            </CardHeader>
            <CardContent
                className="relative min-w-0 overflow-hidden"
                data-testid="net-worth-chart"
            >
                {chartViews.currentView === 'stacked' && (
                    <div className="flex h-[300px] w-full gap-3">
                        {unknownPeriods.length > 0 && (
                            <div
                                data-testid="net-worth-no-data"
                                className="flex max-w-1/3 min-w-20 basis-0 items-center justify-center rounded-lg border border-dashed p-3 text-center text-xs text-muted-foreground sm:max-w-none sm:min-w-28"
                                style={{ flexGrow: unknownPeriods.length }}
                            >
                                {__(
                                    ':months: before your first balance or transaction. Nothing to show here, and nothing counted in the change.',
                                    {
                                        months: formatUnknownRange(
                                            unknownPeriods,
                                            locale,
                                            granularity,
                                        ),
                                    },
                                )}
                            </div>
                        )}
                        <div
                            className={cn(
                                'h-full min-w-0',
                                unknownPeriods.length > 0
                                    ? 'basis-0'
                                    : 'w-full',
                            )}
                            style={{ flexGrow: knownChartData.length }}
                        >
                            {granularity === 'daily' ? (
                                <StackedAreaChart
                                    key={dataKeys.join(',')}
                                    {...stackedChartProps}
                                />
                            ) : (
                                <StackedBarChart
                                    key={dataKeys.join(',')}
                                    {...stackedChartProps}
                                />
                            )}
                        </div>
                    </div>
                )}
                {chartViews.currentView === 'mom' && (
                    <MoMChart
                        data={chartViews.deltaSeries}
                        currencyCode={userCurrency}
                        xAxisFormatter={xAxisFormatter}
                        className="h-[300px] w-full"
                    />
                )}
                {chartViews.currentView === 'mom_percent' && (
                    <MoMPercentChart
                        data={chartViews.momPercentSeries}
                        xAxisFormatter={xAxisFormatter}
                        className="h-[300px] w-full"
                    />
                )}
            </CardContent>
        </Card>
    );
}
