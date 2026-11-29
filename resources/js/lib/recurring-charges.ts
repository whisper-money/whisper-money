import { type ForecastRecurringCharge } from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { format } from 'date-fns';

/** Which charges a tab of the "Recurring charges" panel lists. */
export type RecurringChargeTab =
    | 'all'
    | NonNullable<ForecastRecurringCharge['kind']>;

/**
 * When the charge is due next, "next on 24 Dec"; a date already past means
 * it is late or stopped, so it reads "expected on 24 Nov" instead.
 */
export function nextChargeLabel(
    charge: ForecastRecurringCharge,
    locale: string,
    today: string = format(new Date(), 'yyyy-MM-dd'),
): string {
    const date = formatDate(charge.nextChargeOn, 'd MMM', locale);

    return charge.nextChargeOn < today
        ? __('expected on :date', { date })
        : __('next on :date', { date });
}

/** Each charge by the transactions it was detected from. */
export function chargesByTransactionId(
    charges: ForecastRecurringCharge[],
): Map<string, ForecastRecurringCharge> {
    const byId = new Map<string, ForecastRecurringCharge>();

    for (const charge of charges) {
        for (const id of charge.transactionIds) {
            byId.set(id, charge);
        }
    }

    return byId;
}

/** The charges a tab lists. */
export function chargesOfTab(
    charges: ForecastRecurringCharge[],
    tab: RecurringChargeTab,
): ForecastRecurringCharge[] {
    return tab === 'all'
        ? charges
        : charges.filter((charge) => charge.kind === tab);
}
