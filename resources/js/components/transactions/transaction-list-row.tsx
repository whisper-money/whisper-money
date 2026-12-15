import { BankLogo } from '@/components/bank-logo';
import { CategoryIcon } from '@/components/shared/category-combobox';
import { LabelIcon } from '@/components/shared/label-icon';
import { SplitOriginPopover } from '@/components/transactions/split-origin-popover';
import { StatementPaymentNote } from '@/components/transactions/statement-payment-note';
import {
    TransactionBadge,
    TransactionDescription,
} from '@/components/transactions/transaction-description';
import {
    TransactionShareChip,
    TransactionShareTotal,
} from '@/components/transactions/transaction-share-amount';
import { AmountDisplay } from '@/components/ui/amount-display';
import { COMPACT_LIST_MUTED_TEXT, LIST_ROW } from '@/lib/compact-list-style';
import { resolveTransactionLabels } from '@/lib/transaction-labels';
import { rowShare } from '@/lib/transaction-share';
import { isSplitPart } from '@/lib/transaction-splits';
import { cn } from '@/lib/utils';
import { type CreditCardPayment } from '@/types/account';
import { type Category } from '@/types/category';
import { getLabelColorClasses, type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { Check, HelpCircle } from 'lucide-react';
import { type ComponentProps, type MouseEvent, type ReactNode } from 'react';

interface TransactionListRowProps extends Omit<
    ComponentProps<'div'>,
    'onClick' | 'children'
> {
    transaction: ServerTransaction;
    categories: Category[];
    labels: Label[];
    selected: boolean;
    /** Rows are being picked: a tap anywhere on the row toggles it. */
    selectionActive: boolean;
    /** Without it the category circle is only a picture: nothing to pick. */
    onToggleSelect?: (transaction: ServerTransaction) => void;
    /**
     * A tap on the row outside selection mode, i.e. edit. Without it the row
     * is read-only: no pointer, no hover, nothing to focus.
     */
    onOpen?: (transaction: ServerTransaction) => void;
    onUnsplit: (transaction: ServerTransaction) => void;
    /** A short tag after the description, e.g. a widget's "Purchase". */
    badge?: string;
    /** Something to click right after the description (an icon button). */
    mark?: ReactNode;
    /** AI is currently categorizing this transaction in the background. */
    isCategorizing?: boolean;
    /** A label every row already carries, so showing it would say nothing. */
    hiddenLabelId?: string;
    /** The statement this credit card repayment pays, if it is one. */
    statementPayment?: CreditCardPayment;
    /**
     * Show the user's share (the `TransactionShare` flag): a row that counts
     * only partly reads as their part, with its chip and the total.
     */
    showShare?: boolean;
}

/**
 * One transaction as a line of the compact list, for widths too narrow for
 * the table. Read-only apart from its circle: the category and everything else
 * change in the edit dialog a tap opens. Purely presentational: selection and
 * editing belong to whoever renders it.
 */
export function TransactionListRow({
    transaction,
    categories,
    labels,
    selected,
    selectionActive,
    onToggleSelect,
    onOpen,
    onUnsplit,
    isCategorizing,
    hiddenLabelId,
    statementPayment,
    showShare = false,
    badge,
    mark,
    className,
    ...props
}: TransactionListRowProps) {
    const share = rowShare(transaction, showShare);
    const category =
        categories.find((c) => c.id === transaction.category_id) ?? null;
    const transactionLabels = resolveTransactionLabels(
        transaction,
        labels,
        hiddenLabelId,
    );

    const isInteractive = selectionActive
        ? onToggleSelect !== undefined
        : onOpen !== undefined;

    function handleRowClick() {
        if (selectionActive) {
            onToggleSelect?.(transaction);
        } else {
            onOpen?.(transaction);
        }
    }

    const description = (
        <TransactionDescription text={transaction.description} />
    );

    return (
        <div
            {...props}
            onClick={handleRowClick}
            data-selected={selected || undefined}
            className={cn(
                LIST_ROW,
                'leading-[1.4] transition-colors',
                isInteractive && 'cursor-pointer select-none',
                selected
                    ? 'bg-primary/5 dark:bg-primary/10'
                    : isInteractive && 'hover:bg-muted/50',
                className,
            )}
            data-testid="transaction-list-row"
        >
            <SelectionCircle
                category={category}
                selected={selected}
                isCategorizing={isCategorizing}
                label={__('Select :description', {
                    description: transaction.description,
                })}
                onClick={
                    onToggleSelect &&
                    ((event) => {
                        event.stopPropagation();
                        onToggleSelect(transaction);
                    })
                }
            />

            <div
                // While selecting, a tap on the split mark reaches the row and
                // toggles it, rather than opening its popover.
                inert={selectionActive}
                className={cn(
                    'flex min-w-0 flex-1 flex-col gap-0.5',
                    selectionActive && 'pointer-events-none',
                )}
            >
                <div className="flex items-baseline gap-2">
                    {isSplitPart(transaction) && (
                        // Its popover renders in a portal, whose clicks still
                        // bubble through React to the row.
                        <span
                            className="self-center"
                            onClick={(event) => event.stopPropagation()}
                        >
                            <SplitOriginPopover
                                transaction={transaction}
                                categories={categories}
                                onUnsplit={onUnsplit}
                            />
                        </span>
                    )}
                    <span
                        className={cn(
                            'min-w-0 flex-1',
                            mark && 'flex items-center gap-1',
                        )}
                    >
                        {onOpen ? (
                            // The row's keyboard entry point: the click
                            // bubbles to the row, which opens it.
                            <button
                                type="button"
                                className={cn(
                                    'block min-w-0 truncate rounded-sm text-left text-[15px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring',
                                    !mark && 'w-full',
                                )}
                            >
                                {description}
                            </button>
                        ) : (
                            <span className="block min-w-0 truncate text-[15px] font-medium">
                                {description}
                            </span>
                        )}
                        {mark}
                    </span>
                    {badge && <TransactionBadge text={badge} />}
                    <AmountDisplay
                        amountInCents={share.amount}
                        currencyCode={transaction.currency_code}
                        variant="positive-highlight"
                        highlightPositive={share.amount > 0}
                        showSign
                        weight="medium"
                        monospace
                        // Cancels the px-1 `positive-highlight` gives every
                        // amount for its income pill, so the figure lines up
                        // with the row's edge; drop it with that variant.
                        className="-mr-1 shrink-0 text-[15px]"
                    />
                </div>

                <div
                    className={cn(
                        'flex min-w-0 items-center gap-1.5 overflow-hidden text-[13px] whitespace-nowrap',
                        COMPACT_LIST_MUTED_TEXT,
                    )}
                >
                    <CategoryName
                        category={category}
                        isCategorizing={isCategorizing}
                        // The share's chip and total must stay whole, so the
                        // category gives up room with the account.
                        className={
                            share.shared ? 'min-w-8 shrink truncate' : undefined
                        }
                    />
                    {transaction.account && (
                        <>
                            <span aria-hidden>·</span>
                            <BankLogo
                                src={transaction.bank?.logo}
                                name={transaction.bank?.name}
                                fallback="letter"
                                className="size-3.5 shrink-0 rounded text-[8px]"
                            />
                            <span className="min-w-8 truncate">
                                {transaction.account.name}
                            </span>
                        </>
                    )}
                    {share.shared && (
                        <>
                            <TransactionShareChip
                                percentage={share.percentage}
                                overridden={share.overridden}
                                className="h-[18px] shrink-0"
                            />
                            {/* Under the amount: the whole it is a part of. */}
                            <TransactionShareTotal
                                amount={transaction.amount}
                                currencyCode={transaction.currency_code}
                                className={cn(
                                    'ml-auto shrink-0 pl-2 text-[12px]',
                                    COMPACT_LIST_MUTED_TEXT,
                                )}
                            />
                        </>
                    )}
                </div>

                {transactionLabels.length > 0 && (
                    // Their own line, wrapping rather than truncating: a label
                    // cut to "Rec…" says nothing.
                    <div className="flex flex-wrap gap-1 pt-0.5">
                        {transactionLabels.map((label) => (
                            <CompactLabelChip key={label.id} label={label} />
                        ))}
                    </div>
                )}

                {transaction.notes && (
                    <span
                        className={cn(
                            'truncate text-[13px]',
                            COMPACT_LIST_MUTED_TEXT,
                        )}
                    >
                        {transaction.notes}
                    </span>
                )}

                {statementPayment && (
                    <StatementPaymentNote payment={statementPayment} />
                )}
            </div>
        </div>
    );
}

function CategoryName({
    category,
    isCategorizing,
    className,
}: {
    category: Category | null;
    isCategorizing?: boolean;
    className?: string;
}) {
    if (isCategorizing) {
        return (
            <span className={cn('shrink-0 animate-pulse', className)}>
                {__('Categorizing…')}
            </span>
        );
    }

    if (!category) {
        return (
            <span
                className={cn('shrink-0 font-medium text-warning', className)}
            >
                {__('Uncategorized')}
            </span>
        );
    }

    return <span className={cn('shrink-0', className)}>{category.name}</span>;
}

/**
 * The category's circle, which doubles as the row's checkbox: a 40px circle
 * in a 44px button, so a fingertip finds it.
 */
function SelectionCircle({
    category,
    selected,
    isCategorizing,
    label,
    onClick,
}: {
    category: Category | null;
    selected: boolean;
    isCategorizing?: boolean;
    label: string;
    /** Without it the circle only shows the category: a picture, not a button. */
    onClick?: (event: MouseEvent<HTMLButtonElement>) => void;
}) {
    const circle = 'size-10 shrink-0 rounded-full';
    const box =
        '-m-0.5 flex size-11 shrink-0 items-center justify-center self-start rounded-full';
    const face = (
        <CircleFace
            category={category}
            selected={selected}
            isCategorizing={isCategorizing}
            circle={circle}
        />
    );

    if (!onClick) {
        return (
            <span
                aria-hidden
                className={box}
                data-testid="transaction-row-circle"
            >
                {face}
            </span>
        );
    }

    return (
        <button
            type="button"
            aria-pressed={selected}
            aria-label={label}
            onClick={onClick}
            className={cn(
                box,
                'outline-none focus-visible:ring-2 focus-visible:ring-ring',
            )}
            data-testid="transaction-row-circle"
        >
            {face}
        </button>
    );
}

function CircleFace({
    category,
    selected,
    isCategorizing,
    circle,
}: {
    category: Category | null;
    selected: boolean;
    isCategorizing?: boolean;
    circle: string;
}) {
    return selected ? (
        <span
            className={cn(
                circle,
                'flex items-center justify-center bg-primary text-primary-foreground',
            )}
        >
            <Check className="size-[18px]" strokeWidth={3} />
        </span>
    ) : isCategorizing ? (
        <span className={cn(circle, 'block animate-pulse bg-muted')} />
    ) : category ? (
        <CategoryIcon
            category={category}
            className={circle}
            iconClassName="size-[18px] sm:size-[18px]"
        />
    ) : (
        <span
            className={cn(
                circle,
                'flex items-center justify-center border-[1.5px] border-dashed border-warning bg-background text-warning',
            )}
        >
            <HelpCircle className="size-[18px]" />
        </span>
    );
}

/** A label in its own colour, as the table's badge draws it, sized for the list. */
function CompactLabelChip({ label }: { label: Label }) {
    const colorClasses = getLabelColorClasses(label.color);

    return (
        <span
            className={cn(
                'inline-flex items-center gap-0.5 rounded-full px-1.5 py-px text-[11px] font-medium',
                colorClasses.bg,
                colorClasses.text,
            )}
        >
            <LabelIcon label={label} className="size-2.5 shrink-0" />
            {label.name}
        </span>
    );
}
