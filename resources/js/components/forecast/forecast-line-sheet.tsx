import {
    destroy,
    update,
} from '@/actions/App/Http/Controllers/Forecast/ForecastItemController';
import {
    keepChange,
    storeChange,
} from '@/actions/App/Http/Controllers/Forecast/ForecastSimulationController';
import { type ForecastSheetProps } from '@/components/forecast/forecast-editor';
import {
    Field,
    ForecastSheet,
    FrequencySelect,
    ImpactCallout,
    ScopeChoice,
} from '@/components/forecast/forecast-sheet-parts';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { AmountInput } from '@/components/ui/amount-input';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { useForecastSave } from '@/hooks/use-forecast-save';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { monthStart } from '@/lib/forecast/calendar';
import {
    accountMonths,
    amountOn,
    editedDefinitions,
    impactOn,
    type LineEdit,
    type LineEditScope,
    withLine,
} from '@/lib/forecast/edits';
import {
    dayOf,
    lineKindLabel,
    monthLongName,
    monthWithYear,
} from '@/lib/forecast/format';
import { withoutChange } from '@/lib/forecast/simulation';
import {
    type ExpandableForecastItem,
    type ForecastFrequency,
} from '@/lib/forecast/types';
import {
    type ForecastLine,
    type ForecastSimulationChange,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { useState } from 'react';

/** The signed amount the line's occurrence on `date` has today. */
function occurrenceAmount(
    definition: ExpandableForecastItem,
    date: string,
): number {
    const override = definition.overrides?.find(
        (candidate) => candidate.occurrenceDate === date,
    );

    return override?.amount ?? amountOn(definition.versions, date) ?? 0;
}

function PaymentsList({
    line,
    currencyCode,
}: {
    line: ForecastLine;
    currencyCode: string;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const amount = Math.abs(amountOn(line.definition.versions, '9999') ?? 0);
    const percent =
        amount === 0 ? 0 : Math.round((100 * line.amountTolerance) / amount);
    const values = {
        name: line.matchText ?? line.name,
        days: line.dateWindowDays,
        percent,
    };

    return (
        <div className="flex flex-col gap-2 rounded-lg bg-muted/60 p-3.5">
            <span className="text-sm font-medium">{__('Planned vs real')}</span>
            {line.payments.length > 0 ? (
                <div className="grid grid-cols-[minmax(0,1fr)_auto_auto] gap-x-4 gap-y-1.5 text-sm tabular-nums">
                    {line.payments.map((payment) => (
                        <div key={payment.occurrenceDate} className="contents">
                            <span className="text-muted-foreground">
                                {monthLongName(
                                    payment.occurrenceDate.slice(0, 7),
                                    locale,
                                )}
                            </span>
                            <span className="flex flex-col items-end">
                                {formatAmount(
                                    Math.abs(payment.real),
                                    currencyCode,
                                    { fractionDigits: 0 },
                                )}
                                {payment.real !== payment.planned && (
                                    <span className="text-xs text-muted-foreground">
                                        {__('planned :amount', {
                                            amount: formatAmount(
                                                Math.abs(payment.planned),
                                                currencyCode,
                                                { fractionDigits: 0 },
                                            ),
                                        })}
                                    </span>
                                )}
                            </span>
                            <span className="text-success">
                                {__('✓ matched')}
                            </span>
                        </div>
                    ))}
                </div>
            ) : (
                <span className="text-sm text-muted-foreground">
                    {__('No payment has been matched to it yet.')}
                </span>
            )}
            <span className="text-xs text-muted-foreground">
                {line.matchText
                    ? __(
                          'We only match it with payments of «:name» within ±:days days and ±:percent% of the amount.',
                          values,
                      )
                    : __(
                          'We match it with payments within ±:days days and ±:percent% of the amount.',
                          values,
                      )}
            </span>
        </div>
    );
}

/** "Dejar de prever", once the user confirms: the line stops counting from now on. */
function StopForecasting({
    name,
    onConfirm,
    disabled,
}: {
    name: string;
    onConfirm: () => void;
    disabled: boolean;
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button
                    variant="ghost"
                    className="text-destructive hover:text-destructive"
                    disabled={disabled}
                >
                    {__('Stop forecasting it')}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        {__('Stop forecasting :name?', { name })}
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        {__(
                            'It leaves the forecast in every month and payments stop being matched to it. What was already paid stays in your transactions.',
                        )}
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>{__('Cancel')}</AlertDialogCancel>
                    <AlertDialogAction
                        className="bg-destructive text-white hover:bg-destructive/90"
                        onClick={onConfirm}
                    >
                        {__('Stop forecasting it')}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

/**
 * "Editar previsión": one occurrence of a concrete line. The amount, the
 * months it affects (only this one, or from it on), the repetition and the
 * day; what was paid before and how it is recognised; what the change does
 * to the lowest balance, worked out on the client before saving.
 *
 * "See it first in the forecast" only shows the change in the forecast,
 * which the user then keeps or discards (see ForecastSimulation); "Save"
 * stores it. Opened from the simulation bar (`change`), the sheet opens on
 * the change being simulated and on the line as it is stored, compares
 * against the forecast without the change, and seeing it again is the main
 * action.
 */
export function ForecastLineSheet({
    forecast,
    projectionInput: pageInput,
    onClose,
    line,
    month,
    change,
}: ForecastSheetProps & {
    line: ForecastLine;
    month: string;
    change?: ForecastSimulationChange;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const { save, processing, errors } = useForecastSave();
    const projectionInput = change
        ? withoutChange(pageInput, change)
        : pageInput;
    const definition = change?.definition ?? line.definition;
    const occurrenceDate =
        change?.fields.occurrence_date ??
        line.occurrenceDates[month] ??
        line.current.date ??
        `${month}-01`;
    const original = occurrenceAmount(definition, occurrenceDate);
    const sign = original < 0 ? -1 : 1;
    const isOnce = definition.frequency === 'once';
    const [amount, setAmount] = useState(
        change?.fields.amount ?? Math.abs(original),
    );
    const [scope, setScope] = useState<LineEditScope>(
        change?.fields.scope ?? 'from_here',
    );
    const [frequency, setFrequency] = useState<ForecastFrequency>(
        change?.fields.frequency ?? definition.frequency,
    );
    const movedTo = definition.overrides?.find(
        (override) => override.occurrenceDate === occurrenceDate,
    )?.movedTo;
    const initialDay = dayOf(movedTo ?? occurrenceDate);
    const [day, setDay] = useState(String(change?.fields.day ?? initialDay));
    const currencyCode = forecast.currencyCode;
    const format = (value: number) =>
        formatAmount(Math.abs(value), currencyCode, { fractionDigits: 0 });
    const monthLabel = monthWithYear(month, locale);

    const parsedDay = Number(day);
    const edit: LineEdit = {
        scope,
        occurrenceDate,
        amount: amount === Math.abs(original) ? null : sign * amount,
        frequency:
            scope === 'from_here' && frequency !== definition.frequency
                ? frequency
                : null,
        day:
            Number.isInteger(parsedDay) &&
            parsedDay >= 1 &&
            parsedDay <= 31 &&
            parsedDay !== initialDay
                ? parsedDay
                : null,
    };
    const edited = withLine(
        projectionInput,
        line.id,
        editedDefinitions(
            definition,
            edit,
            forecast.today,
            line.payments.some(
                (payment) => payment.occurrenceDate < occurrenceDate,
            ),
        ),
    );
    const impact = impactOn(
        change
            ? accountMonths(projectionInput, forecast.account.id)
            : forecast.projection,
        accountMonths(edited, forecast.account.id),
    );
    const unchanged =
        edit.amount === null && edit.frequency === null && edit.day === null;

    const submit = (route: Parameters<typeof save>[0]) =>
        save(
            route,
            {
                scope: edit.scope,
                occurrence_date: occurrenceDate,
                amount: edit.amount === null ? null : amount,
                frequency: edit.frequency,
                day: edit.day,
            },
            { input: edited, itemIds: [line.id] },
            onClose,
        );

    const stop = () =>
        save(
            destroy(line.id),
            {},
            {
                input: withLine(projectionInput, line.id, []),
                itemIds: [line.id],
            },
            onClose,
        );

    const disabled = processing || unchanged || amount <= 0;

    /** Shows the change in the forecast without saving it: the main action when changing a simulation. */
    const seeItFirst = (
        <Button
            variant={change ? 'default' : 'outline'}
            onClick={() => submit(storeChange(line.id))}
            disabled={disabled}
            data-test="forecast-line-simulate"
        >
            {__('See it first in the forecast')}
        </Button>
    );

    return (
        <ForecastSheet
            open
            onOpenChange={(open) => !open && onClose()}
            eyebrow={`${lineKindLabel(line.kind)} · ${forecast.account.name}`}
            title={`${line.name} · ${monthLabel}`}
            testId="forecast-line-sheet"
            footer={
                <div className="flex w-full flex-col gap-2">
                    {change && seeItFirst}
                    <Button
                        variant={change ? 'outline' : 'default'}
                        onClick={() =>
                            submit(
                                change ? keepChange(line.id) : update(line.id),
                            )
                        }
                        disabled={disabled}
                        data-test="forecast-line-submit"
                    >
                        {change ? __('Keep it in my plan') : __('Save')}
                    </Button>
                    {!change && seeItFirst}
                    <Button variant="ghost" onClick={onClose}>
                        {__('Cancel')}
                    </Button>
                    {!change && (
                        <div className="flex flex-col border-t pt-2">
                            <StopForecasting
                                name={line.name}
                                onConfirm={stop}
                                disabled={processing}
                            />
                        </div>
                    )}
                </div>
            }
        >
            <Field
                label={__('Amount')}
                htmlFor="forecast-line-amount"
                hint={__('Before: :amount', { amount: format(original) })}
                error={errors.amount}
            >
                <AmountInput
                    id="forecast-line-amount"
                    value={amount}
                    onChange={(value) => setAmount(Math.abs(value))}
                    currencyCode={currencyCode}
                    commitOnChange
                />
            </Field>

            {!isOnce && (
                <ScopeChoice
                    value={scope}
                    onChange={setScope}
                    options={[
                        {
                            value: 'occurrence',
                            label: __('Only :month', { month: monthLabel }),
                            description: __(
                                'An exception. The other months stay at :amount.',
                                { amount: format(original) },
                            ),
                        },
                        {
                            value: 'from_here',
                            label: __(':month onwards', {
                                month: monthLabel,
                            }),
                            description: __(
                                'Until :month it stays at :amount.',
                                {
                                    month: monthLongName(
                                        monthStart(occurrenceDate, -1).slice(
                                            0,
                                            7,
                                        ),
                                        locale,
                                    ),
                                    amount: format(original),
                                },
                            ),
                        },
                    ]}
                />
            )}
            {errors.occurrence_date && (
                <p className="text-sm text-destructive">
                    {errors.occurrence_date}
                </p>
            )}

            <div className="grid grid-cols-2 gap-3">
                <Field
                    label={__('Repetition')}
                    htmlFor="forecast-line-frequency"
                >
                    <FrequencySelect
                        id="forecast-line-frequency"
                        value={frequency}
                        onChange={setFrequency}
                        disabled={scope === 'occurrence'}
                    />
                </Field>
                <Field
                    label={__('Day')}
                    htmlFor="forecast-line-day"
                    error={errors.day}
                >
                    <Input
                        id="forecast-line-day"
                        inputMode="numeric"
                        value={day}
                        onChange={(event) => setDay(event.target.value)}
                    />
                </Field>
            </div>

            <PaymentsList line={line} currencyCode={currencyCode} />

            <ImpactCallout
                impact={impact}
                currencyCode={currencyCode}
                threshold={forecast.account.alertThreshold}
                today={forecast.today}
            />
        </ForecastSheet>
    );
}
