import { LabelCombobox } from '@/components/shared/label-combobox';
import { CategorySelect } from '@/components/transactions/category-select';
import { DiscardChangesDialog } from '@/components/transactions/discard-changes-dialog';
import { AmountDisplay } from '@/components/ui/amount-display';
import { AmountInput } from '@/components/ui/amount-input';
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
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    isSplitBalanced,
    remainingCents,
    toSplitPayload,
    type SplitDraft,
} from '@/lib/transaction-splits';
import { transactionSyncService } from '@/services/transaction-sync';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction, type Transaction } from '@/types/transaction';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import axios from 'axios';
import { parseISO } from 'date-fns';
import { Check, Plus, TriangleAlert, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { toast } from 'sonner';

interface SplitTransactionDialogProps {
    transaction: ServerTransaction | null;
    categories: Category[];
    labels: Label[];
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Told the parts the server made, once the dialog has closed. */
    onSuccess: (parts: Transaction[]) => void;
    onLabelCreated?: (label: Label) => void;
}

/** The parts start out empty, so the dialog opens on "nothing handed out yet". */
function emptyDraft(labelIds: string[]): SplitDraft {
    return {
        key: crypto.randomUUID(),
        categoryId: null,
        amount: 0,
        labelIds,
    };
}

/**
 * Two empty parts. They inherit the labels the whole transaction carried, so
 * nothing is silently dropped: they can be taken off part by part.
 */
function openingDrafts(transaction: ServerTransaction): SplitDraft[] {
    const inheritedLabels = transaction.label_ids ?? [];

    return [emptyDraft(inheritedLabels), emptyDraft(inheritedLabels)];
}

/** What the user filled in, to compare: no keys, and labels in any order. */
function draftValues(drafts: SplitDraft[]): string {
    return JSON.stringify(
        drafts.map(({ categoryId, amount, labelIds }) => [
            categoryId,
            amount,
            [...labelIds].sort(),
        ]),
    );
}

export function SplitTransactionDialog({
    transaction,
    categories,
    labels,
    open,
    onOpenChange,
    onSuccess,
    onLabelCreated,
}: SplitTransactionDialogProps) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const [drafts, setDrafts] = useState<SplitDraft[]>([]);
    const [isSubmitting, setIsSubmitting] = useState(false);
    const discard = useDiscardWarning({ isSaving: isSubmitting });

    useEffect(() => {
        if (!open || !transaction) {
            return;
        }

        setDrafts(openingDrafts(transaction));
    }, [open, transaction]);

    if (!transaction) {
        return null;
    }

    const totalCents = transaction.amount;
    const currencyCode = transaction.currency_code;
    const remaining = remainingCents(totalCents, drafts);
    const isBalanced = isSplitBalanced(totalCents, drafts);
    const isExpense = totalCents < 0;

    const leave = () =>
        discard.leave({
            hasChanges:
                draftValues(drafts) !== draftValues(openingDrafts(transaction)),
            proceed: () => onOpenChange(false),
        });

    const patchDraft = (key: string, changes: Partial<SplitDraft>) => {
        setDrafts((previous) =>
            previous.map((draft) =>
                draft.key === key ? { ...draft, ...changes } : draft,
            ),
        );
    };

    const addDraft = () => {
        setDrafts((previous) => [
            ...previous,
            emptyDraft(transaction.label_ids ?? []),
        ]);
    };

    const removeDraft = (key: string) => {
        setDrafts((previous) =>
            previous.length > 2
                ? previous.filter((draft) => draft.key !== key)
                : previous,
        );
    };

    /** Hand whatever is left to the last part, so the common case is one click. */
    const assignRemainder = () => {
        setDrafts((previous) =>
            previous.map((draft, index) =>
                index === previous.length - 1
                    ? {
                          ...draft,
                          amount: Math.max(0, draft.amount + remaining),
                      }
                    : draft,
            ),
        );
    };

    const handleSubmit = async (event: React.FormEvent) => {
        event.preventDefault();

        if (!isBalanced || isSubmitting) {
            return;
        }

        setIsSubmitting(true);

        try {
            const parts = await transactionSyncService.split(
                transaction.id,
                toSplitPayload(totalCents, drafts),
            );

            toast.success(
                __('Split into :count transactions.', { count: drafts.length }),
            );
            onOpenChange(false);
            onSuccess(parts);
        } catch (error) {
            console.error('Failed to split transaction:', error);

            // The dialog blocks the button until the parts add up, so a refusal
            // here means the server saw something the dialog could not: show
            // what it said rather than a generic failure.
            const reason = axios.isAxiosError(error)
                ? (error.response?.data as { message?: string } | undefined)
                      ?.message
                : undefined;

            toast.error(reason ?? __('The transaction could not be split.'));
        } finally {
            setIsSubmitting(false);
        }
    };

    return (
        <Dialog open={open} onOpenChange={(isOpen) => !isOpen && leave()}>
            <DialogContent
                ref={discard.contentRef}
                className="p-4 focus:outline-none sm:max-w-[640px] sm:p-6"
            >
                <DialogHeader>
                    <DialogTitle>{__('Split transaction')}</DialogTitle>
                    <DialogDescription>
                        {__(
                            'Share the amount out between several transactions, so each part gets its own category and labels.',
                        )}
                    </DialogDescription>
                </DialogHeader>

                {/* min-w-0: the dialog is a grid, so a nowrap child (the truncated
                    description below) would otherwise stretch it past the viewport. */}
                <form onSubmit={handleSubmit} className="min-w-0">
                    <div className="rounded-md border border-border bg-muted/40 p-3 text-sm">
                        <div className="flex items-center justify-between gap-3">
                            <span className="truncate font-medium">
                                {transaction.description}
                            </span>
                            <AmountDisplay
                                amountInCents={totalCents}
                                currencyCode={currencyCode}
                                className="shrink-0"
                                weight="medium"
                                monospace
                            />
                        </div>
                        <p className="mt-1 text-xs text-muted-foreground">
                            {formatDate(
                                parseISO(transaction.transaction_date),
                                'PPP',
                                locale,
                            )}
                            {' · '}
                            {__('this row is replaced by the splits')}
                        </p>
                    </div>

                    <div className="flex flex-col gap-3 py-4">
                        {drafts.map((draft, index) => (
                            <div
                                key={draft.key}
                                className="flex flex-col gap-1.5"
                            >
                                <div className="flex flex-wrap items-center gap-2">
                                    <span className="w-4 shrink-0 text-right text-xs text-muted-foreground">
                                        {index + 1}
                                    </span>
                                    <div className="min-w-0 flex-1">
                                        <CategorySelect
                                            value={draft.categoryId ?? 'null'}
                                            onValueChange={(value) =>
                                                patchDraft(draft.key, {
                                                    categoryId:
                                                        value === 'null'
                                                            ? null
                                                            : value,
                                                })
                                            }
                                            categories={categories}
                                            disabled={isSubmitting}
                                            placeholder={__('Uncategorized')}
                                            triggerClassName="w-full"
                                            showUncategorized={true}
                                        />
                                    </div>
                                    {/* The four controls do not fit on one
                                        line on a phone, so the amount drops
                                        below the category. `order-last` moves
                                        it there without reordering the DOM,
                                        which would leave the desktop tab order
                                        out of step with what is on screen;
                                        `pl-6` lines it up with the labels. */}
                                    <div className="order-last flex w-full items-center gap-1 pl-6 sm:order-none sm:w-[150px] sm:shrink-0 sm:pl-0">
                                        {isExpense && (
                                            <span
                                                aria-hidden="true"
                                                className="text-sm text-muted-foreground"
                                            >
                                                −
                                            </span>
                                        )}
                                        <AmountInput
                                            id={`split-amount-${index}`}
                                            value={draft.amount}
                                            onChange={(valueInCents) =>
                                                patchDraft(draft.key, {
                                                    amount: Math.abs(
                                                        valueInCents,
                                                    ),
                                                })
                                            }
                                            currencyCode={currencyCode}
                                            disabled={isSubmitting}
                                            // The counter below and the submit
                                            // button track what is typed, so
                                            // waiting for blur reads as broken.
                                            commitOnChange
                                        />
                                    </div>
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon-sm"
                                        onClick={() => removeDraft(draft.key)}
                                        disabled={
                                            isSubmitting || drafts.length <= 2
                                        }
                                        className={
                                            drafts.length <= 2
                                                ? 'invisible'
                                                : undefined
                                        }
                                        aria-label={__('Remove split')}
                                    >
                                        <X />
                                    </Button>
                                </div>
                                <div className="pl-6">
                                    <LabelCombobox
                                        value={draft.labelIds}
                                        onValueChange={(labelIds) =>
                                            patchDraft(draft.key, { labelIds })
                                        }
                                        labels={labels}
                                        disabled={isSubmitting}
                                        placeholder={__('Add labels...')}
                                        triggerClassName="min-h-8 py-1"
                                        onLabelCreated={onLabelCreated}
                                    />
                                </div>
                            </div>
                        ))}
                    </div>

                    <div className="flex flex-col gap-1.5">
                        <Button
                            type="button"
                            variant="ghost"
                            onClick={addDraft}
                            disabled={isSubmitting || drafts.length >= 20}
                            className="self-start"
                        >
                            <Plus />
                            {__('Add split')}
                        </Button>
                        <p className="text-xs text-muted-foreground">
                            {isExpense
                                ? __(
                                      'Every split is money out, just like the original.',
                                  )
                                : __(
                                      'Every split is money in, just like the original.',
                                  )}
                        </p>
                    </div>

                    <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border pt-4 text-sm">
                        {isBalanced ? (
                            <span className="flex items-center gap-1.5 text-muted-foreground">
                                <Check className="size-4" />
                                {__('All shared out')}
                            </span>
                        ) : (
                            <span className="flex items-center gap-1.5 font-medium text-destructive">
                                <TriangleAlert className="size-4" />
                                {remaining === 0
                                    ? __('Every split needs an amount')
                                    : remaining > 0
                                      ? __('Still to share out: :amount', {
                                            amount: formatAmount(
                                                remaining,
                                                currencyCode,
                                            ),
                                        })
                                      : __('Over by :amount', {
                                            amount: formatAmount(
                                                -remaining,
                                                currencyCode,
                                            ),
                                        })}
                            </span>
                        )}
                        {remaining !== 0 && (
                            <Button
                                type="button"
                                variant="link"
                                size="sm"
                                onClick={assignRemainder}
                                disabled={isSubmitting}
                                className="h-auto p-0"
                            >
                                {__('Give the rest to split :number', {
                                    number: drafts.length,
                                })}
                            </Button>
                        )}
                    </div>

                    <DialogFooter className="mt-4">
                        <Button
                            type="button"
                            variant="outline"
                            onClick={leave}
                            disabled={isSubmitting}
                        >
                            {__('Cancel')}
                        </Button>
                        <Button
                            type="submit"
                            disabled={isSubmitting || !isBalanced}
                            data-testid="submit-split"
                        >
                            {isSubmitting
                                ? __('Splitting...')
                                : __('Split into :count', {
                                      count: drafts.length,
                                  })}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
            <DiscardChangesDialog {...discard.warning} />
        </Dialog>
    );
}
