import {
    apply,
    destroy,
} from '@/actions/App/Http/Controllers/Forecast/ForecastSimulationController';
import { index as forecastIndex } from '@/actions/App/Http/Controllers/ForecastController';
import {
    type ForecastEditTarget,
    useForecastEditor,
} from '@/components/forecast/forecast-editor';
import { frequencyLabel } from '@/components/forecast/forecast-sheet-parts';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
    StatTile,
    StatTileDescription,
    StatTileLabel,
    StatTileTrend,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { useForecastSave } from '@/hooks/use-forecast-save';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { chartRoleColors } from '@/lib/chart-colors';
import { monthLongName, monthWithYear } from '@/lib/forecast/format';
import {
    planLine,
    simulationEnd,
    simulationPrefill,
} from '@/lib/forecast/simulation';
import { cn } from '@/lib/utils';
import {
    type ForecastAccountTab,
    type ForecastAllPlan,
    type ForecastHorizon,
    type ForecastPlan,
    type ForecastSimulation,
    type ForecastSimulationAccount,
    type ForecastSimulationChange,
    type ForecastSimulationFields,
    type ForecastSimulationVerdict,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';

function typeLabel(type: ForecastSimulationFields['type']): string {
    switch (type) {
        case 'expense':
            return __('Expense');
        case 'income':
            return __('Inflow');
        case 'transfer':
            return __('Transfer');
    }
}

/**
 * "Transferencia · 1.000 € · Mensual · Payroll → Index funds · desde
 * diciembre": the line being simulated, in one line.
 */
function lineSummary(
    fields: ForecastSimulationFields,
    accounts: ForecastAccountTab[],
    locale: string,
    formatAmount: ReturnType<typeof useFormatAmount>['formatAmount'],
): string {
    const nameOf = (id: string | null | undefined) =>
        accounts.find((account) => account.id === id)?.name ?? '';
    const source = accounts.find((account) => account.id === fields.account_id);
    const where =
        fields.type === 'transfer'
            ? `${nameOf(fields.account_id)} → ${nameOf(fields.destination_account_id) || __('Outside Whisper Money')}`
            : nameOf(fields.account_id);
    const month = monthLongName(fields.date.slice(0, 7), locale);

    return [
        fields.name || typeLabel(fields.type),
        formatAmount(fields.amount, source?.currencyCode ?? 'EUR', {
            fractionDigits: 0,
        }),
        frequencyLabel(fields.frequency),
        where,
        fields.frequency === 'once'
            ? __('in :month', { month })
            : __('from :month', { month }),
    ].join(' · ');
}

/**
 * "Index funds contribution · 500 € → 1.000 € · Mensual · desde enero": the
 * change being simulated, in one line. Only what it changes moves.
 */
function changeSummary(
    change: ForecastSimulationChange,
    accounts: ForecastAccountTab[],
    locale: string,
    formatAmount: ReturnType<typeof useFormatAmount>['formatAmount'],
): string {
    const { fields, definition } = change;
    const currencyCode =
        accounts.find((account) => account.id === change.accountId)
            ?.currencyCode ?? 'EUR';
    const format = (amount: number) =>
        formatAmount(amount, currencyCode, { fractionDigits: 0 });
    const after = fields.amount ?? change.before;
    const frequency = fields.frequency ?? definition.frequency;
    const month = monthLongName(fields.occurrence_date.slice(0, 7), locale);

    return [
        change.name,
        after === change.before
            ? format(after)
            : `${format(change.before)} → ${format(after)}`,
        frequency === definition.frequency
            ? frequencyLabel(frequency)
            : `${frequencyLabel(definition.frequency)} → ${frequencyLabel(frequency)}`,
        fields.day ? __('day :day', { day: fields.day }) : null,
        fields.scope === 'occurrence'
            ? __('only in :month', { month })
            : __('from :month', { month }),
    ]
        .filter((part) => part !== null)
        .join(' · ');
}

/** What is being simulated, in one line: a new line or a change to one. */
function useSummary(
    simulation: ForecastSimulation,
    accounts: ForecastAccountTab[],
): string {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();

    if (simulation.change !== null) {
        return changeSummary(simulation.change, accounts, locale, formatAmount);
    }

    return simulation.fields === null
        ? ''
        : lineSummary(simulation.fields, accounts, locale, formatAmount);
}

/**
 * What "Edit" opens: the line sheet on the change being simulated, when
 * the plan shows its line, or the add sheet on the new line.
 */
function editTarget(
    simulation: ForecastSimulation,
    plan: ForecastPlan | ForecastAllPlan,
): ForecastEditTarget | null {
    const { change, fields } = simulation;

    if (change === null) {
        return fields === null
            ? null
            : {
                  kind: 'add',
                  fromSimulation: true,
                  prefill: simulationPrefill(fields),
              };
    }

    const line = planLine(plan, change.itemId);

    return line === undefined
        ? null
        : {
              kind: 'line',
              line,
              month: change.fields.occurrence_date.slice(0, 7),
              change,
          };
}

/** The headline, the supporting line and the headline's tone of the verdict. */
function useVerdictText(verdict: ForecastSimulationVerdict) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const { alert, lowest, netWorth } = verdict;
    const format = (amount: number, currencyCode: string) =>
        formatAmount(amount, currencyCode, { fractionDigits: 0 });
    const change = netWorth.after - netWorth.before;
    const end = monthLongName(netWorth.month, locale);
    let detail: string;

    if (verdict.reason === 'alert' && alert.effect === 'fixes') {
        detail = __(
            'It fixes the warning: :account no longer goes below its minimum',
            { account: alert.accountName ?? '' },
        );
    } else if (verdict.reason === 'alert' && alert.effect === 'creates') {
        detail = __(':account goes below its minimum in :month', {
            account: alert.accountName ?? '',
            month: monthLongName(alert.month ?? netWorth.month, locale),
        });
    } else if (verdict.reason === 'alert' && alert.effect === 'eases') {
        detail = __("It eases the warning on :account, but doesn't fix it", {
            account: alert.accountName ?? '',
        });
    } else if (verdict.reason === 'alert') {
        detail = __('It worsens the warning on :account', {
            account: alert.accountName ?? '',
        });
    } else if (verdict.reason === 'lowest' && lowest !== null) {
        detail = __(
            lowest.after < lowest.before
                ? ":account's lowest point drops to :amount"
                : ":account's lowest point rises to :amount",
            {
                account: lowest.accountName,
                amount: format(lowest.after, lowest.currencyCode),
            },
        );
    } else if (verdict.reason === 'growth') {
        detail = __(
            change > 0
                ? '+:amount of estimated growth by :month'
                : ':amount less estimated growth by :month',
            {
                amount: format(Math.abs(change), netWorth.currencyCode),
                month: end,
            },
        );
    } else if (verdict.reason === 'netWorth') {
        detail = __(
            change > 0
                ? ':amount more in your accounts by the end of :month'
                : ':amount less in your accounts by the end of :month',
            {
                amount: format(Math.abs(change), netWorth.currencyCode),
                month: end,
            },
        );
    } else {
        detail = __('It does not change your accounts in the months shown');
    }

    if (verdict.reason !== 'alert' && alert.effect === 'unchanged') {
        detail = `${detail} · ${__('the warning stays as it is')}`;
    }

    switch (verdict.level) {
        case 'improves':
            return {
                headline: __('Improves your situation'),
                detail,
                tone: 'text-success',
            };
        case 'worsens':
            return {
                headline: __('Worsens your situation'),
                detail,
                // Running short is a risk; anything else is only unfavourable.
                tone:
                    verdict.reason === 'alert'
                        ? 'text-warning'
                        : 'text-muted-foreground',
            };
        case 'neutral':
            return {
                headline:
                    verdict.reason === 'lowest' && lowest !== null
                        ? __('Neutral, but watch :account', {
                              account: lowest.accountName,
                          })
                        : __('Neutral'),
                detail,
                tone: 'text-foreground',
            };
    }
}

/** Keeping the simulation in the plan, or discarding it. */
function SimulationActions({ size }: { size?: 'sm' }) {
    const { save, processing } = useForecastSave();

    return (
        <>
            <Button
                variant="outline"
                size={size}
                disabled={processing}
                onClick={() => save(destroy(), {}, null)}
                data-test="forecast-simulation-discard"
            >
                {__('Discard')}
            </Button>
            <Button
                size={size}
                disabled={processing}
                // Kept, it is checked again: say why when it no longer can be.
                onClick={() =>
                    save(apply(), {}, null, undefined, { toastErrors: true })
                }
                data-test="forecast-simulation-apply"
            >
                {__('Keep it in my plan')}
            </Button>
        </>
    );
}

/** Stays at the top of the content while the page scrolls, over the cards. */
const STICKY = 'sticky top-2 z-20 shadow-md';

/**
 * The bar over a forecast worked out with a line that is not stored: whether
 * it improves or worsens the user's money and why, what is being simulated,
 * and the three ways out of it. Editing opens the sheet on the same line;
 * keeping it adds it to the plan; discarding it puts the forecast back as
 * it was.
 */
export function ForecastSimulationBar({
    simulation,
    accounts,
    plan,
}: {
    simulation: ForecastSimulation;
    accounts: ForecastAccountTab[];
    plan: ForecastPlan | ForecastAllPlan;
}) {
    const editor = useForecastEditor();
    const summary = useSummary(simulation, accounts);
    const target = editTarget(simulation, plan);
    const verdict = useVerdictText(simulation.verdict);
    // Pinned while the page scrolls: on a phone its buttons stay on one row.
    const size = useIsMobile() ? 'sm' : undefined;

    return (
        <Card
            role="status"
            className={cn(STICKY, 'py-3')}
            data-test="forecast-simulation-bar"
            data-verdict={simulation.verdict.level}
        >
            <CardContent className="flex flex-wrap items-center gap-3 px-4">
                <div className="flex min-w-0 flex-1 basis-64 flex-col gap-0.5">
                    <span className="truncate text-xs text-muted-foreground">
                        {__('Simulation not saved')} · {summary}
                    </span>
                    <span
                        className={cn('text-sm font-semibold', verdict.tone)}
                        data-test="forecast-simulation-verdict"
                    >
                        {verdict.headline}
                    </span>
                    <span className="text-sm text-muted-foreground">
                        {verdict.detail}
                    </span>
                </div>
                <div className="flex flex-wrap gap-2">
                    <Button
                        variant="outline"
                        size={size}
                        disabled={editor === null || target === null}
                        onClick={() => target && editor?.open(target)}
                        data-test="forecast-simulation-edit"
                    >
                        {__('Edit')}
                    </Button>
                    <SimulationActions size={size} />
                </div>
            </CardContent>
        </Card>
    );
}

/**
 * The bar on an account the simulation does not move: only that there is
 * one, the ways out of it, and a link to where it shows (the account it
 * moves, or every account for a transfer between two of them).
 */
export function ForecastSimulationElsewhereBar({
    simulation,
    horizon,
}: {
    simulation: ForecastSimulation;
    horizon: ForecastHorizon;
}) {
    return (
        <Card
            role="status"
            size="sm"
            className={cn(STICKY, 'py-2')}
            data-test="forecast-simulation-elsewhere"
        >
            <CardContent className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3">
                <span className="min-w-0 flex-1 basis-56 text-sm">
                    {__(
                        "There is an unsaved simulation · it doesn't affect this account",
                    )}{' '}
                    <Link
                        href={
                            forecastIndex({
                                query: {
                                    // A transfer between two accounts shows whole on "All accounts".
                                    account:
                                        simulation.accounts.length === 1
                                            ? simulation.accounts[0].id
                                            : 'all',
                                    horizon,
                                },
                            }).url
                        }
                        className="font-medium whitespace-nowrap underline underline-offset-4"
                        data-test="forecast-simulation-see"
                    >
                        {__('See it')}
                    </Link>
                </span>
                <div className="flex gap-2">
                    <SimulationActions size="sm" />
                </div>
            </CardContent>
        </Card>
    );
}

const SPARK_WIDTH = 100;
const SPARK_HEIGHT = 40;

/** The account's close month by month, without the simulation (dashed) and with it. */
function Sparkline({ account }: { account: ForecastSimulationAccount }) {
    const values = account.months.flatMap((month) => [
        month.before,
        month.after,
    ]);
    const floor = Math.min(...values, account.threshold ?? Infinity);
    const top = Math.max(...values);
    const span = top - floor || 1;
    const x = (index: number) =>
        (index / Math.max(account.months.length - 1, 1)) * SPARK_WIDTH;
    const y = (value: number) =>
        SPARK_HEIGHT - ((value - floor) / span) * SPARK_HEIGHT;
    const path = (pick: 'before' | 'after') =>
        account.months
            .map(
                (month, index) =>
                    `${index === 0 ? 'M' : 'L'}${x(index).toFixed(1)},${y(month[pick]).toFixed(1)}`,
            )
            .join(' ');

    return (
        <svg
            viewBox={`0 0 ${SPARK_WIDTH} ${SPARK_HEIGHT}`}
            preserveAspectRatio="none"
            className="h-12 w-full overflow-visible"
            aria-hidden="true"
        >
            {account.threshold !== null && (
                <line
                    x1={0}
                    x2={SPARK_WIDTH}
                    y1={y(account.threshold)}
                    y2={y(account.threshold)}
                    stroke="var(--warning)"
                    strokeDasharray="3 3"
                    vectorEffect="non-scaling-stroke"
                />
            )}
            <path
                d={path('before')}
                fill="none"
                stroke="var(--muted-foreground)"
                strokeWidth={1.5}
                strokeDasharray="4 3"
                vectorEffect="non-scaling-stroke"
            />
            <path
                d={path('after')}
                fill="none"
                stroke={chartRoleColors.accountMainLineColor}
                strokeWidth={2}
                vectorEffect="non-scaling-stroke"
            />
        </svg>
    );
}

function ImpactCard({ account }: { account: ForecastSimulationAccount }) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const end = simulationEnd(account);
    const format = (amount: number) =>
        formatAmount(amount, account.currencyCode, { fractionDigits: 0 });

    return (
        <Card className="py-4" data-test="forecast-simulation-account">
            <CardContent className="flex flex-col gap-3 px-4">
                <div className="flex items-baseline justify-between gap-2">
                    <span className="truncate text-sm font-semibold">
                        {account.name}
                    </span>
                    <span className="shrink-0 text-xs text-muted-foreground">
                        {account.role === 'from'
                            ? __('The money leaves it')
                            : __('The money arrives here')}
                    </span>
                </div>
                <StatTile size="md">
                    <StatTileLabel>
                        {end.month === null
                            ? null
                            : __('At the end of :month', {
                                  month: monthWithYear(end.month, locale),
                              })}
                    </StatTileLabel>
                    <StatTileValue>
                        <AmountDisplay
                            amountInCents={end.after}
                            currencyCode={account.currencyCode}
                            minimumFractionDigits={0}
                            maximumFractionDigits={0}
                        />
                    </StatTileValue>
                    <StatTileTrend
                        className={cn(
                            end.change > 0
                                ? 'text-success'
                                : 'text-muted-foreground',
                        )}
                    >
                        {__(':change against not simulating it', {
                            change: `${end.change > 0 ? '+' : ''}${format(end.change)}`,
                        })}
                    </StatTileTrend>
                </StatTile>
                <Sparkline account={account} />
                <StatTileDescription
                    className={cn(end.shortMonth !== null && 'text-warning')}
                >
                    {end.shortMonth !== null
                        ? __(
                              'It falls under :amount in :month and reaches :lowest',
                              {
                                  amount: format(account.threshold ?? 0),
                                  month: monthLongName(end.shortMonth, locale),
                                  lowest: format(end.lowest),
                              },
                          )
                        : account.threshold !== null &&
                            end.lowest < account.threshold
                          ? __(
                                'It already falls under :amount without it; with it, it reaches :lowest',
                                {
                                    amount: format(account.threshold),
                                    lowest: format(end.lowest),
                                },
                            )
                          : account.threshold !== null
                            ? __('It never falls under :amount', {
                                  amount: format(account.threshold),
                              })
                            : __('Without the simulation: :amount', {
                                  amount: format(end.before),
                              })}
                </StatTileDescription>
            </CardContent>
        </Card>
    );
}

/**
 * "Cómo cambia cada cuenta": each account the simulated line moves, at the
 * end of the months shown with and without it, how it gets there, and
 * whether it falls under the balance it warns under because of it.
 */
export function ForecastSimulationImpact({
    simulation,
}: {
    simulation: ForecastSimulation;
}) {
    if (simulation.accounts.length === 0) {
        return null;
    }

    return (
        <section
            className="flex flex-col gap-3"
            aria-labelledby="forecast-simulation-impact"
        >
            <h2
                id="forecast-simulation-impact"
                className="text-base font-semibold"
            >
                {__('How each account changes')}
            </h2>
            <div className="grid gap-3 sm:grid-cols-2">
                {simulation.accounts.map((account) => (
                    <ImpactCard key={account.id} account={account} />
                ))}
            </div>
        </section>
    );
}
