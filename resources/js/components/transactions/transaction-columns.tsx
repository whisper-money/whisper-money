import { __ } from '@/utils/i18n';
import { MoreHorizontal } from 'lucide-react';

import { CategoryCell } from '@/components/transactions/category-cell';
import {
    accountColumn,
    amountColumn,
    categoryColumn,
    descriptionColumn,
    type DisplayRow,
    type TransactionColumn,
    visibilityColumns,
} from '@/components/transactions/transaction-base-columns';
import { TransactionRowDropdownMenuContent } from '@/components/transactions/transaction-row-dropdown-menu';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
    DropdownMenu,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
    getTransactionRowActions,
    type RecurringPanel,
} from '@/lib/transaction-row-actions';
import {
    type Account,
    type Bank,
    type CreditCardPayment,
} from '@/types/account';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { type ReactNode } from 'react';

interface CreateColumnsOptions {
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    onEdit: (transaction: ServerTransaction) => void;
    onDuplicate: (transaction: ServerTransaction) => void;
    onDelete: (transaction: ServerTransaction) => void;
    onUpdate: (transaction: ServerTransaction) => void;
    onCategorized?: (
        transaction: ServerTransaction,
        category: Category,
        source: 'transaction_table',
    ) => void;
    onReEvaluateRules: (transaction: ServerTransaction) => void;
    onAutomate: (transaction: ServerTransaction) => void;
    onSplit: (transaction: ServerTransaction) => void;
    onUnsplit: (transaction: ServerTransaction) => void;
    onShare: (transaction: ServerTransaction) => void;
    onAddToRecurringCharge: (transaction: ServerTransaction) => void;
    recurringPanel?: RecurringPanel;
    /** Ids of transactions AI is categorizing in the background right now. */
    categorizingIds?: Set<string>;
    /** A label every row already carries, so showing it would say nothing. */
    hiddenLabelId?: string;
    /**
     * Credit card repayments by transaction id, with the statement each one
     * pays. Only the credit card account page passes it.
     */
    statementPayments?: Map<string, CreditCardPayment>;
    /** How each row reads, apart from what it holds. */
    displayRow?: DisplayRow;
    /** A short tag after a row's description, or nothing. */
    badgeOf?: (transaction: ServerTransaction) => string | null | undefined;
    /**
     * Something to click right after a row's description (an icon button),
     * or nothing.
     */
    markOf?: (transaction: ServerTransaction) => ReactNode;
}

export function createTransactionColumns({
    categories,
    accounts,
    banks,
    labels,
    onEdit,
    onDuplicate,
    onDelete,
    onUpdate,
    onCategorized,
    onReEvaluateRules,
    onAutomate,
    onSplit,
    onUnsplit,
    onShare,
    onAddToRecurringCharge,
    recurringPanel,
    categorizingIds,
    hiddenLabelId,
    statementPayments,
    displayRow,
    badgeOf,
    markOf,
}: CreateColumnsOptions): TransactionColumn[] {
    return [
        {
            id: 'select',
            header: ({ table }) => (
                <Checkbox
                    checked={
                        table.getIsAllPageRowsSelected() ||
                        (table.getIsSomePageRowsSelected() && 'indeterminate')
                    }
                    className="ml-2"
                    onCheckedChange={(value) =>
                        table.toggleAllPageRowsSelected(!!value)
                    }
                    aria-label={__('Select all')}
                />
            ),

            cell: ({ row }) => (
                <Checkbox
                    checked={row.getIsSelected()}
                    className="ml-2"
                    onCheckedChange={(value) => row.toggleSelected(!!value)}
                    onClick={(e) => e.stopPropagation()}
                    aria-label={__('Select row')}
                />
            ),

            enableHiding: false,
        },
        categoryColumn((transaction) => (
            <CategoryCell
                transaction={transaction}
                categories={categories}
                accounts={accounts}
                banks={banks}
                onUpdate={onUpdate}
                onCategorized={onCategorized}
                className="relative -top-0.5 max-w-[150px] md:max-w-[180px]"
                withoutChevronIcon
                isCategorizing={categorizingIds?.has(transaction.id)}
            />
        )),
        accountColumn(displayRow),
        descriptionColumn({
            categories,
            labels,
            hiddenLabelId,
            statementPayments,
            onUnsplit,
            displayRow,
            badgeOf,
            markOf,
        }),
        {
            accessorKey: 'creditor_name',
            meta: {
                label: __('Creditor'),
                cellClassName: 'max-w-[180px] whitespace-normal',
            },
            header: () => __('Creditor'),
            cell: ({ row }) => {
                const creditorName = row.original.creditor_name;

                return creditorName ? (
                    <div className="truncate">{creditorName}</div>
                ) : (
                    <div className="text-muted-foreground">—</div>
                );
            },
            enableHiding: true,
        },
        {
            accessorKey: 'debtor_name',
            meta: {
                label: __('Debtor'),
                cellClassName: 'max-w-[180px] whitespace-normal',
            },
            header: () => __('Debtor'),
            cell: ({ row }) => {
                const debtorName = row.original.debtor_name;

                return debtorName ? (
                    <div className="truncate">{debtorName}</div>
                ) : (
                    <div className="text-muted-foreground">—</div>
                );
            },
            enableHiding: true,
        },
        amountColumn(),
        {
            id: 'actions',
            enableHiding: false,
            meta: {
                cellClassName:
                    '!w-[45px] !max-w-[45px] !min-w-[45px] whitespace-normal',
            },
            cell: ({ row }) => {
                const transaction = row.original;

                return (
                    <div className="relative -top-0.5 flex w-[35px] items-center justify-center">
                        <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                                <Button
                                    variant="ghost"
                                    className="h-[24px] w-8 p-0"
                                    onClick={(e) => e.stopPropagation()}
                                    data-transaction-menu={transaction.id}
                                >
                                    <span className="sr-only">
                                        {__('Open menu')}
                                    </span>
                                    <MoreHorizontal className="h-4 w-4" />
                                </Button>
                            </DropdownMenuTrigger>
                            <TransactionRowDropdownMenuContent
                                align="end"
                                actions={getTransactionRowActions({
                                    transaction,
                                    onEdit,
                                    onDuplicate,
                                    onReEvaluateRules,
                                    onAutomate,
                                    onDelete,
                                    onSplit,
                                    onUnsplit,
                                    onShare,
                                    onAddToRecurringCharge,
                                    recurringPanel,
                                })}
                            />
                        </DropdownMenu>
                    </div>
                );
            },
        },
        ...visibilityColumns(),
    ];
}
