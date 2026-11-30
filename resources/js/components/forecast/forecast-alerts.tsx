import { useForecastEditor } from '@/components/forecast/forecast-editor';
import { suggestedTransfer } from '@/components/forecast/forecast-plan-table';
import { UpgradeDialog } from '@/components/subscription/upgrade-dialog';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { alertDayName, alertMonthName, listOf } from '@/lib/forecast/format';
import { cn } from '@/lib/utils';
import { type ForecastData } from '@/types/forecast';
import { __ } from '@/utils/i18n';
import {
    CircleAlertIcon,
    CircleCheckIcon,
    LockIcon,
    TriangleAlertIcon,
} from 'lucide-react';
import { useState } from 'react';

interface ForecastAlertsProps {
    forecast: ForecastData;
    onShowMonth: (month: string) => void;
    /** The phone's card: the text stacked over one full-width button. */
    compact?: boolean;
}

/** An outlined action on an amber warning. */
export const WARNING_OUTLINE =
    'border-warning/30 bg-background text-warning hover:text-warning';

/** The main action on an amber warning. */
export const WARNING_SOLID =
    'bg-warning text-warning-foreground hover:bg-warning/90';

function lockedTitle(count: number): string {
    if (count === 0) {
        return __('See the next 12 months with Pro');
    }

    return count === 1
        ? __('You have 1 warning further ahead')
        : __('You have :count warnings further ahead', { count });
}

export function FreePlanBanner({
    lockedAlertCount,
}: {
    lockedAlertCount: number;
}) {
    const [open, setOpen] = useState(false);

    return (
        <>
            <Alert
                role="status"
                className="flex flex-wrap items-center justify-between gap-4 bg-muted/50 px-4 py-4"
                data-test="forecast-free-banner"
            >
                <div className="flex items-start gap-3">
                    <LockIcon className="mt-0.5 size-5 shrink-0" />
                    <div className="flex flex-col gap-1">
                        <strong className="text-sm font-semibold">
                            {lockedTitle(lockedAlertCount)}
                        </strong>
                        <span className="text-sm text-muted-foreground">
                            {__(
                                'On the free plan you see next month. With Pro you see 12 months, we warn you before an account runs short and you can edit your plan.',
                            )}
                        </span>
                    </div>
                </div>
                <Button onClick={() => setOpen(true)}>
                    {__('Unlock 12 months with Pro')}
                </Button>
            </Alert>
            <UpgradeDialog
                open={open}
                onOpenChange={setOpen}
                source="forecast"
            />
        </>
    );
}

/**
 * "Around Sep 15, 2027 you could go below your 10,000 € minimum": the day
 * the balance falls under the account's threshold, with the year when it is
 * not this one.
 */
function strongAlertTitle(
    forecast: ForecastData,
    locale: string,
    format: (amount: number) => string,
): string {
    const { alert, account, today } = forecast;
    const minimum = account.alertThreshold ?? 0;
    const values = {
        date: alert.minDate ? alertDayName(alert.minDate, today, locale) : '',
        month: alertMonthName(alert.month as string, today, locale),
        minimum: format(minimum),
    };

    if (alert.minDate) {
        return minimum > 0
            ? __(
                  'Around :date you could go below your :minimum minimum',
                  values,
              )
            : __('Around :date you could go below zero', values);
    }

    return minimum > 0
        ? __('In :month you could go below your :minimum minimum', values)
        : __('In :month you could go below zero', values);
}

function StrongAlert({ forecast, onShowMonth, compact }: ForecastAlertsProps) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const { alert, currencyCode } = forecast;

    if (alert.month === null || alert.min === null) {
        return null;
    }

    const format = (amount: number) =>
        formatAmount(amount, currencyCode, { fractionDigits: 0 });
    const month = alertMonthName(alert.month, forecast.today, locale);
    const causes = alert.causes.map(
        (cause) => `${cause.name} (${format(cause.amount)})`,
    );
    const lowest = __('Most likely low: :amount.', {
        amount: format(alert.min),
    });

    return (
        <Alert
            variant="warning"
            className={cn(
                'flex gap-4 px-4 py-4',
                compact
                    ? 'flex-col gap-3 rounded-xl'
                    : 'flex-wrap items-center justify-between',
            )}
            data-test="forecast-alert-strong"
        >
            <div className="flex items-start gap-3">
                <TriangleAlertIcon className="mt-0.5 size-5 shrink-0" />
                <div className="flex flex-col gap-1">
                    <AlertTitle
                        className={cn(
                            'text-sm font-semibold',
                            compact && 'line-clamp-none',
                        )}
                    >
                        {strongAlertTitle(forecast, locale, format)}
                    </AlertTitle>
                    <AlertDescription>
                        {causes.length > 0
                            ? __(
                                  ':causes land that month. This is what you already know you will pay, not an estimate.',
                                  { causes: listOf(causes, locale) },
                              )
                            : __(
                                  'What you know you will pay and what you usually spend do not fit in the balance that month.',
                              )}{' '}
                        {lowest}
                    </AlertDescription>
                </div>
            </div>
            {compact ? (
                <CompactAction
                    forecast={forecast}
                    onShowMonth={() => onShowMonth(alert.month as string)}
                    label={__('See :month in the plan', { month })}
                />
            ) : (
                <div className="flex flex-wrap gap-2">
                    <Button
                        variant="outline"
                        className={WARNING_OUTLINE}
                        onClick={() => onShowMonth(alert.month as string)}
                    >
                        {__('See :month in the plan', { month })}
                    </Button>
                    <PlanTransferButton forecast={forecast} />
                </div>
            )}
        </Alert>
    );
}

/**
 * The phone's single full-width button: the suggested transfer when there is
 * one, else the month the problem is in.
 */
function CompactAction({
    forecast,
    onShowMonth,
    label,
}: {
    forecast: ForecastData;
    onShowMonth: () => void;
    label: string;
}) {
    const editor = useForecastEditor();
    const canTransfer =
        editor !== null &&
        forecast.accounts.some(
            (account) => account.id === forecast.alert.transfer?.fromAccountId,
        );

    if (canTransfer) {
        return (
            <PlanTransferButton
                forecast={forecast}
                className="h-auto min-h-11 w-full whitespace-normal"
            />
        );
    }

    return (
        <Button
            variant="outline"
            className={cn(
                WARNING_OUTLINE,
                'h-auto min-h-11 w-full whitespace-normal',
            )}
            onClick={onShowMonth}
        >
            {label}
        </Button>
    );
}

/** "Planificar traspaso de 500 € desde Ahorro": the suggested transfer, prefilled. */
function PlanTransferButton({
    forecast,
    className,
}: {
    forecast: ForecastData;
    className?: string;
}) {
    const editor = useForecastEditor();
    const { formatAmount } = useFormatAmount();
    const transfer = forecast.alert.transfer;
    const from = forecast.accounts.find(
        (account) => account.id === transfer?.fromAccountId,
    );

    if (transfer === null || from === undefined || editor === null) {
        return null;
    }

    return (
        <Button
            className={cn(WARNING_SOLID, className)}
            onClick={() =>
                editor.open(suggestedTransfer(transfer, forecast.account.id))
            }
            data-test="forecast-plan-transfer"
        >
            {__('Plan a transfer of :amount from :account', {
                amount: formatAmount(transfer.amount, forecast.currencyCode, {
                    fractionDigits: 0,
                }),
                account: from.name,
            })}
        </Button>
    );
}

function SoftAlert({ forecast }: { forecast: ForecastData }) {
    const locale = useLocale();
    const months = listOf(
        forecast.alert.softMonths.map((month) =>
            alertMonthName(month, forecast.today, locale),
        ),
        locale,
    );

    return (
        <Alert
            variant="warning"
            role="status"
            className="px-4"
            data-test="forecast-alert-soft"
        >
            <CircleAlertIcon />
            <AlertDescription className="text-sm">
                {__(
                    'In :months you are cutting it close: if you spend like in your worst months, the account could go below zero before you get paid.',
                    { months },
                )}
            </AlertDescription>
        </Alert>
    );
}

function AllGood({ forecast }: { forecast: ForecastData }) {
    return (
        <Alert
            role="status"
            className="border-success/30 bg-success/5 px-4 text-success"
            data-test="forecast-alert-ok"
        >
            <CircleCheckIcon />
            <AlertDescription className="text-sm text-success">
                {__(
                    'Your :account holds up for the next :count months, even if you spend like in your worst months.',
                    { account: forecast.account.name, count: forecast.horizon },
                )}
            </AlertDescription>
        </Alert>
    );
}

/**
 * The warnings above the forecast: the free plan's upsell, then a strong
 * problem (the balance falls below zero, or below the wanted minimum), a
 * soft one (only in the worst case), or that the account holds up. Without
 * Pro only the visible month is read, so "it holds up" is never said there.
 */
export function ForecastAlerts({
    forecast,
    onShowMonth,
    compact = false,
}: ForecastAlertsProps) {
    const { alert, isPro, lockedAlertCount } = forecast;

    return (
        <>
            {!isPro && (
                <FreePlanBanner lockedAlertCount={lockedAlertCount ?? 0} />
            )}
            {alert.level === 'strong' && (
                <StrongAlert
                    forecast={forecast}
                    onShowMonth={onShowMonth}
                    compact={compact}
                />
            )}
            {alert.softMonths.length > 0 && <SoftAlert forecast={forecast} />}
            {isPro && alert.level === 'ok' && <AllGood forecast={forecast} />}
        </>
    );
}
