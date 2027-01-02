import { AutomateCategorizationDialog } from '@/components/automation-rules/automate-categorization-dialog';
import { PostSaveApplyRulePrompt } from '@/components/automation-rules/post-save-apply-rule-prompt';
import { EditTransactionDialog } from '@/components/transactions/edit-transaction-dialog';
import { RecurringChargePicker } from '@/components/transactions/recurring-charge-picker';
import { SplitTransactionDialog } from '@/components/transactions/split-transaction-dialog';
import { TransactionShareDialog } from '@/components/transactions/transaction-share-dialog';
import { UnsplitTransactionDialog } from '@/components/transactions/unsplit-transaction-dialog';
import { type TransactionRowEditing } from '@/hooks/use-transaction-row-editing';
import { type Account, type Bank } from '@/types/account';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';

interface TransactionRowDialogsProps {
    editing: TransactionRowEditing;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    automationRules: AutomationRule[];
    /** Brings the new row in once a duplicate is saved. */
    onDuplicated: () => void;
    /**
     * Asks the server for the rows again once a split is made or merged back,
     * after the table has already swapped them in place; for sources that can
     * (see `TransactionTableSource.refreshRows`). Never a full page load: the
     * dialog closing takes its history entry back (`useBackCloses`), and that
     * pop aborts a reload started just before it.
     */
    onSplitChanged?: () => void;
    /** Brings in what a rule just applied to existing transactions changed. */
    onRuleApplied: () => void;
}

/**
 * The dialogs a row action opens: edit, duplicate, split, merge back, my
 * share, add to a recurring charge and automate. Delete is not here, as it shares its confirmation with the bulk
 * delete of each table.
 */
export function TransactionRowDialogs({
    editing,
    categories,
    accounts,
    banks,
    automationRules,
    onDuplicated,
    onSplitChanged,
    onRuleApplied,
}: TransactionRowDialogsProps) {
    return (
        <>
            <EditTransactionDialog
                transaction={editing.editTransaction}
                categories={categories}
                accounts={accounts}
                banks={banks}
                labels={editing.labels}
                automationRules={automationRules}
                open={!!editing.editTransaction}
                onOpenChange={(open) =>
                    !open && editing.setEditTransaction(null)
                }
                onSuccess={editing.updateTransaction}
                onCategorized={editing.handleCategorized}
                onLabelCreated={editing.handleLabelCreated}
                onSplit={editing.setSplitTransaction}
                rowActions={editing.dialogRowActions}
                mode="edit"
            />

            <SplitTransactionDialog
                transaction={editing.splitTransaction}
                categories={categories}
                labels={editing.labels}
                open={!!editing.splitTransaction}
                onOpenChange={(open) =>
                    !open && editing.setSplitTransaction(null)
                }
                onSuccess={(parts) => {
                    if (editing.splitTransaction) {
                        editing.showSplit(editing.splitTransaction.id, parts);
                    }
                    onSplitChanged?.();
                }}
                onLabelCreated={editing.handleLabelCreated}
            />

            <UnsplitTransactionDialog
                transaction={editing.unsplitTransaction}
                categories={categories}
                onOpenChange={(open) =>
                    !open && editing.setUnsplitTransaction(null)
                }
                onSuccess={(original) => {
                    editing.showMergedBack(original);
                    onSplitChanged?.();
                }}
            />

            <EditTransactionDialog
                transaction={null}
                categories={categories}
                accounts={accounts}
                banks={banks}
                labels={editing.labels}
                automationRules={automationRules}
                open={!!editing.duplicateTransaction}
                onOpenChange={(open) =>
                    !open && editing.setDuplicateTransaction(null)
                }
                onSuccess={onDuplicated}
                onLabelCreated={editing.handleLabelCreated}
                mode="create"
                duplicateFrom={editing.duplicateTransaction}
            />

            <TransactionShareDialog
                transaction={editing.shareTransaction}
                accounts={accounts}
                onOpenChange={(open) =>
                    !open && editing.setShareTransaction(null)
                }
                onSaved={editing.updateTransaction}
            />

            <RecurringChargePicker
                transaction={editing.recurringTransaction}
                open={editing.recurringPickerOpen}
                onClose={() => editing.setRecurringPickerOpen(false)}
                viewCharge={editing.rowActions.recurringPanel?.open}
            />

            <AutomateCategorizationDialog
                open={editing.automateDialogOpen}
                candidate={editing.automateCandidate}
                categories={categories}
                onOpenChange={editing.setAutomateDialogOpen}
            />

            <PostSaveApplyRulePrompt onApplied={onRuleApplied} />
        </>
    );
}
