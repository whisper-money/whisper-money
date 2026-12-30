import { useBackCloses } from '@/hooks/use-back-closes';
import { type useDiscardWarning } from '@/hooks/use-discard-warning';
import {
    accountSharePercentage,
    withSharePercentage,
} from '@/lib/transaction-share';
import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';
import { useState } from 'react';

/**
 * The share the edit dialog holds until its Save, like every other field it
 * edits: what the transaction's own share will be (null follows the account's)
 * and whether the "My share" view is open over the form.
 */
export interface TransactionShareDraft {
    /** Off with no row to edit (while creating one). */
    enabled: boolean;
    percentage: number | null;
    accountShare: number;
    isViewOpen: boolean;
    openView: () => void;
    /** Back to the form, asking first when it would lose the share picked. */
    closeView: () => void;
    /** Takes the share picked in the view and goes back to the form. */
    apply: (percentage: number | null) => void;
    /** Whether closing would lose a share, applied or only picked in the view. */
    isDirty: boolean;
    setHasUnappliedPick: (hasUnappliedPick: boolean) => void;
    /** What Save sends: the share, only when it changed. */
    changes: () => { ownership_percentage?: number | null };
    /** The saved row with its share, as the update response leaves it out. */
    applyTo: (transaction: ServerTransaction) => ServerTransaction;
}

export function useTransactionShareDraft({
    transaction,
    accounts,
    open,
    leave,
}: {
    /** The row being edited; null while creating one. */
    transaction: ServerTransaction | null;
    accounts: Account[];
    open: boolean;
    /** The dialog's own (`useDiscardWarning`), as it shows one warning. */
    leave: ReturnType<typeof useDiscardWarning>['leave'];
}): TransactionShareDraft {
    const saved = transaction?.ownership_percentage ?? null;
    const [percentage, setPercentage] = useState<number | null>(saved);
    const [isViewOpen, setIsViewOpen] = useState(false);
    const [hasUnappliedPick, setHasUnappliedPick] = useState(false);

    // Every opening starts from the row as saved, on the form.
    const editedTransactionId = open && transaction ? transaction.id : null;
    const [previousEditedTransactionId, setPreviousEditedTransactionId] =
        useState(editedTransactionId);

    if (editedTransactionId !== previousEditedTransactionId) {
        setPreviousEditedTransactionId(editedTransactionId);
        setPercentage(saved);
        setIsViewOpen(false);
    }

    const enabled = transaction !== null;
    const accountShare = transaction
        ? accountSharePercentage(transaction, accounts)
        : 100;

    const closeView = () =>
        leave({
            hasChanges: hasUnappliedPick,
            proceed: () => setIsViewOpen(false),
            staysInDialog: true,
        });

    // A phone's back leaves the view for the form, not the dialog.
    useBackCloses(open && enabled && isViewOpen, closeView);

    const changed = enabled && percentage !== saved;

    return {
        enabled,
        percentage,
        accountShare,
        isViewOpen: enabled && isViewOpen,
        openView: () => setIsViewOpen(true),
        closeView,
        apply: (picked) => {
            setPercentage(picked);
            setIsViewOpen(false);
        },
        isDirty: changed || hasUnappliedPick,
        setHasUnappliedPick,
        changes: () => (changed ? { ownership_percentage: percentage } : {}),
        applyTo: (row) =>
            changed ? withSharePercentage(row, percentage, accountShare) : row,
    };
}
