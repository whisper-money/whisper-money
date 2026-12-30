import InputError from '@/components/input-error';
import { AmountDisplay } from '@/components/ui/amount-display';
import { AmountInput } from '@/components/ui/amount-input';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Progress } from '@/components/ui/progress';
import {
    StatTile,
    StatTileDescription,
    StatTileHeader,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    formatSharePercentage,
    parseSharePercentage,
    percentageForAmount,
    SHARE_PRESETS,
    shareOfAmount,
    sharePercentageText,
} from '@/lib/transaction-share';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { useId, useState } from 'react';

/**
 * The share being picked: the percentage as typed (so "35," survives a
 * keystroke) and what it reads as, null while it reads as nothing valid.
 */
export interface TransactionShareFormState {
    text: string;
    percentage: number | null;
    /** Whether it differs from the share it opened with; unreadable text does. */
    isChanged: boolean;
    setText: (text: string) => void;
    setPercentage: (percentage: number) => void;
    /** Picks the share that makes `part` of `total` (minor units) yours. */
    setAmount: (part: number, total: number) => void;
}

/**
 * The state behind `TransactionShareForm`, kept by whoever renders it (a
 * dialog here, a sheet on the phone) so the footer can read and save it.
 */
export function useTransactionShareForm(
    initialPercentage: number,
): TransactionShareFormState {
    const locale = useLocale();
    const asText = (percentage: number) =>
        sharePercentageText(percentage, locale);
    const [initialText] = useState(() => asText(initialPercentage));
    const [text, setText] = useState(initialText);
    const percentage = parseSharePercentage(text);

    return {
        text,
        percentage,
        isChanged: percentage !== parseSharePercentage(initialText),
        setText,
        setPercentage: (percentage) => setText(asText(percentage)),
        setAmount: (part, total) =>
            setText(asText(percentageForAmount(part, total))),
    };
}

interface TransactionShareFormProps {
    form: TransactionShareFormState;
    /** The transaction's amount in minor units, sign included. */
    amount: number;
    currencyCode: string;
    accountName?: string;
    accountShare: number;
    disabled?: boolean;
}

/**
 * Picks the user's share of one transaction: a preset, a percentage or the
 * amount that is theirs (each moves the others), and what it counts as.
 * Holds no state and no footer, so a dialog or a sheet can wrap it.
 */
export function TransactionShareForm({
    form,
    amount,
    currencyCode,
    accountName,
    accountShare,
    disabled = false,
}: TransactionShareFormProps) {
    const id = useId();
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const total = Math.abs(amount);
    const percentage = form.percentage ?? 0;
    const mine = shareOfAmount(amount, percentage);
    const rest = amount - mine;
    const accountShareText = formatSharePercentage(accountShare, locale);

    return (
        <div className="flex flex-col gap-5">
            <div className="flex flex-col gap-2">
                <span className="text-sm font-medium" id={`${id}-presets`}>
                    {__('How much of it is yours?')}
                </span>
                <div
                    className="grid grid-cols-4 gap-2"
                    role="group"
                    aria-labelledby={`${id}-presets`}
                >
                    {SHARE_PRESETS.map((preset) => {
                        const selected = form.percentage === preset;

                        return (
                            <Button
                                key={preset}
                                type="button"
                                variant={selected ? 'default' : 'outline'}
                                // A thumb's 44px on a phone.
                                className="h-11 font-mono md:h-10"
                                aria-pressed={selected}
                                disabled={disabled}
                                onClick={() => form.setPercentage(preset)}
                            >
                                {formatSharePercentage(preset, locale)}
                            </Button>
                        );
                    })}
                </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
                <SharePercentageField form={form} disabled={disabled} />
                <div className="flex flex-col gap-2">
                    <Label htmlFor={`${id}-amount`}>
                        {__('Or the amount')}
                    </Label>
                    <AmountInput
                        id={`${id}-amount`}
                        className="font-mono"
                        value={Math.abs(mine)}
                        currencyCode={currencyCode}
                        disabled={disabled}
                        commitOnChange
                        onChange={(part, isEmpty) => {
                            // Leaving the field reports its amount too, and
                            // that one, rounded to the cent, would read back
                            // as another share: 5.01 of 10.01 is 50.05 %.
                            // Over an unreadable share the field is empty, and
                            // leaving it that way isn't a 0.
                            if (
                                part !== Math.abs(mine) ||
                                (form.percentage === null && !isEmpty)
                            ) {
                                form.setAmount(part, total);
                            }
                        }}
                    />
                </div>
            </div>

            <StatTile variant="muted" className="gap-2.5">
                <StatTileHeader className="items-baseline">
                    <StatTileLabel className="text-sm">
                        {__('Counts for you')}
                    </StatTileLabel>
                    <StatTileValue
                        className={cn(
                            'font-mono text-xl',
                            mine > 0 && 'text-success',
                        )}
                        data-testid="transaction-share-mine"
                    >
                        <AmountDisplay
                            amountInCents={mine}
                            currencyCode={currencyCode}
                            showSign={mine > 0}
                        />
                    </StatTileValue>
                </StatTileHeader>
                <Progress
                    value={percentage}
                    className="h-1.5"
                    aria-label={__('Your share')}
                />
                <StatTileDescription className="flex justify-between gap-2 font-mono">
                    <span>
                        {__('Total :amount', {
                            amount: formatAmount(amount, currencyCode),
                        })}
                    </span>
                    <span data-testid="transaction-share-rest">
                        {__("Doesn't count: :amount", {
                            amount: formatAmount(Math.abs(rest), currencyCode),
                        })}
                    </span>
                </StatTileDescription>
            </StatTile>

            <p className="text-xs/relaxed text-muted-foreground">
                {accountName
                    ? __(
                          'Only this transaction changes. The account :account stays at :share.',
                          { account: accountName, share: accountShareText },
                      )
                    : __(
                          'Only this transaction changes. Its account stays at :share.',
                          { share: accountShareText },
                      )}{' '}
                {__(
                    "Your spending, budgets and reports count only your share; the account's balance doesn't change.",
                )}
            </p>
        </div>
    );
}

/**
 * The share as a percentage, typed: "35,71" in the reader's locale, with an
 * error while it reads as nothing the server would take.
 */
export function SharePercentageField({
    form,
    disabled = false,
}: {
    form: TransactionShareFormState;
    disabled?: boolean;
}) {
    const id = useId();

    return (
        <div className="flex flex-col gap-2">
            <Label htmlFor={`${id}-percentage`}>{__('Percentage')}</Label>
            <div className="relative">
                <Input
                    id={`${id}-percentage`}
                    inputMode="decimal"
                    className="pr-8 font-mono"
                    value={form.text}
                    aria-invalid={form.percentage === null}
                    aria-describedby={`${id}-percentage-error`}
                    disabled={disabled}
                    onChange={(event) => form.setText(event.target.value)}
                />
                <span
                    aria-hidden
                    className="pointer-events-none absolute inset-y-0 right-3 flex items-center font-mono text-sm text-muted-foreground"
                >
                    %
                </span>
            </div>
            <InputError
                id={`${id}-percentage-error`}
                message={
                    form.percentage === null
                        ? __('Enter a share from 0 to 100.')
                        : undefined
                }
            />
        </div>
    );
}
