import { ForecastSection } from '@/components/forecast/forecast-section';
import {
    chargeDetails,
    RecurringChargeRow,
    RecurringChargesEmpty,
    RecurringChargesSkeleton,
    type RunRecurringAction,
    useLastCharges,
} from '@/components/forecast/recurring-charge-row';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import { useForecastSave } from '@/hooks/use-forecast-save';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { type ForecastRecurringCharges } from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { type ReactNode, useState } from 'react';

/** How many charges show before "See all". */
export const COLLAPSED_COUNT = 5;

function CardShell({
    total,
    children,
}: {
    /** What the charges add up to a month, once they are loaded. */
    total?: string;
    children: ReactNode;
}) {
    return (
        <ForecastSection
            title={__('Recurring transactions')}
            description={__(
                'The charges that repeat in your accounts. Mark the ones you are dropping and the forecast stops counting them from next month.',
            )}
            aside={
                total && (
                    <p
                        className="text-sm font-medium tabular-nums"
                        data-test="recurring-total"
                    >
                        {__(':amount/month', { amount: total })}
                    </p>
                )
            }
        >
            <Card className="gap-0 py-0" data-test="forecast-recurring-charges">
                <CardContent className="px-4">{children}</CardContent>
            </Card>
        </ForecastSection>
    );
}

/**
 * "Recurring transactions": the charges that repeat, the most expensive a
 * month first, collapsed to the top five. Each can be dropped (its category's
 * estimate goes down from next month) or kept; both stay listed, marked, with
 * an Undo. The data is deferred: a skeleton stands in until it comes.
 */
export function ForecastRecurringCard({
    recurringCharges,
}: {
    recurringCharges: ForecastRecurringCharges | undefined;
}) {
    const data = useLastCharges(recurringCharges);
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const [expanded, setExpanded] = useState(false);
    const { save, processing } = useForecastSave();
    const [reloading, setReloading] = useState(false);
    const busy = processing || reloading;

    if (data === undefined) {
        return (
            <CardShell>
                <RecurringChargesSkeleton />
            </CardShell>
        );
    }

    const total =
        data.totals.length === 0
            ? undefined
            : data.totals
                  .map((total) =>
                      formatAmount(total.monthly, total.currencyCode),
                  )
                  .join(' + ');
    const shown = expanded
        ? data.charges
        : data.charges.slice(0, COLLAPSED_COUNT);
    // The plan reloads with the save; the card reloads right after it.
    const run: RunRecurringAction = (route, payload = {}) =>
        save(
            route,
            payload,
            null,
            () =>
                router.reload({
                    only: ['recurringCharges'],
                    onStart: () => setReloading(true),
                    onFinish: () => setReloading(false),
                }),
            { toastErrors: true },
        );

    return (
        <CardShell total={total}>
            {data.charges.length === 0 ? (
                <RecurringChargesEmpty />
            ) : (
                <>
                    <ul className="divide-y">
                        {shown.map((charge) => (
                            <RecurringChargeRow
                                key={charge.key}
                                charge={charge}
                                details={chargeDetails(
                                    charge,
                                    __('last charged on :date', {
                                        date: formatDate(
                                            charge.lastChargedOn,
                                            'd MMM yyyy',
                                            locale,
                                        ),
                                    }),
                                    formatAmount,
                                )}
                                busy={busy}
                                run={run}
                            />
                        ))}
                    </ul>
                    {data.charges.length > COLLAPSED_COUNT && (
                        <div className="border-t py-2">
                            <Button
                                variant="ghost"
                                size="sm"
                                onClick={() => setExpanded(!expanded)}
                                data-test="recurring-see-all"
                            >
                                {expanded
                                    ? __('Show less')
                                    : __('See all (:count)', {
                                          count: data.charges.length,
                                      })}
                            </Button>
                        </div>
                    )}
                </>
            )}
        </CardShell>
    );
}
