import {
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { AutoTagAccount } from '@/types/savings-goal';
import { formatDate, todayDateString } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { differenceInCalendarDays, parseISO } from 'date-fns';
import {
    CountingValue,
    SavingsGoalCountingFields,
} from './savings-goal-counting-fields';

interface Props {
    name: string;
    targetAmount: number;
    initialAmount: number;
    /** YYYY-MM-DD, or empty without one. */
    targetDate: string;
    currencyCode: string;
    counting: CountingValue;
    onCountingChange: (value: CountingValue) => void;
    savingsAccounts?: AutoTagAccount[];
    /** Shown above the title, such as the step of a longer flow. */
    eyebrow?: string;
    error?: string;
}

/**
 * What is left to save each month to make $targetDate, worked out like the
 * server's `required_per_month`: the rest spread over the days left, in
 * 30-day months. Null without a date still ahead.
 */
export function requiredPerMonth(
    target: number,
    alreadySaved: number,
    targetDate: string,
): number | null {
    if (!targetDate) {
        return null;
    }

    const daysLeft = differenceInCalendarDays(
        parseISO(targetDate),
        parseISO(todayDateString()),
    );

    return daysLeft > 0
        ? Math.round((Math.max(target - alreadySaved, 0) / daysLeft) * 30)
        : null;
}

/**
 * "How do we count what you save?": the goal at a glance, then the choice
 * between a savings account, the transactions the user tags, or deciding
 * later. Rendered inside a dialog's form, which owns the buttons.
 */
export function CountingStep({
    name,
    targetAmount,
    initialAmount,
    targetDate,
    currencyCode,
    counting,
    onCountingChange,
    savingsAccounts,
    eyebrow = __('Step 2 of 2 · :goal', { goal: name }),
    error,
}: Props) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const perMonth = requiredPerMonth(targetAmount, initialAmount, targetDate);
    const target = formatAmount(targetAmount, currencyCode);

    const summary = [
        name,
        targetDate
            ? __(':amount by :date', {
                  amount: target,
                  date: formatDate(targetDate, 'MMM d, yyyy', locale),
              })
            : target,
        perMonth !== null
            ? __('about :amount a month', {
                  amount: formatAmount(perMonth, currencyCode),
              })
            : null,
    ]
        .filter(Boolean)
        .join(' · ');

    return (
        <>
            <DialogHeader>
                <p className="text-xs font-medium text-muted-foreground">
                    {eyebrow}
                </p>
                <DialogTitle>
                    {__('How do we count what you save?')}
                </DialogTitle>
                <DialogDescription>{summary}</DialogDescription>
            </DialogHeader>
            <div className="py-4">
                <SavingsGoalCountingFields
                    goalName={name}
                    value={counting}
                    onChange={onCountingChange}
                    savingsAccounts={savingsAccounts}
                    currencyCode={currencyCode}
                    alreadySaved={initialAmount}
                    error={error}
                />
            </div>
        </>
    );
}
