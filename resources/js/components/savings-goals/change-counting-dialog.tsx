import { updateCounting } from '@/actions/App/Http/Controllers/SavingsGoalController';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogFooter } from '@/components/ui/dialog';
import { AutoTagAccount, SavingsGoal } from '@/types/savings-goal';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import React, { useEffect, useState } from 'react';
import { CountingStep } from './counting-step';
import {
    countingPayload,
    CountingValue,
    isCountingValid,
    resolveCounting,
} from './savings-goal-counting-fields';

function countingOf(savingsGoal: SavingsGoal): CountingValue {
    return savingsGoal.auto_tag_account_id
        ? {
              method: 'account',
              accountId: savingsGoal.auto_tag_account_id,
              countBalance: false,
          }
        : { method: 'tags', accountId: '', countBalance: false };
}

interface Props {
    savingsGoal: SavingsGoal;
    currencyCode: string;
    /** Undefined until the dialog asks for them. */
    savingsAccounts?: AutoTagAccount[];
    open: boolean;
    onOpenChange: (open: boolean) => void;
}

/**
 * Changes how a one-off goal counts what is saved, from its page: the same
 * choice the create dialog's second step offers.
 */
export function ChangeCountingDialog({
    savingsGoal,
    currencyCode,
    savingsAccounts,
    open,
    onOpenChange,
}: Props) {
    const [counting, setCounting] = useState<CountingValue>(
        countingOf(savingsGoal),
    );
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [error, setError] = useState<string | undefined>();
    const resolved = resolveCounting(counting, savingsAccounts);

    useEffect(() => {
        if (open) {
            setCounting(countingOf(savingsGoal));
            setError(undefined);
        }
    }, [open, savingsGoal]);

    useEffect(() => {
        if (open && savingsAccounts === undefined) {
            router.reload({ only: ['autoTagAccounts'] });
        }
    }, [open, savingsAccounts]);

    const handleSubmit = (e: React.FormEvent) => {
        e.preventDefault();
        setIsSubmitting(true);

        router.put(
            updateCounting.url({ savingsGoal: savingsGoal.id }),
            countingPayload(resolved),
            {
                preserveScroll: true,
                onSuccess: () => onOpenChange(false),
                onError: (errors) =>
                    setError(
                        errors.auto_tag_account_id ??
                            Object.values(errors)[0] ??
                            __('Something went wrong.'),
                    ),
                onFinish: () => setIsSubmitting(false),
            },
        );
    };

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="sm:max-w-[500px]">
                <form onSubmit={handleSubmit}>
                    <CountingStep
                        name={savingsGoal.name}
                        targetAmount={savingsGoal.target_amount}
                        initialAmount={savingsGoal.initial_amount}
                        targetDate={savingsGoal.target_date ?? ''}
                        currencyCode={currencyCode}
                        counting={resolved}
                        onCountingChange={setCounting}
                        savingsAccounts={savingsAccounts}
                        eyebrow={__('Savings goal')}
                        error={error}
                    />
                    <DialogFooter>
                        <Button
                            type="button"
                            variant="outline"
                            onClick={() => onOpenChange(false)}
                        >
                            {__('Cancel')}
                        </Button>
                        <Button
                            type="submit"
                            disabled={
                                isSubmitting || !isCountingValid(resolved)
                            }
                        >
                            {isSubmitting ? __('Saving...') : __('Save')}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
