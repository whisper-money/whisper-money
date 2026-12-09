import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { captureEvent } from '@/lib/posthog';
import { destroy } from '@/routes/settings/billing/monthly-switch';
import { type SharedData } from '@/types';
import { formatCurrency } from '@/utils/currency';
import { formatDateMedium } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import { CalendarClockIcon } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';

/** A yearly plan's move to monthly at its next renewal, still to come. */
export interface MonthlySwitch {
    switchesAt: string;
    /** The monthly price from then on; null when the tier is unknown. */
    price: number | null;
}

/**
 * The switch to monthly on the billing page, so the plan shown as yearly
 * above never reads as another year about to be charged, and the way to take
 * it back before the renewal.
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
    const { errors } = usePage<{ errors: Record<string, string> }>().props;
    const [processing, setProcessing] = useState(false);
    const date = formatDateMedium(monthlySwitch.switchesAt, locale);

    const keepYearly = () => {
        setProcessing(true);
        router.delete(destroy.url(), {
            preserveScroll: true,
            onSuccess: (page) => {
                const { flash, errors: pageErrors } =
                    page.props as unknown as SharedData & {
                        errors: Record<string, string>;
                    };

                if (pageErrors?.monthlySwitch) {
                    return;
                }

                captureEvent('subscription_monthly_switch_undone', {
                    source: 'billing',
                });

                if (flash?.success) {
                    toast.success(flash.success);
                }
            },
            onFinish: () => setProcessing(false),
        });
    };

    return (
        <Alert data-testid="monthly-switch">
            <CalendarClockIcon className="h-4 w-4" />
            <AlertTitle>
                {__('Your plan moves to monthly on :date', { date })}
            </AlertTitle>
            <AlertDescription className="flex flex-col items-start gap-3">
                <span>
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
                </span>
                {errors.monthlySwitch && (
                    <span role="alert" className="text-destructive">
                        {errors.monthlySwitch}
                    </span>
                )}
                <Button
                    variant="outline"
                    disabled={processing}
                    onClick={keepYearly}
                    data-testid="keep-yearly"
                >
                    {processing && <Spinner />}
                    {__('Keep yearly')}
                </Button>
            </AlertDescription>
        </Alert>
    );
}
