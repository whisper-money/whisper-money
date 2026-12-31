import { DiscardChangesDialog } from '@/components/transactions/discard-changes-dialog';
import {
    TransactionShareForm,
    useTransactionShareForm,
} from '@/components/transactions/transaction-share-form';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { useDiscardWarning } from '@/hooks/use-discard-warning';
import { useLocale } from '@/hooks/use-locale';
import {
    accountSharePercentage,
    effectiveSharePercentage,
    formatSharePercentage,
    hasShareOverride,
    withSharePercentage,
} from '@/lib/transaction-share';
import { transactionSyncService } from '@/services/transaction-sync';
import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { parseISO } from 'date-fns';
import { useState } from 'react';
import { toast } from 'sonner';

interface TransactionShareDialogProps {
    transaction: ServerTransaction | null;
    accounts: Account[];
    onOpenChange: (open: boolean) => void;
    /** The row with its new share, once the server has it. */
    onSaved: (transaction: ServerTransaction) => void;
}

/**
 * "My share of this transaction": sets the user's share of one row,
 * overriding its account's, or hands it back to the account's.
 */
export function TransactionShareDialog({
    transaction,
    accounts,
    onOpenChange,
    onSaved,
}: TransactionShareDialogProps) {
    return (
        transaction && (
            // Keyed so another row opens on its own share, not the last one's.
            <OpenTransactionShareDialog
                key={transaction.id}
                transaction={transaction}
                accounts={accounts}
                onOpenChange={onOpenChange}
                onSaved={onSaved}
            />
        )
    );
}

function OpenTransactionShareDialog({
    transaction,
    accounts,
    onOpenChange,
    onSaved,
}: TransactionShareDialogProps & { transaction: ServerTransaction }) {
    const locale = useLocale();
    const form = useTransactionShareForm(
        effectiveSharePercentage(transaction, accounts),
    );
    const [isSaving, setIsSaving] = useState(false);
    const discard = useDiscardWarning({ isSaving });
    const leave = () =>
        discard.leave({
            hasChanges: form.isChanged,
            proceed: () => onOpenChange(false),
        });
    const accountShare = accountSharePercentage(transaction, accounts);
    const accountName =
        transaction.account?.name ??
        accounts.find((account) => account.id === transaction.account_id)?.name;

    const save = async (percentage: number | null) => {
        setIsSaving(true);

        try {
            await transactionSyncService.update(transaction.id, {
                ownership_percentage: percentage,
            });
            onSaved(withSharePercentage(transaction, percentage, accountShare));
            onOpenChange(false);
        } catch (error) {
            console.error('Failed to save the transaction share:', error);
            toast.error(__('Your share could not be saved.'));
        } finally {
            setIsSaving(false);
        }
    };

    return (
        <Dialog open onOpenChange={(isOpen) => !isOpen && leave()}>
            <DialogContent
                ref={discard.contentRef}
                className="focus:outline-none sm:max-w-[480px]"
            >
                <form
                    className="flex min-w-0 flex-col gap-5"
                    onSubmit={(event) => {
                        event.preventDefault();

                        if (form.percentage !== null && !isSaving) {
                            void save(form.percentage);
                        }
                    }}
                >
                    <DialogHeader>
                        <DialogTitle>
                            {__('My share of this transaction')}
                        </DialogTitle>
                        <DialogDescription className="truncate">
                            {`${transaction.description} · ${formatDate(
                                parseISO(transaction.transaction_date),
                                'd MMM',
                                locale,
                            )}`}
                        </DialogDescription>
                    </DialogHeader>

                    <TransactionShareForm
                        form={form}
                        amount={transaction.amount}
                        currencyCode={transaction.currency_code}
                        accountName={accountName}
                        accountShare={accountShare}
                        disabled={isSaving}
                    />

                    <DialogFooter className="items-center sm:justify-between">
                        <Button
                            type="button"
                            variant="link"
                            className="px-1 text-muted-foreground"
                            // Already the account's: there is no share of its own to drop.
                            disabled={
                                isSaving || !hasShareOverride(transaction)
                            }
                            onClick={() => void save(null)}
                        >
                            {__("Use the account's (:share)", {
                                share: formatSharePercentage(
                                    accountShare,
                                    locale,
                                ),
                            })}
                        </Button>
                        <div className="flex gap-2">
                            <Button
                                type="button"
                                variant="outline"
                                disabled={isSaving}
                                onClick={leave}
                            >
                                {__('Cancel')}
                            </Button>
                            <Button
                                type="submit"
                                disabled={isSaving || form.percentage === null}
                            >
                                {__('Save')}
                            </Button>
                        </div>
                    </DialogFooter>
                </form>
            </DialogContent>
            <DiscardChangesDialog {...discard.warning} />
        </Dialog>
    );
}
