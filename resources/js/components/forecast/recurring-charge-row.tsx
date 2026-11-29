import {
    store as drop,
    destroy as undoDrop,
} from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringDropController';
import {
    store as keep,
    destroy as undoKeep,
} from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKeepController';
import { update as moveKind } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKindController';
import { AiSparkleIcon } from '@/components/ui/ai-sparkle-icon';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
    EmptyState,
    EmptyStateDescription,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { Skeleton } from '@/components/ui/skeleton';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { monthWithYear } from '@/lib/forecast/format';
import { cn } from '@/lib/utils';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import {
    ArrowRightLeft,
    CalendarSync,
    CircleDashed,
    Ellipsis,
    Lock,
} from 'lucide-react';
import { type ComponentProps, useEffect, useState } from 'react';

/*
 * A recurring charge as a row, and what the user can do about it: keep it,
 * drop it (unless it is a fixed cost), undo either, or move it to
 * Subscriptions or Fixed (by hand, or over what the AI said). The Forecast page's "Recurring transactions" card
 * and the Transactions page's "Recurring charges" panel both list them so.
 */

type RouteDefinition = {
    url: string;
    method: 'get' | 'post' | 'put' | 'patch' | 'delete';
};

/** Sends one of a charge's actions; whoever lists it decides how. */
export type RunRecurringAction = (
    route: RouteDefinition,
    data?: Record<string, string>,
) => void;

export function frequencyLabel(
    frequency: ForecastRecurringCharge['frequency'],
): string {
    switch (frequency) {
        case 'weekly':
            return __('Weekly');
        case 'monthly':
            return __('Monthly');
        case 'bimonthly':
            return __('Bimonthly');
        case 'quarterly':
            return __('Quarterly');
        case 'yearly':
            return __('Yearly');
    }
}

/**
 * The charges while their data is on its way, with the last data they had
 * kept through the reload that follows an action, so the list does not blink.
 */
export function useLastCharges(
    charges: ForecastRecurringCharges | undefined,
): ForecastRecurringCharges | undefined {
    const [last, setLast] = useState(charges);

    useEffect(() => {
        if (charges !== undefined) {
            setLast(charges);
        }
    }, [charges]);

    return charges ?? last;
}

/**
 * "Monthly · Checking · <when> · ≈ €192 a year", `when` being the date the
 * list cares about (the last charge, or the next one).
 */
export function chargeDetails(
    charge: ForecastRecurringCharge,
    when: string,
    formatAmount: (amount: number, currencyCode: string) => string,
): string {
    return [
        frequencyLabel(charge.frequency),
        charge.frequency === 'monthly'
            ? null
            : __('≈ :amount a month', {
                  amount: formatAmount(charge.monthly, charge.currencyCode),
              }),
        charge.accountName,
        when,
        __('≈ :amount a year', {
            amount: formatAmount(charge.yearly, charge.currencyCode),
        }),
    ]
        .filter(Boolean)
        .join(' · ');
}

/** A state badge and its Undo. */
function MarkedCharge({
    charge,
    label,
    test,
    busy,
    onUndo,
}: {
    charge: ForecastRecurringCharge;
    label: string;
    test: string;
    busy: boolean;
    onUndo: () => void;
}) {
    return (
        <div className="flex flex-wrap items-center gap-2">
            <Badge variant="secondary" data-test={test}>
                {label}
            </Badge>
            <Button
                variant="link"
                size="sm"
                className="h-auto px-0"
                disabled={busy}
                onClick={onUndo}
                aria-label={__('Undo for :name', { name: charge.name })}
                data-test={`${test}-undo`}
            >
                {__('Undo')}
            </Button>
        </div>
    );
}

/** What the user can do about a charge, or what they already did. */
function ChargeActions({
    charge,
    busy,
    run,
    hasForecast,
}: {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
    hasForecast: boolean;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const key = { key: charge.key };

    if (charge.drop !== null) {
        const { id, month, reduction } = charge.drop;
        const dropped = __('Dropped from :month', {
            month: monthWithYear(month, locale),
        });

        return (
            <MarkedCharge
                charge={charge}
                label={
                    hasForecast && reduction < charge.monthly
                        ? __(':dropped · the forecast only had :amount left', {
                              dropped,
                              amount: formatAmount(
                                  reduction,
                                  charge.currencyCode,
                              ),
                          })
                        : dropped
                }
                test="recurring-dropped"
                busy={busy}
                onUndo={() => run(undoDrop(id))}
            />
        );
    }

    if (charge.kept) {
        return (
            <MarkedCharge
                charge={charge}
                label={__('Kept')}
                test="recurring-kept"
                busy={busy}
                onUndo={() => run(undoKeep(), key)}
            />
        );
    }

    return (
        <div className="flex items-center gap-2">
            {charge.canDrop && charge.kind !== 'fixed' && (
                <Button
                    variant="outline"
                    size="sm"
                    disabled={busy}
                    onClick={() => run(drop(), key)}
                    aria-label={__('I’m dropping :name', {
                        name: charge.name,
                    })}
                    data-test="recurring-drop"
                >
                    {__('I’m dropping it')}
                </Button>
            )}
            <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => run(keep(), key)}
                aria-label={__('Keep :name', { name: charge.name })}
                data-test="recurring-keep"
            >
                {__('Keep')}
            </Button>
        </div>
    );
}

const kindLabels = {
    subscription: {
        icon: CalendarSync,
        label: () => __('Subscription (charge)'),
    },
    fixed: { icon: Lock, label: () => __('Fixed (charge)') },
    unclassified: {
        icon: CircleDashed,
        label: () => __('Unclassified (charge)'),
    },
} as const;

/** The AI's mark on a charge it classified, as on an AI-guessed category. */
function ClassifiedByAi() {
    return (
        <span
            className="mr-1 inline-flex align-[-0.125em]"
            aria-label={__('Classified by AI')}
            title={__('Classified by AI')}
            data-test="recurring-kind-ai"
        >
            <AiSparkleIcon className="size-3" />
        </span>
    );
}

/**
 * Ahead of a charge's details: which tab it sits in (where both are listed,
 * `withLabel`), and the AI's mark when the AI put it there.
 */
function ChargeKind({
    charge,
    withLabel,
}: {
    charge: ForecastRecurringCharge;
    withLabel: boolean;
}) {
    const byAi = charge.kindSource === 'ai' && charge.kind !== null;

    if (!withLabel && !byAi) {
        return null;
    }

    const { icon: Icon, label } = kindLabels[charge.kind ?? 'unclassified'];

    return (
        <>
            <span
                className={cn(
                    charge.kind === null
                        ? 'text-muted-foreground'
                        : 'font-medium text-foreground/80',
                )}
                data-test={`recurring-kind-${charge.kind ?? 'unclassified'}`}
            >
                {byAi && <ClassifiedByAi />}
                {withLabel && (
                    <>
                        <Icon
                            className="mr-1 inline size-3 align-[-0.125em]"
                            aria-hidden
                        />
                        {label()}
                    </>
                )}
            </span>
            {withLabel && ' · '}
        </>
    );
}

/** "⋯" on a charge: move it to a tab it is not in. */
function ChargeKindMenu({
    charge,
    busy,
    run,
}: {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
}) {
    const targets = (['subscription', 'fixed'] as const).filter(
        (kind) => kind !== charge.kind,
    );

    return (
        <DropdownMenu>
            <DropdownMenuTrigger asChild>
                <Button
                    variant="ghost"
                    size="icon"
                    className="size-8"
                    disabled={busy}
                    aria-label={__('More for :name', { name: charge.name })}
                    data-test="recurring-charge-menu"
                >
                    <Ellipsis className="size-4" />
                </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
                {targets.map((kind) => (
                    <DropdownMenuItem
                        key={kind}
                        onSelect={() =>
                            run(moveKind(), { key: charge.key, kind })
                        }
                        data-test="recurring-move-kind"
                    >
                        <ArrowRightLeft className="mr-2 size-4" />
                        {kind === 'fixed'
                            ? __('Move to Fixed')
                            : __('Move to Subscriptions')}
                    </DropdownMenuItem>
                ))}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

interface RecurringChargeRowProps extends Omit<
    ComponentProps<'li'>,
    'children'
> {
    charge: ForecastRecurringCharge;
    /** The line under its name: see `chargeDetails`. */
    details: string;
    busy: boolean;
    run: RunRecurringAction;
    /** Picked from somewhere else (a transaction's mark): drawn on a fill. */
    highlighted?: boolean;
    /** Offers to move it between Subscriptions and Fixed. */
    movable?: boolean;
    /** Says which tab it sits in: where all of them are listed. */
    showKind?: boolean;
    /**
     * Whether the user has the forecast: without it, a dropped charge does
     * not say how much of it the forecast had left.
     */
    hasForecast?: boolean;
}

/** A charge: its name and amount, a line of details, and its actions. */
export function RecurringChargeRow({
    charge,
    details,
    busy,
    run,
    highlighted = false,
    movable = false,
    showKind = false,
    hasForecast = true,
    className,
    ...props
}: RecurringChargeRowProps) {
    return (
        <li
            {...props}
            data-highlighted={highlighted || undefined}
            className={cn(
                'flex flex-col gap-2 py-3 sm:flex-row sm:items-center sm:justify-between sm:gap-4',
                highlighted && 'bg-muted',
                className,
            )}
            data-test="recurring-charge"
        >
            <div className="flex min-w-0 flex-col gap-0.5">
                <div className="flex items-baseline gap-2">
                    <span className="truncate font-medium">{charge.name}</span>
                    <AmountDisplay
                        amountInCents={-charge.amount}
                        currencyCode={charge.currencyCode}
                        className="shrink-0 tabular-nums"
                    />
                </div>
                <p className="text-xs text-muted-foreground">
                    {movable && (
                        <ChargeKind charge={charge} withLabel={showKind} />
                    )}
                    {details}
                </p>
            </div>
            <div className="flex items-center gap-1">
                <ChargeActions
                    charge={charge}
                    busy={busy}
                    run={run}
                    hasForecast={hasForecast}
                />
                {movable && (
                    <ChargeKindMenu charge={charge} busy={busy} run={run} />
                )}
            </div>
        </li>
    );
}

/** No charge repeats: what either list shows instead of its rows. */
export function RecurringChargesEmpty() {
    return (
        <EmptyState size="inline">
            <EmptyStateTitle>{__('Nothing repeats yet')}</EmptyStateTitle>
            <EmptyStateDescription>
                {__(
                    'When a charge comes back every month, quarter or year, it shows up here.',
                )}
            </EmptyStateDescription>
        </EmptyState>
    );
}

/** The rows while the deferred charges are on their way. */
export function RecurringChargesSkeleton({
    className,
}: {
    className?: string;
}) {
    return (
        <div
            className={cn('flex flex-col gap-3 py-4', className)}
            data-test="recurring-loading"
        >
            <Skeleton className="h-5 w-2/3" />
            <Skeleton className="h-5 w-1/2" />
            <Skeleton className="h-5 w-3/5" />
        </div>
    );
}
