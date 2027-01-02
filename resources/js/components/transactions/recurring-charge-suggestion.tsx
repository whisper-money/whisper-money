import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import { useLocale } from '@/hooks/use-locale';
import { type RecurringChargeSuggestion } from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Link2 } from 'lucide-react';
import { type RefObject, useId } from 'react';

/** Why they may be the same charge, and what leaves a doubt. */
function reasonText(reason: RecurringChargeSuggestion['reason']): string {
    switch (reason) {
        case 'same_amount_and_date':
            return __(
                'Same amount, same account and right when the next one was due.',
            );
        case 'price_changed':
            return __(
                'A similar name and right when the next one was due, but the price is different.',
            );
        case 'several_candidates':
            return __(
                'Same amount and a similar name, but it is not the only one that fits.',
            );
    }
}

/** One of the two payments compared: when it was, its name, date and amount. */
function Side({
    label,
    name,
    date,
    amount,
    currencyCode,
}: {
    label: string;
    name: string;
    date: string;
    /** Positive, in minor units. */
    amount: number;
    currencyCode: string;
}) {
    return (
        <div className="flex items-center gap-2.5 px-3 py-2.5">
            <dt className="w-12 shrink-0 text-xs text-muted-foreground">
                {label}
            </dt>
            <dd className="flex min-w-0 flex-1 flex-col">
                <span className="text-[13px] font-medium wrap-anywhere">
                    {name}
                </span>
                <span className="text-xs text-muted-foreground tabular-nums">
                    {date}
                    {' · '}
                    <AmountDisplay
                        amountInCents={-amount}
                        currencyCode={currencyCode}
                    />
                </span>
            </dd>
        </div>
    );
}

/**
 * "Is it the same charge?": one that stopped arriving next to the new payment
 * that may have taken its place, for the user to say. One question at a time,
 * with how many come after it.
 */
export function RecurringChargeSuggestionCard({
    ref,
    suggestion,
    remaining,
    busy,
    onAccept,
    onReject,
}: {
    /** Takes the focus when the question before it is answered. */
    ref: RefObject<HTMLElement | null>;
    suggestion: RecurringChargeSuggestion;
    remaining: number;
    busy: boolean;
    onAccept: () => void;
    onReject: () => void;
}) {
    const locale = useLocale();
    const titleId = useId();
    const day = (date: string) => formatDate(date, 'd MMM yyyy', locale);

    return (
        <section
            ref={ref}
            tabIndex={-1}
            aria-labelledby={titleId}
            className="flex flex-col gap-3 rounded-xl border bg-muted/40 p-4 outline-none"
            data-test="recurring-suggestion"
        >
            <div className="flex flex-col gap-0.5">
                <div className="flex items-baseline justify-between gap-2">
                    <h3 id={titleId} className="text-[15px] font-semibold">
                        {__('Is it the same charge?')}
                    </h3>
                    {remaining > 0 && (
                        <span
                            className="shrink-0 text-xs text-muted-foreground"
                            data-test="recurring-suggestion-remaining"
                        >
                            {remaining === 1
                                ? __('1 more to review')
                                : __(':count more to review', {
                                      count: remaining,
                                  })}
                        </span>
                    )}
                </div>
                <p className="text-[13px] text-pretty text-muted-foreground">
                    {reasonText(suggestion.reason)}
                </p>
            </div>
            <dl className="divide-y rounded-lg border bg-background">
                <Side
                    label={__('Before')}
                    name={suggestion.chargeName}
                    date={`${suggestion.accountName} · ${__('Last: :date', {
                        date: day(suggestion.chargeLastDate),
                    })}`}
                    amount={suggestion.chargeAmount}
                    currencyCode={suggestion.currencyCode}
                />
                <Side
                    label={__('Now')}
                    name={suggestion.conceptName}
                    date={day(suggestion.date)}
                    amount={suggestion.amount}
                    currencyCode={suggestion.currencyCode}
                />
            </dl>
            <div className="grid grid-cols-2 gap-2.5">
                <Button
                    variant="outline"
                    className="h-11 px-2 md:h-9"
                    disabled={busy}
                    onClick={onReject}
                    data-test="recurring-suggestion-reject"
                >
                    {__('Not the same')}
                </Button>
                <Button
                    className="h-11 px-2 md:h-9"
                    disabled={busy}
                    onClick={onAccept}
                    data-test="recurring-suggestion-accept"
                >
                    <Link2 aria-hidden />
                    {__('Yes, link them')}
                </Button>
            </div>
        </section>
    );
}
