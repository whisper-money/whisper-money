import { frequencyLabel } from '@/components/forecast/recurring-charge-row';
import {
    Tooltip,
    TooltipContent,
    TooltipTrigger,
} from '@/components/ui/tooltip';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { monthWithYear } from '@/lib/forecast/format';
import { nextChargeLabel } from '@/lib/recurring-charges';
import { type ForecastRecurringCharge } from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { Repeat } from 'lucide-react';

/**
 * The repeat icon after the description of a transaction that makes up a
 * recurring charge: its tooltip says which, and a click opens the
 * "Recurring charges" panel on it.
 */
export function RecurringChargeMark({
    charge,
    onOpen,
}: {
    charge: ForecastRecurringCharge;
    onOpen: (charge: ForecastRecurringCharge) => void;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const heading = __('Recurring charge · :frequency', {
        frequency: frequencyLabel(charge.frequency).toLocaleLowerCase(locale),
    });
    const cost = [
        __('≈ :amount a month', {
            amount: formatAmount(charge.monthly, charge.currencyCode),
        }),
        // A charge being dropped has no next one to look forward to.
        charge.drop === null
            ? nextChargeLabel(charge, locale)
            : __('Dropped from :month', {
                  month: monthWithYear(charge.drop.month, locale),
              }),
    ].join(' · ');

    return (
        <Tooltip>
            <TooltipTrigger asChild>
                <button
                    type="button"
                    // Not the row's own click, which opens its editor.
                    onClick={(event) => {
                        event.stopPropagation();
                        onOpen(charge);
                    }}
                    aria-label={__(':heading, :cost. See it in Recurring', {
                        heading,
                        cost,
                    })}
                    // 24px drawn, 40px to a fingertip: the row around it
                    // opens the editor on a near miss.
                    className="relative inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground outline-none after:absolute after:-inset-2 hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
                    data-testid="recurring-charge-mark"
                >
                    <Repeat className="size-3.5" aria-hidden />
                </button>
            </TooltipTrigger>
            <TooltipContent className="flex max-w-64 flex-col gap-0.5 text-[13px] leading-snug">
                <span className="font-semibold">{heading}</span>
                <span>{cost}</span>
                <span className="opacity-70">
                    {__('Click to see it in Recurring')}
                </span>
            </TooltipContent>
        </Tooltip>
    );
}
