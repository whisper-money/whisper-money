import { WholeAmount } from '@/components/cashflow/summary-card-parts';
import { useLocale } from '@/hooks/use-locale';
import { percentChange } from '@/lib/cashflow-view';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { formatPercent } from '@/utils/percent';
import { TrendingDown, TrendingUp } from 'lucide-react';

interface ComparedChangeProps {
    current: number;
    previous: number;
    currency: string;
    /** Whether a rise is good news: income and net yes, expenses no. */
    riseIsFavorable: boolean;
    /** Also show the change in money, not just in percent. */
    withAmount?: boolean;
    className?: string;
}

/**
 * "▲ +$424 · +17%": how a figure moved against the period before.
 * Favourable in `success`, unfavourable in `muted-foreground`, never red.
 * A figure with nothing before it is "New", not an infinite rise.
 */
export function ComparedChange({
    current,
    previous,
    currency,
    riseIsFavorable,
    withAmount = false,
    className,
}: ComparedChangeProps) {
    const locale = useLocale();
    const diff = current - previous;

    if (diff === 0) {
        return (
            <span className={cn('text-muted-foreground', className)}>
                {__('No change')}
            </span>
        );
    }

    const rose = diff > 0;
    const Icon = rose ? TrendingUp : TrendingDown;
    const percent = percentChange(current, previous);

    return (
        <span
            className={cn(
                'inline-flex items-center gap-1 whitespace-nowrap tabular-nums',
                rose === riseIsFavorable
                    ? 'text-success'
                    : 'text-muted-foreground',
                className,
            )}
        >
            <Icon className="size-3.5 shrink-0" aria-hidden="true" />
            {withAmount && (
                <>
                    <span>
                        {rose ? '+' : ''}
                        <WholeAmount
                            amountInCents={diff}
                            currencyCode={currency}
                            className="text-inherit"
                        />
                    </span>
                    <span aria-hidden="true">·</span>
                </>
            )}
            <span>
                {percent === null
                    ? __('New')
                    : formatPercent(percent, locale, {
                          fractionDigits: 0,
                          signed: true,
                      })}
            </span>
        </span>
    );
}
