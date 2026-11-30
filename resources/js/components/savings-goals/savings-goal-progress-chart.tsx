import { AmountDisplay } from '@/components/ui/amount-display';
import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
} from '@/components/ui/card';
import {
    ChartContainer,
    ChartLegend,
    ChartLegendContent,
    ChartTooltip,
    type ChartConfig,
} from '@/components/ui/chart';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { savingsContributionAmount } from '@/types/account';
import { SavingsGoal, SavingsGoalStats } from '@/types/savings-goal';
import { Transaction } from '@/types/transaction';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import {
    addDays,
    differenceInCalendarDays,
    format,
    parseISO,
    startOfDay,
} from 'date-fns';
import { useMemo } from 'react';
import { Area, AreaChart, Line, ReferenceLine, XAxis, YAxis } from 'recharts';

interface Props {
    savingsGoal: SavingsGoal;
    stats: SavingsGoalStats;
    transactions: Transaction[];
    currencyCode: string;
}

interface ChartDataPoint {
    date: string;
    saved: number | null;
    projected: number | null;
    ideal: number | null;
    target: number;
}

interface CustomTooltipProps {
    active?: boolean;
    payload?: Array<{ payload: ChartDataPoint }>;
    currencyCode: string;
    locale: string;
    target: number;
}

function toKey(date: Date): string {
    return format(startOfDay(date), 'yyyy-MM-dd');
}

function CustomTooltip({
    active,
    payload,
    currencyCode,
    locale,
    target,
}: CustomTooltipProps) {
    if (!active || !payload || !payload.length) {
        return null;
    }

    const data = payload[0].payload;
    const amount = (value: number) => (
        <AmountDisplay amountInCents={value} currencyCode={currencyCode} />
    );

    const value = data.saved ?? data.projected;

    return (
        <div className="rounded-lg border bg-background p-3 shadow-lg">
            <p className="mb-2 text-sm font-medium">
                {formatDate(data.date, 'MMM d, yyyy', locale)}
            </p>
            <div className="space-y-1 text-sm">
                <div className="flex items-center justify-between gap-8">
                    <span className="text-muted-foreground">
                        {data.saved !== null ? __('Saved:') : __('Projected:')}
                    </span>
                    <span className="font-medium">
                        {value !== null && value !== undefined
                            ? amount(value)
                            : '—'}
                    </span>
                </div>
                {data.ideal !== null && (
                    <div className="flex items-center justify-between gap-8">
                        <span className="text-muted-foreground">
                            {__('On-pace:')}
                        </span>
                        <span className="font-medium text-muted-foreground">
                            {amount(data.ideal)}
                        </span>
                    </div>
                )}
                <div className="border-t pt-1">
                    <div className="flex items-center justify-between gap-8">
                        <span className="font-medium">{__('Target:')}</span>
                        <span className="font-semibold">{amount(target)}</span>
                    </div>
                </div>
            </div>
        </div>
    );
}

export function SavingsGoalProgressChart({
    savingsGoal,
    stats,
    transactions,
    currencyCode,
}: Props) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    // Before the first month is over a flat projection would only say "never".
    const showProjection =
        stats.status !== 'starting' && stats.rate_per_day > 0;

    const chartData = useMemo<ChartDataPoint[]>(() => {
        const createdAt = startOfDay(parseISO(savingsGoal.created_at));
        const today = startOfDay(new Date());
        const target = savingsGoal.target_amount;
        // What was already put aside before the goal existed: the baseline every
        // line starts from, with linked transactions stacking on top.
        const initial = savingsGoal.initial_amount;
        const targetDate = savingsGoal.target_date
            ? startOfDay(parseISO(savingsGoal.target_date))
            : null;
        const rate = stats.rate_per_day;

        const byDate = new Map<string, number>();
        let earliest: Date | null = null;
        transactions.forEach((t) => {
            const day = startOfDay(parseISO(t.transaction_date));
            const key = toKey(day);
            byDate.set(
                key,
                (byDate.get(key) ?? 0) + savingsContributionAmount(t),
            );
            if (!earliest || day < earliest) {
                earliest = day;
            }
        });

        // Anchor the timeline on the earliest contribution when the goal was
        // created after money was already set aside, so the solid line includes
        // those contributions and joins the projection at today.
        const start = earliest && earliest < createdAt ? earliest : createdAt;

        let savedToday = initial;
        byDate.forEach((amount, key) => {
            if (parseISO(key) <= today) {
                savedToday += amount;
            }
        });

        // How far the dotted projection runs: to the target date when set,
        // otherwise until it crosses the target at the current rate (min 14 days).
        let end: Date;
        if (targetDate) {
            end = targetDate > today ? targetDate : today;
        } else {
            let horizon = 14;
            if (rate > 0 && savedToday < target) {
                horizon = Math.max(14, Math.ceil((target - savedToday) / rate));
            }
            end = addDays(today, horizon);
        }

        const totalDays = targetDate
            ? Math.max(1, differenceInCalendarDays(targetDate, start))
            : null;

        // ponytail: one point per day. A multi-year goal renders more points but
        // stays well within Recharts' comfort zone for a personal-finance app.
        const data: ChartDataPoint[] = [];
        let cumulative = initial;
        let cursor = start;

        while (cursor <= end) {
            const key = toKey(cursor);
            const isPastOrToday = cursor <= today;
            const daysFromToday = differenceInCalendarDays(cursor, today);
            const daysFromStart = differenceInCalendarDays(cursor, start);

            if (isPastOrToday) {
                cumulative += byDate.get(key) ?? 0;
            }

            data.push({
                date: key,
                saved: isPastOrToday ? cumulative : null,
                projected:
                    daysFromToday >= 0
                        ? Math.round(savedToday + rate * daysFromToday)
                        : null,
                ideal:
                    totalDays !== null
                        ? Math.min(
                              target,
                              Math.round(
                                  initial +
                                      ((target - initial) * daysFromStart) /
                                          totalDays,
                              ),
                          )
                        : null,
                target,
            });

            cursor = addDays(cursor, 1);
        }

        return data;
    }, [savingsGoal, stats, transactions]);

    // The plan's monthly pace: the ideal line's slope, in 30-day months.
    const planPerMonth = useMemo(() => {
        const first = chartData.find((point) => point.ideal !== null);
        const last = chartData[chartData.length - 1];

        if (!first || !last || last.ideal === null) {
            return null;
        }

        const days = differenceInCalendarDays(
            parseISO(last.date),
            parseISO(first.date),
        );

        return days > 0
            ? Math.round(((last.ideal - (first.ideal ?? 0)) / days) * 30)
            : null;
    }, [chartData]);

    const targetAmount = savingsGoal.target_amount;

    // Zero, halfway and the top: the target, or whatever the lines reach past
    // it. Compact ticks rounded a $5,000 target's quarters to uneven thousands.
    const yTicks = useMemo(() => {
        const values = chartData.flatMap((point) =>
            [point.saved, point.projected, point.ideal].filter(
                (value): value is number => value !== null,
            ),
        );
        const top = Math.max(targetAmount, ...values);
        const bottom = Math.min(0, ...values);

        return bottom < 0 ? [bottom, 0, top] : [0, Math.round(top / 2), top];
    }, [chartData, targetAmount]);

    const chartConfig = {
        saved: { label: __('Saved'), color: 'var(--spent)' },
        // Only in the legend while its line is drawn.
        ...(showProjection
            ? {
                  projected: {
                      label: __('At your current pace'),
                      color: 'var(--spent)',
                  },
              }
            : {}),
        ideal: {
            label:
                planPerMonth !== null && planPerMonth > 0
                    ? __('Plan: :amount a month', {
                          amount: formatAmount(planPerMonth, currencyCode),
                      })
                    : __('Your plan'),
            color: 'var(--spent-prev)',
        },
        target: {
            label: __('Target :amount', {
                amount: formatAmount(targetAmount, currencyCode),
            }),
            color: 'var(--color-muted-foreground)',
        },
    } satisfies ChartConfig;

    const todayMarker = toKey(new Date());

    return (
        <Card>
            <CardHeader>
                <CardTitle>{__('Progress')}</CardTitle>
                <CardDescription>
                    {__('Your plan to reach :amount, and what you have saved', {
                        amount: formatAmount(targetAmount, currencyCode),
                    })}
                </CardDescription>
            </CardHeader>
            <CardContent className="px-6 pt-0">
                <ChartContainer
                    config={chartConfig}
                    className="h-[320px] w-full"
                >
                    <AreaChart
                        data={chartData}
                        // Room for half of the last date, centred on the chart's edge.
                        margin={{ top: 8, right: 40, bottom: 0, left: 0 }}
                    >
                        <defs>
                            <linearGradient
                                id="fillSaved"
                                x1="0"
                                y1="0"
                                x2="0"
                                y2="1"
                            >
                                <stop
                                    offset="0%"
                                    stopColor="var(--color-saved)"
                                    stopOpacity={0.8}
                                />
                                <stop
                                    offset="50%"
                                    stopColor="var(--color-saved)"
                                    stopOpacity={0.4}
                                />
                                <stop
                                    offset="100%"
                                    stopColor="var(--color-saved)"
                                    stopOpacity={0.05}
                                />
                            </linearGradient>
                        </defs>
                        <XAxis
                            dataKey="date"
                            tickLine={false}
                            axisLine={false}
                            tickMargin={8}
                            minTickGap={48}
                            interval="preserveStartEnd"
                            tickFormatter={(value) =>
                                formatDate(value, 'MMM d, yyyy', locale)
                            }
                        />
                        <YAxis
                            tickLine={false}
                            axisLine={false}
                            width={72}
                            domain={[yTicks[0], yTicks[yTicks.length - 1]]}
                            ticks={yTicks}
                            tickFormatter={(value: number) =>
                                formatAmount(value, currencyCode, {
                                    fractionDigits: 0,
                                })
                            }
                        />
                        <ChartLegend
                            verticalAlign="top"
                            content={<ChartLegendContent verticalAlign="top" />}
                        />

                        <ChartTooltip
                            content={
                                <CustomTooltip
                                    currencyCode={currencyCode}
                                    locale={locale}
                                    target={savingsGoal.target_amount}
                                />
                            }
                        />

                        <ReferenceLine
                            x={todayMarker}
                            stroke="var(--color-foreground)"
                            strokeWidth={1}
                            strokeDasharray="4 4"
                            label={{
                                value: __('Today'),
                                // Inside, past the line: centred on it, the word
                                // was cut in half when today sits at the edge.
                                position: 'insideTopLeft',
                                fontSize: 12,
                                fill: 'var(--color-muted-foreground)',
                            }}
                        />

                        <Area
                            dataKey="saved"
                            type="monotone"
                            fill="url(#fillSaved)"
                            stroke="var(--color-saved)"
                            strokeWidth={2}
                            dot={false}
                            activeDot={{ r: 6 }}
                            fillOpacity={1}
                            connectNulls={false}
                        />

                        {showProjection && (
                            <Line
                                dataKey="projected"
                                type="monotone"
                                stroke="var(--color-saved)"
                                strokeWidth={2}
                                strokeDasharray="6 4"
                                dot={false}
                                activeDot={{ r: 4 }}
                                connectNulls={false}
                            />
                        )}

                        <Line
                            dataKey="ideal"
                            type="monotone"
                            stroke="var(--color-ideal)"
                            strokeWidth={2}
                            strokeDasharray="2 4"
                            dot={false}
                            activeDot={false}
                            connectNulls={false}
                        />

                        <Line
                            dataKey="target"
                            type="linear"
                            stroke="var(--color-target)"
                            strokeWidth={1}
                            strokeDasharray="4 4"
                            dot={false}
                            activeDot={false}
                        />
                    </AreaChart>
                </ChartContainer>
            </CardContent>
        </Card>
    );
}
