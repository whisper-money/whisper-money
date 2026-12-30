import {
    TransactionShareForm,
    useTransactionShareForm,
} from '@/components/transactions/transaction-share-form';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import {
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { useLocale } from '@/hooks/use-locale';
import { formatSharePercentage } from '@/lib/transaction-share';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { useEffect } from 'react';

interface TransactionSharePanelProps {
    transaction: ServerTransaction;
    /** The share being edited: the transaction's own, or null for the account's. */
    percentage: number | null;
    accountShare: number;
    accountName?: string;
    /** The share picked, null to follow the account's again. */
    onApply: (percentage: number | null) => void;
    onBack: () => void;
    /** Tells whether the view holds a share that was picked but not applied. */
    onPickedChange: (hasUnappliedPick: boolean) => void;
}

/**
 * The edit dialog's "My share" view: the share form with a way back. It only
 * hands the share back to the dialog, which saves it with everything else.
 */
export function TransactionSharePanel({
    transaction,
    percentage,
    accountShare,
    accountName,
    onApply,
    onBack,
    onPickedChange,
}: TransactionSharePanelProps) {
    const locale = useLocale();
    const form = useTransactionShareForm(percentage ?? accountShare);
    const hasUnappliedPick =
        form.percentage !== null &&
        form.percentage !== (percentage ?? accountShare);

    useEffect(() => {
        onPickedChange(hasUnappliedPick);

        return () => onPickedChange(false);
    }, [hasUnappliedPick, onPickedChange]);

    return (
        <form
            className="flex min-w-0 flex-col gap-5"
            data-testid="transaction-share-panel"
            onSubmit={(event) => {
                event.preventDefault();

                if (form.percentage !== null) {
                    onApply(form.percentage);
                }
            }}
        >
            <DialogHeader className="flex-row items-center gap-1">
                <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="-ml-3 size-11 shrink-0"
                    aria-label={__('Back')}
                    onClick={onBack}
                >
                    <ChevronLeft className="size-5" />
                </Button>
                <div className="flex min-w-0 flex-col gap-0.5">
                    <DialogTitle>{__('My share')}</DialogTitle>
                    <DialogDescription className="flex min-w-0 gap-1">
                        <span className="truncate">
                            {transaction.description}
                        </span>
                        <span aria-hidden>·</span>
                        <AmountDisplay
                            amountInCents={transaction.amount}
                            currencyCode={transaction.currency_code}
                            className="shrink-0"
                            monospace
                        />
                    </DialogDescription>
                </div>
            </DialogHeader>

            <TransactionShareForm
                form={form}
                amount={transaction.amount}
                currencyCode={transaction.currency_code}
                accountName={accountName}
                accountShare={accountShare}
            />

            <div className="flex flex-col gap-2">
                <Button
                    type="submit"
                    className="h-12 w-full md:h-10"
                    disabled={form.percentage === null}
                    data-testid="transaction-share-apply"
                >
                    {__('Apply')}
                </Button>
                <Button
                    type="button"
                    variant="ghost"
                    className="h-11 w-full text-muted-foreground md:h-9"
                    // Already the account's: there is no share of its own to drop.
                    disabled={percentage === null}
                    onClick={() => onApply(null)}
                >
                    {__("Use the account's (:share)", {
                        share: formatSharePercentage(accountShare, locale),
                    })}
                </Button>
            </div>
        </form>
    );
}

/**
 * The edit dialog's "My share" row, one line of its "How it counts" group:
 * where the share comes from, what it is, and a way into the view that
 * changes it.
 */
export function TransactionShareRow({
    percentage,
    accountShare,
    disabled = false,
    onOpen,
}: {
    percentage: number | null;
    accountShare: number;
    disabled?: boolean;
    onOpen: () => void;
}) {
    const locale = useLocale();

    return (
        <button
            type="button"
            onClick={onOpen}
            disabled={disabled}
            className="flex min-h-12 w-full items-center gap-3 px-3 py-2 text-left outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset disabled:pointer-events-none disabled:opacity-50"
            data-testid="transaction-share-row"
        >
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="text-sm text-muted-foreground">
                    {__('My share')}
                </span>
                <span className="text-xs text-muted-foreground">
                    {percentage === null
                        ? __('Same as the account')
                        : __('Changed on this transaction')}
                </span>
            </span>
            <span className="shrink-0 font-mono text-sm">
                {formatSharePercentage(percentage ?? accountShare, locale)}
            </span>
            <ChevronRight
                aria-hidden
                className="size-4 shrink-0 text-muted-foreground"
            />
        </button>
    );
}
