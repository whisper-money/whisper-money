import { update as moveKind } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKindController';
import { AiSparkleIcon } from '@/components/ui/ai-sparkle-icon';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import {
    EmptyState,
    EmptyStateDescription,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { CalendarSync, CircleDashed, Lock } from 'lucide-react';
import { type ComponentProps, useEffect, useState } from 'react';

/*
 * A recurring charge as a row of the Transactions page's "Recurring charges"
 * panel: one control that opens it, and, while nobody has classified it,
 * "What is it?" with a pill for Subscription, one for Fixed and a quieter
 * one for "Not recurring".
 */

type RouteDefinition = {
    url: string;
    method: 'get' | 'post' | 'put' | 'patch' | 'delete';
};

/** Sends one of a charge's actions; whoever lists it decides how. */
export type RunRecurringAction = (
    route: RouteDefinition,
    data?: Record<string, string | null>,
    onSuccess?: () => void,
    /** Shows the server's message, in place of a toast. */
    onError?: (message: string) => void,
) => void;

/** Dismisses a charge as not recurring, with a way to undo it. */
export type DismissRecurringCharge = (charge: ForecastRecurringCharge) => void;

/**
 * Takes a linked concept out of a charge. One of its transactions links it
 * again to undo it; without any there is no undoing it.
 */
export type UnlinkRecurringConcept = (
    charge: Pick<ForecastRecurringCharge, 'key'>,
    link: { id: string; name: string },
    transactionId: string | null,
) => void;

/** A click on a toast (its Undo) is not one outside the panel: it stays open. */
export function keepOpenOnToast(event: Event) {
    if (
        event.target instanceof Element &&
        event.target.closest('[data-sonner-toast]')
    ) {
        event.preventDefault();
    }
}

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
        case 'semiannual':
            return __('Semiannual');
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

export const kindLabels = {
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
export function ClassifiedByAi({ className }: { className?: string }) {
    return (
        <span
            className={cn('mr-1 inline-flex align-[-0.125em]', className)}
            role="img"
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

interface RecurringChargeRowProps extends Omit<
    ComponentProps<'li'>,
    'children'
> {
    charge: ForecastRecurringCharge;
    /** The line under its name: see `chargeDetails`. */
    details: string;
    busy: boolean;
    run: RunRecurringAction;
    dismiss: DismissRecurringCharge;
    /** Picked from somewhere else (a transaction's mark): drawn on a fill. */
    highlighted?: boolean;
    /** Says which tab it sits in: where all of them are listed. */
    showKind?: boolean;
    /** Opens the charge; without it, the row is not interactive. */
    onOpen?: (charge: ForecastRecurringCharge) => void;
    /** New to the user when the panel opened: a dot before its name. */
    isNew?: boolean;
}

/** "What is it?": the pills that classify a charge nobody classified yet. */
function ClassifyCharge({
    charge,
    busy,
    run,
    dismiss,
}: {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
    dismiss: DismissRecurringCharge;
}) {
    const pillClassName =
        'relative h-9 rounded-full px-3.5 text-[13px] font-normal after:absolute after:-inset-1.5 md:h-7 md:px-3 md:after:inset-0';

    const kinds = [
        { kind: 'subscription', label: __('Subscription (charge)') },
        { kind: 'fixed', label: __('Fixed (charge)') },
    ] as const;

    return (
        <div
            className="flex flex-wrap items-center gap-2 px-6 pb-3 text-[13px]"
            role="group"
            aria-label={__('What is :name?', { name: charge.name })}
            data-test="recurring-classify"
        >
            <span className="text-muted-foreground">{__('What is it?')}</span>
            {kinds.map(({ kind, label }) => (
                <Button
                    key={kind}
                    variant="outline"
                    size="sm"
                    // 36px drawn, 46px to a fingertip on the phone (the inset counts from inside the border).
                    className={pillClassName}
                    disabled={busy}
                    onClick={() => run(moveKind(), { key: charge.key, kind })}
                    data-test={`recurring-classify-${kind}`}
                >
                    {label}
                </Button>
            ))}
            <Button
                variant="ghost"
                size="sm"
                className={cn(pillClassName, 'text-muted-foreground')}
                disabled={busy}
                onClick={() => dismiss(charge)}
                data-test="recurring-classify-not-recurring"
            >
                {__('Not recurring')}
            </Button>
        </div>
    );
}

/** The charge's name and details, and its amount at the far right. */
function ChargeSummary({
    charge,
    details,
    showKind,
    isNew,
}: {
    charge: ForecastRecurringCharge;
    details: string;
    showKind: boolean;
    isNew: boolean;
}) {
    return (
        <>
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex min-w-0 items-center gap-2">
                    {isNew && (
                        <span
                            role="img"
                            aria-label={__('New')}
                            title={__('New')}
                            className="size-2 shrink-0 rounded-full bg-foreground"
                            data-test="recurring-charge-new"
                        />
                    )}
                    <span className="truncate text-[15px] font-medium">
                        {charge.name}
                    </span>
                </span>
                <span className="truncate text-xs text-muted-foreground">
                    <ChargeKind charge={charge} withLabel={showKind} />
                    {details}
                </span>
            </span>
            <AmountDisplay
                amountInCents={-charge.amount}
                currencyCode={charge.currencyCode}
                className="shrink-0 text-[15px] font-medium tabular-nums"
            />
        </>
    );
}

/**
 * A charge: its name, a line of details and its amount, as one control that
 * opens it; "What is it?" under it while it is unclassified, a sibling of
 * that control rather than inside it.
 */
export function RecurringChargeRow({
    charge,
    details,
    busy,
    run,
    dismiss,
    highlighted = false,
    showKind = false,
    onOpen,
    isNew = false,
    className,
    ...props
}: RecurringChargeRowProps) {
    const lineClassName =
        'flex min-h-11 w-full min-w-0 items-center gap-3 px-6 py-3 text-left';
    const summary = (
        <ChargeSummary
            charge={charge}
            details={details}
            showKind={showKind}
            isNew={isNew}
        />
    );

    return (
        <li
            {...props}
            data-highlighted={highlighted || undefined}
            className={cn(
                'flex flex-col',
                highlighted && 'bg-muted',
                className,
            )}
            data-test="recurring-charge"
        >
            {onOpen ? (
                <button
                    type="button"
                    onClick={() => onOpen(charge)}
                    className={cn(
                        lineClassName,
                        'cursor-pointer outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
                    )}
                    data-test="recurring-charge-open"
                >
                    {summary}
                </button>
            ) : (
                <div className={lineClassName}>{summary}</div>
            )}
            {charge.kind === null && (
                <ClassifyCharge
                    charge={charge}
                    busy={busy}
                    run={run}
                    dismiss={dismiss}
                />
            )}
        </li>
    );
}

/**
 * No charge repeats: what either list shows instead of its rows. With
 * `allDismissed`, every one it found was dismissed, and they are listed below.
 */
export function RecurringChargesEmpty({
    allDismissed = false,
}: {
    allDismissed?: boolean;
}) {
    return (
        <EmptyState size="inline">
            <EmptyStateTitle>
                {allDismissed
                    ? __('No recurring charges left')
                    : __('Nothing repeats yet')}
            </EmptyStateTitle>
            <EmptyStateDescription>
                {allDismissed
                    ? __('The ones you dismissed are listed below.')
                    : __(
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
