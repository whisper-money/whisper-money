import {
    type ChartConfig,
    ChartContainer,
    ChartTooltip,
} from '@/components/ui/chart';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { type RecurringChargeMonth } from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';

/** "1 charge", ":count charges". */
export function chargeCountLabel(count: number): string {
    return count === 1 ? __('1 charge') : __(':count charges', { count });
}

function MonthTooltip({
    active,
    payload,
    currencyCode,
}: {
    active?: boolean;
    payload?: { payload?: RecurringChargeMonth }[];
    currencyCode: string;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const month = payload?.[0]?.payload;

    if (!active || month === undefined) {
        return null;
    }

    return (
        <div className="rounded-lg border border-border/50 bg-background px-2.5 py-1.5 text-xs shadow-xl">
            <div className="text-muted-foreground first-letter:uppercase">
                {formatDate(`${month.month}-01`, 'MMMM yyyy', locale)}
            </div>
            <div className="font-medium tabular-nums">
                {month.count === 0
                    ? __('No charges')
                    : `${formatAmount(-month.amount, currencyCode)} · ${chargeCountLabel(month.count)}`}
            </div>
        </div>
    );
}

/**
 * What a charge took each calendar month, oldest first: one bar a month, a
 * month it took nothing left as an empty slot under its label.
 */
export function RecurringChargeChart({
    months,
    currencyCode,
}: {
    months: RecurringChargeMonth[];
    currencyCode: string;
}) {
    const locale = useLocale();
    const isMobile = useIsMobile();
    const { formatCompactAmount } = useFormatAmount();
    const chartConfig: ChartConfig = {
        amount: { label: __('Amount'), color: 'var(--color-chart-1)' },
    };

    const monthTick = (month: string): string => {
        const short = formatDate(`${month}-01`, 'MMM', locale).replace('.', '');

        return isMobile ? short.charAt(0).toUpperCase() : short;
    };

    return (
        <ChartContainer
            config={chartConfig}
            className="aspect-auto h-40 w-full md:h-44"
            data-test="recurring-charge-chart"
        >
            <BarChart
                accessibilityLayer
                data={months}
                margin={{ top: 4, right: 0, bottom: 0, left: 0 }}
            >
                <CartesianGrid vertical={false} />
                <XAxis
                    dataKey="month"
                    tickLine={false}
                    axisLine={false}
                    tickMargin={8}
                    interval={0}
                    tickFormatter={monthTick}
                />
                <YAxis
                    tickLine={false}
                    axisLine={false}
                    width={isMobile ? 0 : 48}
                    hide={isMobile}
                    tickCount={3}
                    tickFormatter={(value: number) =>
                        formatCompactAmount(value, currencyCode)
                    }
                />
                <ChartTooltip
                    cursor={false}
                    content={<MonthTooltip currencyCode={currencyCode} />}
                />
                <Bar
                    dataKey="amount"
                    fill="var(--color-amount)"
                    radius={[4, 4, 0, 0]}
                    maxBarSize={28}
                />
            </BarChart>
        </ChartContainer>
    );
}
