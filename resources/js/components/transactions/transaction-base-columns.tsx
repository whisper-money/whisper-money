import { BankLogo } from '@/components/bank-logo';
import { CategoryValue } from '@/components/shared/category-combobox';
import { LabelBadges } from '@/components/shared/label-combobox';
import { SplitOriginPopover } from '@/components/transactions/split-origin-popover';
import { StatementPaymentNote } from '@/components/transactions/statement-payment-note';
import {
    TransactionBadge,
    TransactionDescription,
} from '@/components/transactions/transaction-description';
import { AmountDisplay } from '@/components/ui/amount-display';
import { resolveTransactionLabels } from '@/lib/transaction-labels';
import { isSplitPart } from '@/lib/transaction-splits';
import { cn } from '@/lib/utils';
import { type CreditCardPayment } from '@/types/account';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { type ColumnDef } from '@tanstack/react-table';
import { type ReactNode } from 'react';

/*
 * The columns every transactions table draws, whatever it lets its rows do.
 * Kept apart from the editable cells and row menus (transaction-columns.tsx)
 * so a list that is only read, as in the chat client's widget preview, pulls
 * in none of the app they need.
 */

export type TransactionColumn = ColumnDef<ServerTransaction>;

/** The Category column, its cell drawn by `renderCell`: a picker or only the value. */
export function categoryColumn(
    renderCell: (transaction: ServerTransaction) => ReactNode,
): TransactionColumn {
    return {
        accessorKey: 'category_id',
        meta: {
            label: __('Category'),
            cellClassName:
                'pl-2 max-w-[170px] !sm:max-w-[170px] md:max-w-[190px] !min-w-[170px] whitespace-normal',
        },
        header: () => __('Category'),
        cell: ({ row }) => renderCell(row.original),
        enableHiding: true,
    };
}

/**
 * How a row reads, apart from what it holds: a copy with, say, the
 * description rewritten, drawn while edits still act on the row itself.
 */
export type DisplayRow = (transaction: ServerTransaction) => ServerTransaction;

const asHeld: DisplayRow = (transaction) => transaction;

export function accountColumn(
    displayRow: DisplayRow = asHeld,
): TransactionColumn {
    return {
        id: 'account',
        accessorKey: 'account',
        header: () => __('Account'),
        meta: {
            label: __('Account'),
            cellClassName: '!min-w-[125px] whitespace-normal',
        },
        cell: ({ row }) => {
            const transaction = displayRow(row.original);
            if (!transaction.account) {
                return <div className="text-muted-foreground">—</div>;
            }

            return (
                <div className="flex items-center gap-2">
                    <BankLogo
                        src={transaction.bank?.logo}
                        name={transaction.bank?.name}
                        className="h-5 w-5"
                    />
                    <span className="truncate">{transaction.account.name}</span>
                </div>
            );
        },
        enableHiding: true,
    };
}

export interface DescriptionColumnOptions {
    categories: Category[];
    labels: Label[];
    hiddenLabelId?: string;
    statementPayments?: Map<string, CreditCardPayment>;
    /** Without it a split part's mark offers no way to merge it back. */
    onUnsplit?: (transaction: ServerTransaction) => void;
    /** A short tag after a row's description, or nothing. */
    badgeOf?: (transaction: ServerTransaction) => string | null | undefined;
    /**
     * Something to click right after a row's description (an icon button),
     * or nothing.
     */
    markOf?: (transaction: ServerTransaction) => ReactNode;
    displayRow?: DisplayRow;
}

export function descriptionColumn({
    categories,
    labels,
    hiddenLabelId,
    statementPayments,
    onUnsplit,
    badgeOf,
    markOf,
    displayRow = asHeld,
}: DescriptionColumnOptions): TransactionColumn {
    return {
        accessorKey: 'description',
        meta: {
            label: __('Description'),
            cellClassName:
                'max-w-[200px] sm:max-w-[250px] md:max-w-[300px] md:w-full md:min-w-0 md:overflow-hidden whitespace-normal',
        },
        header: () => __('Description'),
        cell: ({ row, table }) => {
            const transaction = displayRow(row.original);
            const columnVisibility = table.getState().columnVisibility;

            const showLabels = columnVisibility.labels !== false;
            const showNotes = columnVisibility.notes !== false;

            const transactionLabels = resolveTransactionLabels(
                transaction,
                labels,
                hiddenLabelId,
            );

            const hasLabels = transactionLabels.length > 0;
            const hasNotes = !!transaction.notes;
            const statementPayment = statementPayments?.get(transaction.id);
            const badge = badgeOf?.(row.original);
            const mark = markOf?.(row.original);

            return (
                // The split mark sits in its own gutter, so everything
                // beside it — description, labels, notes — lines up exactly
                // as it does on a row that was never split.
                <div className="flex gap-1.5">
                    {onUnsplit && isSplitPart(row.original) && (
                        <SplitOriginPopover
                            transaction={row.original}
                            categories={categories}
                            onUnsplit={onUnsplit}
                        />
                    )}
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <div className="flex flex-row justify-between gap-1">
                            <div
                                className={cn(
                                    'flex-grow',
                                    mark
                                        ? 'flex min-w-0 items-center gap-1'
                                        : 'truncate',
                                )}
                            >
                                <TransactionDescription
                                    text={transaction.description}
                                    className={
                                        mark ? 'min-w-0 truncate' : undefined
                                    }
                                />
                                {mark}
                            </div>
                            {badge && <TransactionBadge text={badge} />}
                            {showLabels && hasLabels && (
                                <LabelBadges
                                    labels={transactionLabels}
                                    max={3}
                                />
                            )}
                        </div>
                        {statementPayment && (
                            <StatementPaymentNote payment={statementPayment} />
                        )}
                        {showNotes && hasNotes && (
                            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted-foreground">
                                <div className="truncate text-muted-foreground/80">
                                    <span>{transaction.notes}</span>
                                </div>
                            </div>
                        )}
                    </div>
                </div>
            );
        },
        enableHiding: false,
    };
}

export function amountColumn(): TransactionColumn {
    return {
        accessorKey: 'amount',
        meta: { label: __('Amount') },
        header: () => {
            return <div className="w-full text-right">{__('Amount')}</div>;
        },
        cell: ({ row }) => {
            const amountInCents = row.getValue('amount') as number;
            const currencyCode = row.original.currency_code;

            return (
                <div className="pl-4 text-right">
                    <AmountDisplay
                        amountInCents={amountInCents}
                        currencyCode={currencyCode}
                        variant="positive-highlight"
                        highlightPositive={amountInCents >= 0}
                        monospace
                    />
                </div>
            );
        },
        enableHiding: true,
    };
}

/** Virtual columns for visibility control only (not rendered as table columns). */
export function visibilityColumns(): TransactionColumn[] {
    return [
        {
            id: 'labels',
            accessorKey: 'label_ids',
            meta: { label: __('Labels'), isVirtual: true },
            header: () => null,
            cell: () => null,
            enableHiding: true,
        },
        {
            id: 'notes',
            accessorKey: 'notes',
            meta: { label: __('Notes'), isVirtual: true },
            header: () => null,
            cell: () => null,
            enableHiding: true,
        },
    ];
}

/**
 * The Category cell as it reads, with nothing to pick: what `CategoryCell`
 * draws in its closed picker, for a table whose rows are not edited in place.
 */
function ReadOnlyCategoryCell({
    transaction,
    categories,
}: {
    transaction: ServerTransaction;
    categories: Category[];
}) {
    const category =
        categories.find((c) => c.id === transaction.category_id) ?? null;

    return (
        <div
            className="relative -top-0.5 flex w-full max-w-[150px] items-center pr-2 pl-1 text-sm font-medium md:max-w-[180px]"
            data-testid="row-category"
        >
            <CategoryValue category={category} />
        </div>
    );
}

/**
 * The table's columns for a list that is only read: no checkbox, no row
 * menu and a Category cell with nothing to pick. Each row still opens, so
 * what to do with it is the row's to say.
 */
export function createReadOnlyTransactionColumns({
    categories,
    labels,
    hiddenLabelId,
    badgeOf,
}: Pick<
    DescriptionColumnOptions,
    'categories' | 'labels' | 'hiddenLabelId' | 'badgeOf'
>): ColumnDef<ServerTransaction>[] {
    return [
        categoryColumn((transaction) => (
            <ReadOnlyCategoryCell
                transaction={transaction}
                categories={categories}
            />
        )),
        accountColumn(),
        descriptionColumn({
            categories,
            labels,
            hiddenLabelId,
            badgeOf,
        }),
        amountColumn(),
        ...visibilityColumns(),
    ];
}
