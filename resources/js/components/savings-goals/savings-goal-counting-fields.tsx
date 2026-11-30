import { AmountDisplay } from '@/components/ui/amount-display';
import { Checkbox } from '@/components/ui/checkbox';
import { Label as UILabel } from '@/components/ui/label';
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { cn } from '@/lib/utils';
import { AutoTagAccount } from '@/types/savings-goal';
import { __ } from '@/utils/i18n';
import { Clock, Landmark, Tag } from 'lucide-react';
import type { ReactNode } from 'react';
import {
    AutoTagAccountSelect,
    firstFreeAccountId,
} from './auto-tag-account-select';

/**
 * How a one-off goal counts what is saved. `tags` and `later` store the same
 * thing (no account): they differ only in what the user means to do next.
 */
export type CountingMethod = 'account' | 'tags' | 'later';

export interface CountingValue {
    method: CountingMethod;
    accountId: string;
    countBalance: boolean;
}

/** What the create dialog and the "how we count" dialog send. */
export function countingPayload(value: CountingValue) {
    const usesAccount = value.method === 'account' && value.accountId !== '';

    return {
        auto_tag_account_id: usesAccount ? value.accountId : null,
        count_current_balance: usesAccount && value.countBalance,
    };
}

export function isCountingValid(value: CountingValue): boolean {
    return value.method !== 'account' || value.accountId !== '';
}

/**
 * The choice as it stands once the accounts are known: no account picked yet
 * means the first free one, and with none free the account option falls back
 * to tagged transactions.
 */
export function resolveCounting(
    value: CountingValue,
    savingsAccounts: AutoTagAccount[] | undefined,
): CountingValue {
    const accountId = value.accountId || firstFreeAccountId(savingsAccounts);

    if (value.method === 'account' && accountId === '' && savingsAccounts) {
        return { ...value, method: 'tags', accountId };
    }

    return { ...value, accountId };
}

interface Props {
    goalName: string;
    value: CountingValue;
    onChange: (value: CountingValue) => void;
    /** Undefined while the space's savings accounts are still loading. */
    savingsAccounts?: AutoTagAccount[];
    currencyCode: string;
    /** What the goal starts from without an account's balance. */
    alreadySaved?: number;
    error?: string;
}

function CountingOption({
    value,
    icon,
    title,
    description,
    disabled = false,
    children,
}: {
    value: CountingMethod;
    icon: ReactNode;
    title: string;
    description: string;
    disabled?: boolean;
    children?: ReactNode;
}) {
    const id = `goal-counting-${value}`;

    return (
        <div
            className={cn(
                'flex flex-col gap-3 rounded-lg border p-4 transition-colors has-[[data-state=checked]]:border-primary has-[[data-state=checked]]:bg-muted/50',
                disabled && 'opacity-60',
            )}
        >
            <div className="flex items-start gap-3">
                <RadioGroupItem
                    id={id}
                    value={value}
                    disabled={disabled}
                    className="mt-0.5"
                />
                <UILabel
                    htmlFor={id}
                    className="flex flex-col items-start gap-1"
                >
                    <span className="flex items-center gap-2">
                        {icon}
                        {title}
                    </span>
                    <span className="text-sm font-normal text-muted-foreground">
                        {description}
                    </span>
                </UILabel>
            </div>
            {children && (
                <div className="flex flex-col gap-3 pl-7">{children}</div>
            )}
        </div>
    );
}

/**
 * The step that says how a one-off goal counts what is saved: the growth of a
 * savings account from now on, the transactions the user tags, or nothing yet.
 * The account's balance today only counts when the user ticks it.
 */
export function SavingsGoalCountingFields({
    goalName,
    value,
    onChange,
    savingsAccounts,
    currencyCode,
    alreadySaved = 0,
    error,
}: Props) {
    const { formatAmount } = useFormatAmount();
    const accounts = savingsAccounts ?? [];
    const hasFreeAccount = accounts.some((account) => account.used_by === null);
    const selectedAccount = accounts.find(
        (account) => account.id === value.accountId,
    );

    return (
        <div className="flex flex-col gap-2">
            <RadioGroup
                value={value.method}
                onValueChange={(method) =>
                    onChange({ ...value, method: method as CountingMethod })
                }
                aria-label={__('How do we count what you save?')}
            >
                <CountingOption
                    value="account"
                    icon={<Landmark className="size-4" />}
                    title={__('An account I save into')}
                    description={
                        hasFreeAccount
                            ? __(
                                  'Best if you keep this money apart. We count what comes into the account.',
                              )
                            : savingsAccounts === undefined
                              ? __('Loading your savings accounts…')
                              : __(
                                    'There is no free savings account in this space yet.',
                                )
                    }
                    disabled={!hasFreeAccount}
                >
                    {value.method === 'account' && hasFreeAccount && (
                        <>
                            <AutoTagAccountSelect
                                id="goal-counting-account"
                                value={value.accountId}
                                onChange={(accountId) =>
                                    onChange({ ...value, accountId })
                                }
                                savingsAccounts={accounts}
                                showBalance
                            />
                            <p className="text-sm text-muted-foreground">
                                {__(
                                    'From now on, what comes into this account counts towards :goal. Today’s balance does not, unless you say so.',
                                    { goal: goalName },
                                )}
                            </p>
                            {/* A balance in another currency cannot
                            be taken as saved in the goal's. */}
                            {selectedAccount?.currency_code ===
                                currencyCode && (
                                <div className="flex items-start gap-3">
                                    <Checkbox
                                        id="goal-count-balance"
                                        checked={value.countBalance}
                                        onCheckedChange={(state) =>
                                            onChange({
                                                ...value,
                                                countBalance: state === true,
                                            })
                                        }
                                        className="mt-0.5"
                                    />
                                    <UILabel
                                        htmlFor="goal-count-balance"
                                        className="font-normal"
                                    >
                                        <span>
                                            {__(
                                                'Count today’s balance as already saved',
                                            )}
                                            {selectedAccount && (
                                                <>
                                                    {' ('}
                                                    <AmountDisplay
                                                        amountInCents={
                                                            selectedAccount.balance
                                                        }
                                                        currencyCode={
                                                            selectedAccount.currency_code
                                                        }
                                                    />
                                                    {')'}
                                                </>
                                            )}
                                        </span>
                                    </UILabel>
                                </div>
                            )}
                        </>
                    )}
                </CountingOption>
                <CountingOption
                    value="tags"
                    icon={<Tag className="size-4" />}
                    title={__('Transactions I mark')}
                    description={__(
                        'Best if the money stays in your checking. Tag transfers or payments with “:goal” and they add up here.',
                        { goal: goalName },
                    )}
                />
                <CountingOption
                    value="later"
                    icon={<Clock className="size-4" />}
                    title={__('I’ll decide later')}
                    description={__(
                        'The goal stays at :amount until you link one of the two.',
                        { amount: formatAmount(alreadySaved, currencyCode) },
                    )}
                />
            </RadioGroup>
            {error && <p className="text-sm text-destructive">{error}</p>}
        </div>
    );
}
