import {
    index,
    store,
} from '@/actions/App/Http/Controllers/AccountBalanceController';
import { SyncedBalanceNotice } from '@/components/accounts/synced-balance-notice';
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
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { getCsrfToken } from '@/lib/csrf';
import {
    type AccountBalance,
    type BalanceDialogAccount,
    balanceActionLabels,
    balanceTermCapitalized,
    supportsInvestedAmount,
} from '@/types/account';
import { todayDateString } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { useEffect, useRef, useState } from 'react';

interface UpdateBalanceDialogProps {
    account: BalanceDialogAccount;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onSuccess?: () => void;
}

interface PaginatedBalanceResponse {
    data: AccountBalance[];
}

export function UpdateBalanceDialog({
    account,
    open,
    onOpenChange,
    onSuccess,
}: UpdateBalanceDialogProps) {
    const [date, setDate] = useState(todayDateString());
    const [balance, setBalance] = useState(0);
    const [investedAmount, setInvestedAmount] = useState<number | null>(null);
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [isLoadingLastBalance, setIsLoadingLastBalance] = useState(false);
    const inputRef = useRef<HTMLInputElement>(null);
    const showInvestedAmount = supportsInvestedAmount(account);
    const isLoan = account.type === 'loan';
    const isRealEstate = account.type === 'real_estate';
    // This dialog always writes the real amount held in the account, while a
    // shared account shows only the owner's slice elsewhere. Say so, or the
    // mismatch reads as a bug and invites typing the halved figure back in.
    const countsPartially =
        (account.ownership_applies_to_balance ?? false) &&
        (account.ownership_percentage ?? 100) < 100;

    useEffect(() => {
        async function fetchLastBalance() {
            if (!open) return;

            setIsLoadingLastBalance(true);
            try {
                const response = await fetch(
                    index.url(account.id, { query: { page: '1' } }),
                    {
                        headers: {
                            Accept: 'application/json',
                        },
                    },
                );

                if (!response.ok) {
                    throw new Error('Failed to fetch last balance');
                }

                const data: PaginatedBalanceResponse = await response.json();
                if (data.data.length > 0) {
                    setBalance(data.data[0].balance);
                    setInvestedAmount(data.data[0].invested_amount);
                } else {
                    setBalance(0);
                    setInvestedAmount(null);
                }
            } catch (err) {
                console.error('Failed to fetch last balance:', err);
                setBalance(0);
                setInvestedAmount(null);
            } finally {
                setIsLoadingLastBalance(false);
            }
        }

        if (open) {
            setDate(todayDateString());
            setError(null);
            fetchLastBalance();
        }
    }, [open, account.id]);

    useEffect(() => {
        if (open && !isLoadingLastBalance && inputRef.current) {
            setTimeout(() => {
                const input = inputRef.current;
                if (input) {
                    input.focus();
                    // Use requestAnimationFrame to ensure selection happens after focus events
                    requestAnimationFrame(() => {
                        input.setSelectionRange(0, input.value.length);
                    });
                }
            }, 100);
        }
    }, [open, isLoadingLastBalance]);

    function handleOpenChange(newOpen: boolean) {
        onOpenChange(newOpen);
    }

    async function handleSubmit(e: React.FormEvent) {
        e.preventDefault();
        setIsSubmitting(true);
        setError(null);

        try {
            const response = await fetch(store.url(account.id), {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json',
                    'X-XSRF-TOKEN': getCsrfToken(),
                    Accept: 'application/json',
                },
                body: JSON.stringify({
                    balance_date: date,
                    balance: balance,
                    ...(showInvestedAmount && investedAmount !== null
                        ? { invested_amount: investedAmount }
                        : {}),
                }),
            });

            if (!response.ok) {
                const data = await response.json();
                throw new Error(data.message || 'Failed to update balance');
            }

            handleOpenChange(false);
            onSuccess?.();
        } catch (err) {
            setError(
                err instanceof Error ? err.message : 'Failed to update balance',
            );
        } finally {
            setIsSubmitting(false);
        }
    }

    return (
        <Dialog open={open} onOpenChange={handleOpenChange}>
            <DialogContent hasKeyboard className="sm:max-w-[400px]">
                <DialogHeader>
                    <DialogTitle>
                        {balanceActionLabels(account.type).update}
                    </DialogTitle>
                    <DialogDescription>
                        {isLoan
                            ? __(
                                  'Set the owed amount for this account on a specific date.',
                              )
                            : isRealEstate
                              ? __(
                                    'Set the market value of this property on a specific date.',
                                )
                              : __(
                                    'Set the balance for this account on a specific date.',
                                )}
                    </DialogDescription>
                    {countsPartially && (
                        <p className="text-xs text-muted-foreground">
                            {__(
                                'Enter the full amount held in the account. You own :percentage% of it, and that is the share shown everywhere else.',
                                {
                                    percentage: String(
                                        account.ownership_percentage,
                                    ),
                                },
                            )}
                        </p>
                    )}
                </DialogHeader>

                <SyncedBalanceNotice account={account} />

                <form onSubmit={handleSubmit} className="space-y-4">
                    <div className="space-y-2">
                        <Label htmlFor="balance-amount">
                            {balanceTermCapitalized(account.type)}
                        </Label>
                        {isLoadingLastBalance ? (
                            <div className="flex h-10 items-center rounded-md border border-input bg-muted px-3 text-sm text-muted-foreground">
                                {isLoan
                                    ? __('Loading last owed amount...')
                                    : isRealEstate
                                      ? __('Loading last market value...')
                                      : __('Loading last balance...')}
                            </div>
                        ) : (
                            <AmountInput
                                ref={inputRef}
                                id="balance-amount"
                                className="mt-1"
                                value={balance}
                                onChange={setBalance}
                                currencyCode={account.currency_code}
                            />
                        )}
                    </div>

                    {showInvestedAmount && (
                        <div className="space-y-2">
                            <Label htmlFor="invested-amount">
                                {__('Invested amount')}
                            </Label>
                            <p className="text-xs text-muted-foreground">
                                {__(
                                    'Total money you put into this account. Used to calculate gains/losses.',
                                )}
                            </p>
                            {isLoadingLastBalance ? (
                                <div className="flex h-10 items-center rounded-md border border-input bg-muted px-3 text-sm text-muted-foreground">
                                    {__('Loading...')}
                                </div>
                            ) : (
                                <AmountInput
                                    id="invested-amount"
                                    className="mt-1"
                                    value={investedAmount ?? 0}
                                    onChange={(value) =>
                                        setInvestedAmount(
                                            value === 0 ? null : value,
                                        )
                                    }
                                    currencyCode={account.currency_code}
                                />
                            )}
                        </div>
                    )}

                    <div className="space-y-2">
                        <Label htmlFor="balance-date">{__('Date')}</Label>
                        <Input
                            id="balance-date"
                            type="date"
                            className="mt-1"
                            value={date}
                            onChange={(e) => setDate(e.target.value)}
                            required
                        />
                    </div>

                    {error && (
                        <p className="text-sm text-destructive">{error}</p>
                    )}

                    <DialogFooter>
                        <Button
                            type="button"
                            variant="outline"
                            onClick={() => handleOpenChange(false)}
                            disabled={isSubmitting || isLoadingLastBalance}
                        >
                            {__('Cancel')}
                        </Button>
                        <Button
                            type="submit"
                            disabled={isSubmitting || isLoadingLastBalance}
                        >
                            {isSubmitting
                                ? __('Saving...')
                                : isLoadingLastBalance
                                  ? __('Loading...')
                                  : __('Save')}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
