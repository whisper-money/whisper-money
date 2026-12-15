import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import {
    Tooltip,
    TooltipContent,
    TooltipTrigger,
} from '@/components/ui/tooltip';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { formatSharePercentage, rowShare } from '@/lib/transaction-share';
import { cn } from '@/lib/utils';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { Users } from 'lucide-react';

/*
 * Kept free of the editable cells and `router`, like the base columns it is
 * drawn from (see transaction-base-columns.tsx).
 */

/**
 * The user's share of a row as a chip: a dashed outline while it comes from
 * the account, filled once it is set on the transaction itself.
 */
export function TransactionShareChip({
    percentage,
    overridden,
    className,
}: {
    percentage: number;
    overridden: boolean;
    className?: string;
}) {
    const locale = useLocale();
    const share = formatSharePercentage(percentage, locale);
    const explanation = overridden
        ? __('Your share, set on this transaction: :share', { share })
        : __("Your share, from the account's: :share", { share });

    return (
        <Tooltip>
            <TooltipTrigger asChild>
                <Badge
                    variant={overridden ? 'default' : 'outline'}
                    className={cn(
                        'h-5 rounded-full px-1.5 font-mono text-[11px] font-normal',
                        !overridden &&
                            'border-dashed border-muted-foreground/70 text-muted-foreground',
                        className,
                    )}
                    data-testid="transaction-share-chip"
                    data-share-source={overridden ? 'transaction' : 'account'}
                >
                    <Users aria-hidden />
                    <span aria-hidden>{share}</span>
                    <span className="sr-only">{explanation}</span>
                </Badge>
            </TooltipTrigger>
            <TooltipContent>{explanation}</TooltipContent>
        </Tooltip>
    );
}

/** "of 84,00 €": the full amount under the user's part of it. */
export function TransactionShareTotal({
    amount,
    currencyCode,
    className,
}: {
    /** The transaction's full amount in minor units; its sign is dropped. */
    amount: number;
    currencyCode: string;
    className?: string;
}) {
    const { formatAmount } = useFormatAmount();

    return (
        <span
            className={cn('font-mono text-xs text-muted-foreground', className)}
            data-testid="transaction-share-total"
        >
            {__('of :total', {
                total: formatAmount(Math.abs(amount), currencyCode),
            })}
        </span>
    );
}

/**
 * The Amount cell: the full amount, or, for a row that counts only partly
 * (or carries its own share), the user's part with the total under it.
 */
export function TransactionAmount({
    transaction,
    showShare,
}: {
    transaction: ServerTransaction;
    showShare: boolean;
}) {
    const { amount, currency_code: currencyCode } = transaction;
    const share = rowShare(transaction, showShare);

    const amountDisplay = (
        <AmountDisplay
            amountInCents={share.amount}
            currencyCode={currencyCode}
            variant="positive-highlight"
            highlightPositive={share.amount >= 0}
            monospace
        />
    );

    if (!share.shared) {
        return <div className="pl-4 text-right">{amountDisplay}</div>;
    }

    return (
        <div className="flex flex-col items-end gap-0.5 pl-4 text-right">
            <div className="flex items-center gap-2">
                <TransactionShareChip
                    percentage={share.percentage}
                    overridden={share.overridden}
                />
                {amountDisplay}
            </div>
            <TransactionShareTotal
                amount={amount}
                currencyCode={currencyCode}
                className="pr-1"
            />
        </div>
    );
}
