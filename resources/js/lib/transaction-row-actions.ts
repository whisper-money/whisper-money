import { effectiveSharePercentage } from '@/lib/transaction-share';
import { canSplit, isSplitPart } from '@/lib/transaction-splits';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { type LucideIcon, Users } from 'lucide-react';

export interface TransactionRowAction {
    id: string;
    label: string;
    onSelect: () => void;
    variant?: 'destructive';
    /** Draw a separator above this item. */
    separated?: boolean;
    icon?: LucideIcon;
    /** A percentage shown muted at the end of the item. */
    percentage?: number;
    /** Opens over the edit dialog, which stays with whatever was typed in it. */
    keepsDialog?: boolean;
}

/** The page's "Recurring charges" panel, for the tables that have one. */
export interface RecurringPanel {
    /** The charge the transaction makes up, null when it is in none. */
    chargeKeyOf: (transaction: ServerTransaction) => string | null;
    open: (chargeKey: string) => void;
}

/** What each row action calls, handed down by the page that owns the dialogs. */
export interface TransactionRowActionHandlers {
    onEdit: (transaction: ServerTransaction) => void;
    onDuplicate: (transaction: ServerTransaction) => void;
    onReEvaluateRules: (transaction: ServerTransaction) => void;
    onAutomate: (transaction: ServerTransaction) => void;
    onDelete: (transaction: ServerTransaction) => void;
    onSplit: (transaction: ServerTransaction) => void;
    onUnsplit: (transaction: ServerTransaction) => void;
    onShare: (transaction: ServerTransaction) => void;
    onAddToRecurringCharge: (transaction: ServerTransaction) => void;
    recurringPanel?: RecurringPanel;
}

interface TransactionRowActionsOptions extends TransactionRowActionHandlers {
    transaction: ServerTransaction;
}

/**
 * What a row offers, shared by the dropdown in the actions column and the
 * right-click menu on the row itself, so the two can never drift apart.
 */
export function getTransactionRowActions({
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
}: TransactionRowActionsOptions): TransactionRowAction[] {
    const actions: TransactionRowAction[] = [
        {
            id: 'edit',
            label: __('Edit'),
            onSelect: () => onEdit(transaction),
        },
    ];

    // A part of a split only makes sense next to the other parts.
    if (!isSplitPart(transaction)) {
        actions.push({
            id: 'duplicate',
            label: __('Duplicate'),
            onSelect: () => onDuplicate(transaction),
        });
    }

    if (canSplit(transaction)) {
        actions.push({
            id: 'split',
            label: __('Split'),
            onSelect: () => onSplit(transaction),
        });
    }

    actions.push({
        id: 'share',
        label: __('My share…'),
        onSelect: () => onShare(transaction),
        icon: Users,
        percentage: effectiveSharePercentage(transaction),
    });

    const chargeKey = recurringPanel?.chargeKeyOf(transaction) ?? null;

    if (recurringPanel && chargeKey !== null) {
        actions.push({
            id: 'view-recurring-charge',
            label: __('View recurring charge'),
            onSelect: () => recurringPanel.open(chargeKey),
            keepsDialog: true,
        });
    } else if (transaction.amount < 0 && transaction.description.trim()) {
        actions.push({
            id: 'add-to-recurring-charge',
            label: __('Add to a recurring charge'),
            onSelect: () => onAddToRecurringCharge(transaction),
            keepsDialog: true,
        });
    }

    actions.push(
        {
            id: 're-evaluate-rules',
            label: __('Apply rules'),
            onSelect: () => onReEvaluateRules(transaction),
        },
        {
            id: 'automate',
            label: __('Create rule'),
            onSelect: () => onAutomate(transaction),
        },
    );

    // One part of a split cannot be deleted on its own: the rest would stop
    // adding up to what the account actually moved. Merging back is the way out.
    if (isSplitPart(transaction)) {
        actions.push({
            id: 'unsplit',
            label: __('Merge the split back'),
            onSelect: () => onUnsplit(transaction),
            separated: true,
        });

        return actions;
    }

    actions.push({
        id: 'delete',
        label: __('Delete'),
        onSelect: () => onDelete(transaction),
        variant: 'destructive',
    });

    return actions;
}
