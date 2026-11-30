import { AmountDisplay } from '@/components/ui/amount-display';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { AutoTagAccount } from '@/types/savings-goal';
import { __ } from '@/utils/i18n';

interface Props {
    id: string;
    value: string;
    onChange: (accountId: string) => void;
    savingsAccounts: AutoTagAccount[];
    /** Shows each account's balance today, in this currency. */
    balanceCurrencyCode?: string;
}

export function autoTagAccountName(account: AutoTagAccount): string {
    return account.bank
        ? `${account.name} · ${account.bank.name}`
        : account.name;
}

/**
 * Picks the savings account a goal counts from. An account another running
 * goal already feeds is shown but disabled: rules stop at the first match, so
 * a second goal on it would see nothing.
 */
export function AutoTagAccountSelect({
    id,
    value,
    onChange,
    savingsAccounts,
    balanceCurrencyCode,
}: Props) {
    return (
        <Select value={value} onValueChange={onChange}>
            <SelectTrigger id={id}>
                <SelectValue />
            </SelectTrigger>
            <SelectContent>
                {savingsAccounts.map((account) => (
                    <SelectItem
                        key={account.id}
                        value={account.id}
                        disabled={account.used_by !== null}
                    >
                        {autoTagAccountName(account)}
                        {balanceCurrencyCode && (
                            <>
                                {' · '}
                                <AmountDisplay
                                    amountInCents={account.balance}
                                    currencyCode={balanceCurrencyCode}
                                />
                            </>
                        )}
                        {account.used_by !== null && (
                            <span className="text-muted-foreground">
                                {' '}
                                ·{' '}
                                {__('Already used by “:goal”', {
                                    goal: account.used_by,
                                })}
                            </span>
                        )}
                    </SelectItem>
                ))}
            </SelectContent>
        </Select>
    );
}

/** The first account no other running goal feeds, if any. */
export function firstFreeAccountId(
    savingsAccounts: AutoTagAccount[] | undefined,
): string {
    return (
        savingsAccounts?.find((account) => account.used_by === null)?.id ?? ''
    );
}
