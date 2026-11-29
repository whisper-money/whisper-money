import {
    chargeDetails,
    RecurringChargeRow,
    RecurringChargesEmpty,
    RecurringChargesSkeleton,
    type RunRecurringAction,
    useLastCharges,
} from '@/components/forecast/recurring-charge-row';
import { AmountDisplay } from '@/components/ui/amount-display';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerHeader,
    DrawerTitle,
} from '@/components/ui/drawer';
import {
    Sheet,
    SheetContent,
    SheetDescription,
    SheetHeader,
    SheetTitle,
} from '@/components/ui/sheet';
import {
    StatTile,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import {
    chargesOfTab,
    nextChargeLabel,
    type RecurringChargeTab,
} from '@/lib/recurring-charges';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';

/**
 * Keep, drop, undo and moving a charge to the other tab from the panel: the request redirects back to the
 * Transactions page, which answers with the charges alone, so the panel and
 * the header's count move together while the rows stay as they are.
 */
function useRecurringChargeActions(): {
    run: RunRecurringAction;
    busy: boolean;
} {
    const [busy, setBusy] = useState(false);

    const run: RunRecurringAction = (route, data = {}) =>
        router.visit(route.url, {
            method: route.method,
            data,
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
            onError: (errors) => {
                toast.error(
                    Object.values(errors)[0] ??
                        __('The change could not be saved.'),
                );
            },
        });

    return { run, busy };
}

/** What the charges cost a month and a year, one figure per currency. */
function Totals({ totals }: { totals: ForecastRecurringCharges['totals'] }) {
    const tiles = [
        { label: __('Per month'), field: 'monthly', test: 'monthly' },
        { label: __('Per year'), field: 'yearly', test: 'yearly' },
    ] as const;

    return (
        <div className="grid grid-cols-2 gap-3">
            {tiles.map((tile) => (
                <StatTile
                    key={tile.field}
                    variant="muted"
                    data-test={`recurring-total-${tile.test}`}
                >
                    <StatTileLabel>{tile.label}</StatTileLabel>
                    <StatTileValue className="flex flex-wrap gap-x-2">
                        {totals.map((total) => (
                            <AmountDisplay
                                key={total.currencyCode}
                                amountInCents={total[tile.field]}
                                currencyCode={total.currencyCode}
                            />
                        ))}
                    </StatTileValue>
                </StatTile>
            ))}
        </div>
    );
}

function ChargeTabs({
    charges,
    tab,
    onTabChange,
}: {
    charges: ForecastRecurringCharge[];
    tab: RecurringChargeTab;
    onTabChange: (tab: RecurringChargeTab) => void;
}) {
    const tabs: { value: RecurringChargeTab; label: string }[] = [
        { value: 'all', label: __('All (charges)') },
        { value: 'subscription', label: __('Subscriptions') },
        { value: 'fixed', label: __('Fixed (charges)') },
    ];

    return (
        <ToggleGroup
            type="single"
            variant="outline"
            value={tab}
            onValueChange={(next) =>
                next && onTabChange(next as RecurringChargeTab)
            }
            className="w-full"
            aria-label={__('Charges to show')}
        >
            {tabs.map(({ value, label }) => (
                <ToggleGroupItem
                    key={value}
                    value={value}
                    className="flex-1 cursor-pointer px-2 text-xs whitespace-nowrap aria-checked:bg-primary/10 sm:text-sm"
                    data-test={`recurring-tab-${value}`}
                >
                    {__(':label · :count', {
                        label,
                        count: chargesOfTab(charges, value).length,
                    })}
                </ToggleGroupItem>
            ))}
        </ToggleGroup>
    );
}

function PanelBody({
    recurringCharges,
    highlightedKey,
    hasForecast,
}: {
    recurringCharges: ForecastRecurringCharges | undefined;
    highlightedKey: string | null;
    hasForecast: boolean;
}) {
    const data = useLastCharges(recurringCharges);
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const { run, busy } = useRecurringChargeActions();
    const [tab, setTab] = useState<RecurringChargeTab>('all');
    const highlightedRow = useRef<HTMLLIElement>(null);
    const hasData = data !== undefined;

    // A charge picked from a transaction's mark shows wherever the list was.
    useEffect(() => {
        if (highlightedKey !== null) {
            setTab('all');
        }
    }, [highlightedKey]);

    // Once, when it is picked (or its data comes): not again on every tab.
    useEffect(() => {
        highlightedRow.current?.scrollIntoView?.({ block: 'center' });
    }, [highlightedKey, hasData]);

    if (data === undefined) {
        return <RecurringChargesSkeleton className="px-6" />;
    }

    if (data.charges.length === 0) {
        return (
            <div className="px-6 py-4">
                <RecurringChargesEmpty />
            </div>
        );
    }

    return (
        <div className="flex min-h-0 flex-1 flex-col gap-4">
            <div className="flex flex-col gap-4 px-6">
                <Totals totals={data.totals} />
                <ChargeTabs
                    charges={data.charges}
                    tab={tab}
                    onTabChange={setTab}
                />
            </div>
            {/* The room of about two more rows under the last, so it can scroll clear of the bottom edge. */}
            <ul
                className="min-h-0 flex-1 divide-y overflow-y-auto border-t pb-[calc(env(safe-area-inset-bottom)+12rem)] md:pb-32"
                data-test="recurring-charges-list"
            >
                {chargesOfTab(data.charges, tab).map((charge) => {
                    const highlighted = charge.key === highlightedKey;

                    return (
                        <RecurringChargeRow
                            key={charge.key}
                            ref={highlighted ? highlightedRow : undefined}
                            charge={charge}
                            details={chargeDetails(
                                charge,
                                nextChargeLabel(charge, locale),
                                formatAmount,
                            )}
                            busy={busy}
                            run={run}
                            highlighted={highlighted}
                            movable
                            showKind={tab === 'all'}
                            hasForecast={hasForecast}
                            className="px-6"
                        />
                    );
                })}
            </ul>
        </div>
    );
}

interface RecurringChargesPanelProps {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** Deferred: undefined until it comes. */
    recurringCharges: ForecastRecurringCharges | undefined;
    /** The charge a transaction's mark opened the panel on. */
    highlightedKey: string | null;
    /**
     * Whether the user has the forecast: only then does dropping a charge
     * change anything they can see beyond this list, so only then do the
     * description and a dropped charge's line mention it.
     */
    hasForecast: boolean;
}

/**
 * "Recurring charges" on the Transactions page: what repeats in the user's
 * accounts, what it costs a month and a year, and keep / drop / undo for
 * each, as the Forecast page's card offers. A side sheet on desktop, a
 * bottom drawer on the phone.
 */
export function RecurringChargesPanel({
    open,
    onOpenChange,
    recurringCharges,
    highlightedKey,
    hasForecast,
}: RecurringChargesPanelProps) {
    const isMobile = useIsMobile();
    const title = __('Recurring charges');
    const description = hasForecast
        ? __(
              'The charges that repeat in your accounts. Mark the ones you are dropping and the forecast stops counting them from next month.',
          )
        : __(
              'The charges that repeat in your accounts. Keep the ones you still pay and mark the ones you are dropping.',
          );
    const body = (
        <PanelBody
            recurringCharges={recurringCharges}
            highlightedKey={highlightedKey}
            hasForecast={hasForecast}
        />
    );

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent
                    className="flex h-[90dvh] flex-col gap-0 data-[vaul-drawer-direction=bottom]:max-h-[90dvh]"
                    data-test="recurring-charges-panel"
                >
                    <DrawerHeader className="px-6 text-left">
                        <DrawerTitle className="text-xl">{title}</DrawerTitle>
                        <DrawerDescription className="text-pretty">
                            {description}
                        </DrawerDescription>
                    </DrawerHeader>
                    {body}
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent
                side="right"
                className="flex w-full flex-col gap-0 sm:max-w-[560px]"
                data-test="recurring-charges-panel"
            >
                <SheetHeader className="gap-1 px-6 pt-6 pb-4">
                    <SheetTitle className="text-xl">{title}</SheetTitle>
                    <SheetDescription>{description}</SheetDescription>
                </SheetHeader>
                {body}
            </SheetContent>
        </Sheet>
    );
}
