import {
    apply,
    destroy,
} from '@/actions/App/Http/Controllers/Forecast/ForecastSimulationController';
import { useForecastEditor } from '@/components/forecast/forecast-editor';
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
import { chartRoleColors } from '@/lib/chart-colors';
import { monthLongName, monthWithYear } from '@/lib/forecast/format';
import { simulationEnd, simulationPrefill } from '@/lib/forecast/simulation';
import { cn } from '@/lib/utils';
import {
    type ForecastAccountTab,
    type ForecastSimulation,
    type ForecastSimulationAccount,
    type ForecastSimulationFields,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { ArrowLeftRightIcon } from 'lucide-react';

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
function useSummary(
    fields: ForecastSimulationFields,
    accounts: ForecastAccountTab[],
): string {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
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
 * The bar over a forecast worked out with a line that is not stored: what
 * is being simulated, and the three ways out of it. Editing opens the sheet
 * on the same line; keeping it adds it to the plan; discarding it puts the
 * forecast back as it was.
 */
export function ForecastSimulationBar({
    simulation,
    accounts,
}: {
    simulation: ForecastSimulation;
    accounts: ForecastAccountTab[];
}) {
    const editor = useForecastEditor();
    const { save, processing } = useForecastSave();
    const summary = useSummary(simulation.fields, accounts);

    return (
        <Card
            role="status"
            className="border-foreground bg-foreground py-3 text-background"
            data-test="forecast-simulation-bar"
        >
            <CardContent className="flex flex-wrap items-center gap-3 px-4">
                <ArrowLeftRightIcon
                    aria-hidden="true"
                    className="size-5 shrink-0"
                />
                <div className="flex min-w-0 flex-1 basis-64 flex-col gap-0.5">
                    <span className="text-sm font-semibold">
                        {__('Simulation not saved')}
                    </span>
                    <span className="text-sm opacity-80">{summary}</span>
                </div>
                <div className="flex flex-wrap gap-2">
                    <Button
                        variant="outline"
                        className="border-background/30 bg-transparent text-background hover:bg-background/10 hover:text-background"
                        disabled={editor === null}
                        onClick={() =>
                            editor?.open({
                                kind: 'add',
                                simulate: true,
                                prefill: simulationPrefill(simulation.fields),
                            })
                        }
                        data-test="forecast-simulation-edit"
                    >
                        {__('Edit')}
                    </Button>
                    <Button
                        variant="outline"
                        className="border-background/30 bg-transparent text-background hover:bg-background/10 hover:text-background"
                        disabled={processing}
                        onClick={() => save(destroy(), {}, null)}
                        data-test="forecast-simulation-discard"
                    >
                        {__('Discard')}
                    </Button>
                    <Button
                        className="bg-background text-foreground hover:bg-background/90"
                        disabled={processing}
                        onClick={() => save(apply(), {}, null)}
                        data-test="forecast-simulation-apply"
                    >
                        {__('Keep it in my plan')}
                    </Button>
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
