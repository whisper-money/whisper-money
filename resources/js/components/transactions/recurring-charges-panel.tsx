import { update as moveKind } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKindController';
import {
    store as linkConcept,
    destroy as unlinkConcept,
} from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkController';
import { store as rejectConcept } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringRejectionController';
import {
    RecurringChargeBack,
    RecurringChargeDetail,
    RecurringChargeHeading,
} from '@/components/transactions/recurring-charge-detail';
import {
    chargeDetails,
    type DismissRecurringCharge,
    frequencyLabel,
    keepOpenOnToast,
    RecurringChargeRow,
    RecurringChargesEmpty,
    RecurringChargesSkeleton,
    type RunRecurringAction,
    type UnlinkRecurringConcept,
    useLastCharges,
} from '@/components/transactions/recurring-charge-row';
import { RecurringChargeSuggestionCard } from '@/components/transactions/recurring-charge-suggestion';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import {
    Collapsible,
    CollapsibleContent,
    CollapsibleTrigger,
} from '@/components/ui/collapsible';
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
import { useBackCloses } from '@/hooks/use-back-closes';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { fetchRecurringChargeHistory } from '@/hooks/use-recurring-charge-history';
import {
    chargesOfTab,
    nextChargeLabel,
    type RecurringChargeTab,
} from '@/lib/recurring-charges';
import { cn } from '@/lib/utils';
import {
    type ForecastDismissedRecurringCharge,
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
    type RecurringChargeSuggestion,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { ChevronDown, ChevronRight, Undo2 } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { toast } from 'sonner';

type AnswerSuggestion = (
    suggestion: RecurringChargeSuggestion,
    viewCharge: (key: string) => void,
) => void;

/**
 * Says what was done, with a way back and, with `view`, one to the charge. The
 * open panel leaves the page without pointer events: the toast takes them back,
 * so its buttons can be clicked.
 */
function toastWithUndo(
    message: string,
    undo: (() => void) | null,
    view?: () => void,
) {
    toast.success(message, {
        closeButton: true,
        duration: 10000,
        className: 'pointer-events-auto',
        action:
            undo === null ? undefined : { label: __('Undo'), onClick: undo },
        cancel:
            view === undefined
                ? undefined
                : { label: __('View charge'), onClick: view },
    });
}

interface RecurringChargeActions {
    run: RunRecurringAction;
    dismiss: DismissRecurringCharge;
    unlink: UnlinkRecurringConcept;
    accept: AnswerSuggestion;
    reject: AnswerSuggestion;
    busy: boolean;
}

/**
 * Classifying a charge from the panel: the request redirects back to the
 * Transactions page, which answers with the charges alone, so the panel and
 * the header's count move together while the rows stay as they are.
 * Dismissing one as not recurring says so in a toast that can undo it,
 * putting back the kind it had, and so do taking a concept out of it and
 * answering whether a new concept is the same charge.
 */
function useRecurringChargeActions(): RecurringChargeActions {
    const [busy, setBusy] = useState(false);

    const run: RunRecurringAction = (route, data = {}, onSuccess, onError) =>
        router.visit(route.url, {
            method: route.method,
            data,
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
            onSuccess,
            onError: (errors) => {
                (onError ?? toast.error)(
                    Object.values(errors)[0] ??
                        __('The change could not be saved.'),
                );
            },
        });

    const dismiss: DismissRecurringCharge = (charge) =>
        run(moveKind(), { key: charge.key, kind: 'not_recurring' }, () =>
            toastWithUndo(
                __(':name is no longer listed as a recurring charge.', {
                    name: charge.name,
                }),
                () => run(moveKind(), { key: charge.key, kind: charge.kind }),
            ),
        );

    const unlink: UnlinkRecurringConcept = (charge, link, transactionId) =>
        run(unlinkConcept(link.id), {}, () =>
            toastWithUndo(
                __('“:name” is no longer part of this recurring charge.', {
                    name: link.name,
                }),
                transactionId === null
                    ? null
                    : () =>
                          run(linkConcept(), {
                              key: charge.key,
                              transaction_id: transactionId,
                          }),
            ),
        );

    /** The charge's history is what names the link that accepting made. */
    const undoAccept = async (suggestion: RecurringChargeSuggestion) => {
        const { chargeKey, transactionId, conceptName } = suggestion;
        // Another answer sent meanwhile would be cut short by the unlinking.
        setBusy(true);
        const linkId = await fetchRecurringChargeHistory(chargeKey)
            .then(
                ({ transactions }) =>
                    transactions.find(({ id }) => id === transactionId)?.linkId,
            )
            .catch(() => null);

        if (linkId) {
            unlink(
                { key: chargeKey },
                { id: linkId, name: conceptName },
                transactionId,
            );
        } else {
            setBusy(false);
            toast.error(__('The change could not be saved.'));
        }
    };

    const answerOf = (suggestion: RecurringChargeSuggestion) => ({
        key: suggestion.chargeKey,
        transaction_id: suggestion.transactionId,
    });

    const accept: AnswerSuggestion = (suggestion, viewCharge) =>
        run(linkConcept(), answerOf(suggestion), () =>
            toastWithUndo(
                __('“:name” is now part of “:charge”.', {
                    name: suggestion.conceptName,
                    charge: suggestion.chargeName,
                }),
                () => void undoAccept(suggestion),
                () => viewCharge(suggestion.chargeKey),
            ),
        );

    // Linking them replaces the rejection, so a wrong "Not the same" has a way back.
    const reject: AnswerSuggestion = (suggestion, viewCharge) =>
        run(rejectConcept(), answerOf(suggestion), () =>
            toastWithUndo(
                __(
                    '“:name” is not part of “:charge”. We won’t ask you about these two again.',
                    {
                        name: suggestion.conceptName,
                        charge: suggestion.chargeName,
                    },
                ),
                () => accept(suggestion, viewCharge),
            ),
        );

    return { run, dismiss, unlink, accept, reject, busy };
}

/**
 * The charges the user dismissed as not recurring, collapsed at the bottom
 * of the list, each with "Restore" to bring it back unclassified. Nothing
 * while there are none.
 */
function DismissedCharges({
    dismissed,
    busy,
    run,
}: {
    dismissed: ForecastDismissedRecurringCharge[];
    busy: boolean;
    run: RunRecurringAction;
}) {
    const [open, setOpen] = useState(false);

    if (dismissed.length === 0) {
        return null;
    }

    return (
        <Collapsible
            open={open}
            onOpenChange={setOpen}
            className="flex flex-col border-t"
            data-test="recurring-dismissed"
        >
            <CollapsibleTrigger className="flex min-h-11 cursor-pointer items-center gap-2 px-6 py-3 text-left text-sm font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset">
                {open ? (
                    <ChevronDown className="size-4" aria-hidden />
                ) : (
                    <ChevronRight className="size-4" aria-hidden />
                )}
                {__('Dismissed (:count)', { count: dismissed.length })}
            </CollapsibleTrigger>
            <CollapsibleContent>
                <ul className="divide-y">
                    {dismissed.map((charge) => (
                        <li
                            key={charge.key}
                            className="flex items-center gap-3 px-6 py-3"
                            data-test="recurring-dismissed-charge"
                        >
                            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                                <span className="truncate text-[15px] font-medium text-muted-foreground">
                                    {charge.name}
                                </span>
                                <span className="truncate text-xs text-muted-foreground">
                                    {[
                                        frequencyLabel(charge.frequency),
                                        charge.accountName,
                                    ]
                                        .filter(Boolean)
                                        .join(' · ')}
                                </span>
                            </span>
                            <AmountDisplay
                                amountInCents={-charge.amount}
                                currencyCode={charge.currencyCode}
                                className="shrink-0 text-sm text-muted-foreground tabular-nums"
                            />
                            <Button
                                variant="outline"
                                size="sm"
                                className="h-11 shrink-0 md:h-8"
                                disabled={busy}
                                onClick={() =>
                                    run(moveKind(), {
                                        key: charge.key,
                                        kind: null,
                                    })
                                }
                                data-test="recurring-dismissed-restore"
                            >
                                <Undo2 aria-hidden />
                                {__('Restore')}
                            </Button>
                        </li>
                    ))}
                </ul>
            </CollapsibleContent>
        </Collapsible>
    );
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
    newKeys,
    onOpenCharge,
    hidden,
    actions: { run, dismiss, accept, reject, busy },
}: {
    recurringCharges: ForecastRecurringCharges | undefined;
    highlightedKey: string | null;
    newKeys?: ReadonlySet<string> | null;
    onOpenCharge: (key: string) => void;
    /** A charge is open in its place. */
    hidden: boolean;
    actions: RecurringChargeActions;
}) {
    const data = useLastCharges(recurringCharges);
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const [tab, setTab] = useState<RecurringChargeTab>('all');
    const highlightedRow = useRef<HTMLLIElement>(null);
    const list = useRef<HTMLDivElement>(null);
    const scrollTop = useRef(0);
    const opener = useRef<HTMLElement | null>(null);
    const isHidden = useRef(hidden);
    const suggestionCard = useRef<HTMLElement>(null);
    const answering = useRef(false);
    const hasData = data !== undefined;

    const openCharge = (key: string) => {
        // From a toast, over another charge: the list stays as that one left it.
        if (!isHidden.current) {
            scrollTop.current = list.current?.scrollTop ?? 0;
            opener.current =
                document.activeElement instanceof HTMLElement
                    ? document.activeElement
                    : null;
        }
        onOpenCharge(key);
    };

    const answer = (
        send: AnswerSuggestion,
        suggestion: RecurringChargeSuggestion,
    ) => {
        answering.current = true;
        send(suggestion, openCharge);
    };

    // The button pressed is gone, or was disabled: the focus goes to the next
    // question (or the same one, if it was refused), then to the list.
    useEffect(() => {
        if (busy || !answering.current) {
            return;
        }

        answering.current = false;
        (suggestionCard.current ?? list.current)?.focus();
    }, [busy]);

    // Back from a charge: the list where it was (hiding it loses its
    // scroll), with focus on the row that opened it.
    useLayoutEffect(() => {
        isHidden.current = hidden;

        if (hidden) {
            return;
        }

        if (list.current) {
            list.current.scrollTop = scrollTop.current;
        }

        opener.current?.focus();
        opener.current = null;
    }, [hidden]);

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

    const dismissed = (
        <DismissedCharges dismissed={data.dismissed} busy={busy} run={run} />
    );
    const [suggestion] = data.suggestions;
    const question = suggestion !== undefined && (
        <RecurringChargeSuggestionCard
            ref={suggestionCard}
            suggestion={suggestion}
            remaining={data.suggestions.length - 1}
            busy={busy}
            onAccept={() => answer(accept, suggestion)}
            onReject={() => answer(reject, suggestion)}
        />
    );

    if (data.charges.length === 0) {
        return (
            <div
                ref={list}
                tabIndex={-1}
                className="flex min-h-0 flex-1 flex-col overflow-y-auto outline-none"
            >
                <div className="flex flex-col gap-4 px-6 py-4">
                    {question}
                    <RecurringChargesEmpty
                        allDismissed={data.dismissed.length > 0}
                    />
                </div>
                {dismissed}
            </div>
        );
    }

    // All of it scrolls, with the tabs kept in sight: a question over a list
    // that scrolled alone would leave it no room on a phone.
    return (
        <div
            ref={list}
            tabIndex={-1}
            // What the focus moves to stops under the tabs, not behind them.
            className="min-h-0 flex-1 scroll-pt-20 overflow-y-auto outline-none"
        >
            <div className="flex flex-col gap-4 px-6">
                <Totals totals={data.totals} />
                {question}
            </div>
            <div className="sticky top-0 z-10 border-b bg-background px-6 py-4">
                <ChargeTabs
                    charges={data.charges}
                    tab={tab}
                    onTabChange={setTab}
                />
            </div>
            {/* The room of about two more rows under the last, so it can scroll clear of the bottom edge. */}
            <div
                className="pb-[calc(env(safe-area-inset-bottom)+12rem)] md:pb-32"
                data-test="recurring-charges-list"
            >
                <ul className="divide-y">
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
                                dismiss={dismiss}
                                highlighted={highlighted}
                                showKind={tab === 'all'}
                                onOpen={({ key }) => openCharge(key)}
                                isNew={newKeys?.has(charge.key) ?? charge.isNew}
                            />
                        );
                    })}
                </ul>
                {dismissed}
            </div>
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
     * The charges new when it opened, which keep their dot while it stays
     * open; without it, each charge's own `isNew` decides.
     */
    newKeys?: ReadonlySet<string> | null;
}

/**
 * The charge open in the panel, by key: read from the charges as they are
 * now, so moving it to another kind shows at once. Closing the panel goes back
 * to the list, and so does a charge that leaves it: dismissed as not recurring,
 * or no longer one without a concept that was unlinked.
 */
function useOpenedCharge(
    open: boolean,
    recurringCharges: ForecastRecurringCharges | undefined,
): {
    charge: ForecastRecurringCharge | null;
    openCharge: (key: string) => void;
    back: () => void;
} {
    const latest = useLastCharges(recurringCharges);
    const [openedKey, setOpenedKey] = useState<string | null>(null);
    const charge =
        latest?.charges.find((charge) => charge.key === openedKey) ?? null;
    const gone = openedKey !== null && charge === null;

    // Forgotten once it is gone, so bringing it back doesn't open it again.
    useEffect(() => {
        if (!open || gone) {
            setOpenedKey(null);
        }
    }, [open, gone]);

    return {
        charge,
        openCharge: setOpenedKey,
        back: () => setOpenedKey(null),
    };
}

/** One opened charge, with the actions that move it to another kind. */
function ChargeDetailBody({
    charge,
    actions: { run, dismiss, unlink, busy },
}: {
    charge: ForecastRecurringCharge;
    actions: RecurringChargeActions;
}) {
    return (
        <RecurringChargeDetail
            charge={charge}
            busy={busy}
            run={run}
            dismiss={dismiss}
            unlink={unlink}
        />
    );
}

/**
 * "Recurring charges" on the Transactions page: what repeats in the user's
 * accounts and what it costs a month and a year, each charge a row that
 * opens it in place, with "What is it?" on the ones nobody classified yet.
 * A side sheet on desktop, a bottom drawer on the phone.
 */
export function RecurringChargesPanel({
    open,
    onOpenChange,
    recurringCharges,
    highlightedKey,
    newKeys,
}: RecurringChargesPanelProps) {
    const isMobile = useIsMobile();
    // One for the list and the detail: what is sent from either disables both.
    const actions = useRecurringChargeActions();
    const { charge, openCharge, back } = useOpenedCharge(
        open,
        recurringCharges,
    );
    // Back closes the opened charge first, then the panel (its own Drawer or
    // Sheet does that).
    useBackCloses(open && charge !== null, back);
    const title = __('Recurring charges');
    const description = __(
        'The charges that repeat in your accounts. Open one to see what it has cost you month by month.',
    );
    const body = (
        <>
            {/* Kept mounted under an open charge, so its tab and scroll stay. */}
            <div
                className={cn(
                    'flex min-h-0 flex-1 flex-col',
                    charge !== null && 'hidden',
                )}
            >
                <PanelBody
                    recurringCharges={recurringCharges}
                    highlightedKey={highlightedKey}
                    newKeys={newKeys}
                    onOpenCharge={(key) => {
                        // From a toast that outlived the panel, it opens it again.
                        onOpenChange(true);
                        openCharge(key);
                    }}
                    hidden={charge !== null}
                    actions={actions}
                />
            </div>
            {charge !== null && (
                <ChargeDetailBody
                    key={charge.key}
                    charge={charge}
                    actions={actions}
                />
            )}
        </>
    );

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent
                    className="flex h-[90dvh] flex-col gap-0 data-[vaul-drawer-direction=bottom]:max-h-[90dvh]"
                    data-test="recurring-charges-panel"
                    onInteractOutside={keepOpenOnToast}
                >
                    {charge === null ? (
                        <DrawerHeader className="px-6 text-left">
                            <DrawerTitle className="text-xl">
                                {title}
                            </DrawerTitle>
                            <DrawerDescription className="text-pretty">
                                {description}
                            </DrawerDescription>
                        </DrawerHeader>
                    ) : (
                        <DrawerHeader className="gap-1 px-6 pt-1 pb-4 text-left group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                            <RecurringChargeBack onBack={back} />
                            <RecurringChargeHeading
                                charge={charge}
                                title={(name) => (
                                    <DrawerTitle className="text-[19px] leading-snug font-semibold">
                                        {name}
                                    </DrawerTitle>
                                )}
                            />
                            <DrawerDescription className="sr-only">
                                {description}
                            </DrawerDescription>
                        </DrawerHeader>
                    )}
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
                // On the sheet itself: the first button may answer a question.
                onOpenAutoFocus={(event) => {
                    event.preventDefault();
                    (event.currentTarget as HTMLElement).focus();
                }}
                data-test="recurring-charges-panel"
                onInteractOutside={keepOpenOnToast}
            >
                {charge === null ? (
                    <SheetHeader className="gap-1 px-6 pt-6 pb-4">
                        <SheetTitle className="text-xl">{title}</SheetTitle>
                        <SheetDescription>{description}</SheetDescription>
                    </SheetHeader>
                ) : (
                    <SheetHeader className="gap-1 px-6 pt-3 pb-4">
                        <RecurringChargeBack onBack={back} />
                        <RecurringChargeHeading
                            charge={charge}
                            title={(name) => (
                                <SheetTitle className="text-xl leading-snug">
                                    {name}
                                </SheetTitle>
                            )}
                        />
                        <SheetDescription className="sr-only">
                            {description}
                        </SheetDescription>
                    </SheetHeader>
                )}
                {body}
            </SheetContent>
        </Sheet>
    );
}
