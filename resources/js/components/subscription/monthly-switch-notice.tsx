import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { formatCurrency } from '@/utils/currency';
import { formatDateMedium } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { CalendarClockIcon } from 'lucide-react';

/** A yearly plan's move to monthly at its next renewal, still to come. */
export interface MonthlySwitch {
    switchesAt: string;
    /** The monthly price from then on; null when the tier is unknown. */
    price: number | null;
}

/**
 * The switch to monthly on the billing page, so the plan shown as yearly
 * above never reads as another year about to be charged.
 */
export function MonthlySwitchNotice({
    monthlySwitch,
    currency,
    locale,
}: {
    monthlySwitch: MonthlySwitch;
    currency: string;
    locale: string;
}) {
    const date = formatDateMedium(monthlySwitch.switchesAt, locale);

    return (
        <Alert data-testid="monthly-switch">
            <CalendarClockIcon className="h-4 w-4" />
            <AlertTitle>
                {__('Your plan moves to monthly on :date', { date })}
            </AlertTitle>
            <AlertDescription>
                {monthlySwitch.price !== null
                    ? __(
                          'Your yearly plan is not renewed. From :date you pay :price a month, and you can cancel any month.',
                          {
                              date,
                              price: formatCurrency(
                                  monthlySwitch.price * 100,
                                  currency,
                                  locale,
                              ),
                          },
                      )
                    : __(
                          'Your yearly plan is not renewed. From :date you pay month by month, and you can cancel any month.',
                          { date },
                      )}
            </AlertDescription>
        </Alert>
    );
}
