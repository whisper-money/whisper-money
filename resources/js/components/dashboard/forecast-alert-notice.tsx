import { store as snooze } from '@/actions/App/Http/Controllers/ForecastAlertSnoozeController';
import { index as forecastIndex } from '@/actions/App/Http/Controllers/ForecastController';
import {
    WARNING_OUTLINE,
    WARNING_SOLID,
} from '@/components/forecast/forecast-alerts';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { alertDayName, alertMonthName, listOf } from '@/lib/forecast/format';
import { type ForecastDashboardAlertData } from '@/types/forecast-entry';
import { todayDateString } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Link, useHttp } from '@inertiajs/react';
import { TriangleAlertIcon } from 'lucide-react';
import { useState } from 'react';

function sentenceCase(text: string): string {
    return text.charAt(0).toUpperCase() + text.slice(1);
}

function useDescription(
    alert: ForecastDashboardAlertData,
    today: string,
): string {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();

    if (alert.lowestBalance === null || alert.lowestOn === null) {
        return __('Your balance may not stretch that far that month.');
    }

    const replacements = {
        amount: formatAmount(alert.lowestBalance, alert.currencyCode, {
            fractionDigits: 0,
        }),
        date: alertDayName(alert.lowestOn, today, locale),
    };

    if (alert.causes.length === 0) {
        return __('You could drop to :amount around :date.', replacements);
    }

    return __('You could drop to :amount around :date because of :causes.', {
        ...replacements,
        causes: listOf(
            alert.causes.map((cause) => cause.name),
            locale,
        ),
    });
}

/**
 * The dashboard's warning that an account is about to run short, from the
 * forecast's stored alerts: drawn only when there is a strong one. "Remind
 * me" puts it away until the first day of the month before the problem one;
 * the card goes the moment it is clicked and the request goes out on its own,
 * as the monthly summary notice does. Should it fail, the card comes back.
 */
export function ForecastAlertNotice({
    alert,
}: {
    alert: ForecastDashboardAlertData;
}) {
    const locale = useLocale();
    const [snoozed, setSnoozed] = useState(false);
    const { post } = useHttp();
    const today = todayDateString();
    const description = useDescription(alert, today);
    const { remindOn } = alert;

    if (snoozed) {
        return null;
    }

    return (
        <Alert
            variant="warning"
            className="flex flex-col gap-3 p-4 sm:p-5"
            data-test="forecast-dashboard-alert"
        >
            <div className="flex items-start gap-2.5">
                <TriangleAlertIcon className="mt-0.5 size-5 shrink-0" />
                <div className="flex flex-col gap-1">
                    <AlertTitle className="text-sm font-semibold">
                        {__(':month looks tight in your :account', {
                            month: sentenceCase(
                                alertMonthName(alert.month, today, locale),
                            ),
                            account: alert.accountName,
                        })}
                    </AlertTitle>
                    <AlertDescription className="text-sm text-pretty">
                        {description}
                    </AlertDescription>
                </div>
            </div>
            <div className="flex flex-wrap gap-2">
                <Button className={WARNING_SOLID} asChild>
                    <Link
                        href={
                            forecastIndex({
                                query: { account: alert.accountId },
                            }).url
                        }
                    >
                        {__('See forecast')}
                    </Link>
                </Button>
                {remindOn !== null && (
                    <Button
                        variant="outline"
                        className={WARNING_OUTLINE}
                        onClick={() => {
                            setSnoozed(true);
                            post(snooze(alert.id).url, {
                                onError: () => setSnoozed(false),
                                onHttpException: () => setSnoozed(false),
                                onNetworkError: () => setSnoozed(false),
                            });
                        }}
                    >
                        {__('Remind me in :month', {
                            month: alertMonthName(
                                remindOn.slice(0, 7),
                                today,
                                locale,
                            ),
                        })}
                    </Button>
                )}
            </div>
        </Alert>
    );
}
