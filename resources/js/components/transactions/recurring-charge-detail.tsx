import { update as moveKind } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKindController';
import { RecurringChargeChart } from '@/components/transactions/recurring-charge-chart';
import { RecurringChargeLinkPicker } from '@/components/transactions/recurring-charge-link-picker';
import {
    ClassifiedByAi,
    type DismissRecurringCharge,
    frequencyLabel,
    kindLabels,
    type RunRecurringAction,
    type UnlinkRecurringConcept,
} from '@/components/transactions/recurring-charge-row';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import {
    EmptyState,
    EmptyStateContent,
    EmptyStateDescription,
} from '@/components/ui/empty-state';
import { Skeleton } from '@/components/ui/skeleton';
import {
    StatTile,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { useLocale } from '@/hooks/use-locale';
import { useRecurringChargeHistory } from '@/hooks/use-recurring-charge-history';
import { nextChargeLabel } from '@/lib/recurring-charges';
import { cn } from '@/lib/utils';
import {
    type ForecastRecurringCharge,
    type RecurringChargeConcept,
    type RecurringChargeHistory,
    type RecurringChargeTransaction,
} from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { ChevronLeft, CircleOff, Link2, Plus } from 'lucide-react';
import {
    type ReactNode,
    type RefObject,
    useEffect,
    useRef,
    useState,
} from 'react';

type Kind = NonNullable<ForecastRecurringCharge['kind']>;

const kinds: Kind[] = ['subscription', 'fixed'];

/** "← Recurring charges": back to the list, where it was. */
export function RecurringChargeBack({ onBack }: { onBack: () => void }) {
    const button = useRef<HTMLButtonElement>(null);

    // The row that opened the charge is hidden: keyboard focus lands here.
    useEffect(() => {
        button.current?.focus();
    }, []);

    return (
        <Button
            ref={button}
            variant="ghost"
            size="sm"
            onClick={onBack}
            className="-ml-2 h-11 gap-1 self-start px-2 text-sm font-normal text-muted-foreground hover:text-foreground md:h-9"
            data-test="recurring-charge-back"
        >
            <ChevronLeft className="size-4" aria-hidden />
            {__('Recurring charges')}
        </Button>
    );
}

/** Which kind the charge is, with the AI's mark when the AI said so. */
function KindBadge({ charge }: { charge: ForecastRecurringCharge }) {
    const { icon: Icon, label } = kindLabels[charge.kind ?? 'unclassified'];

    return (
        <Badge
            variant="secondary"
            className="gap-1"
            data-test={`recurring-detail-kind-${charge.kind ?? 'unclassified'}`}
        >
            {charge.kindSource === 'ai' && charge.kind !== null ? (
                <ClassifiedByAi className="mr-0" />
            ) : (
                <Icon aria-hidden />
            )}
            {label()}
        </Badge>
    );
}

/** "Monthly · Checking · next on 24 Dec". */
function chargeMeta(charge: ForecastRecurringCharge, locale: string): string {
    return [
        frequencyLabel(charge.frequency),
        charge.accountName,
        nextChargeLabel(charge, locale),
    ]
        .filter(Boolean)
        .join(' · ');
}

/** The charge's name, its kind and when it comes next. */
export function RecurringChargeHeading({
    charge,
    title,
}: {
    charge: ForecastRecurringCharge;
    /** The sheet's or drawer's title element, around the name. */
    title: (name: string) => ReactNode;
}) {
    const locale = useLocale();

    return (
        <div className="flex flex-col gap-1.5">
            {title(charge.name)}
            <div className="flex flex-wrap items-center gap-1.5 text-[13px] text-muted-foreground">
                <KindBadge charge={charge} />
                <span>{chargeMeta(charge, locale)}</span>
            </div>
        </div>
    );
}

/** "Its description changed": what was linked by itself, with a way back. */
function ChangedConcept({
    changed,
    busy,
    onUndo,
}: {
    changed: NonNullable<ForecastRecurringCharge['changedConcept']>;
    busy: boolean;
    onUndo: () => void;
}) {
    const locale = useLocale();

    return (
        <Card
            size="sm"
            className="flex-row items-center gap-2.5 py-3 pr-2 pl-3.5"
            data-test="recurring-detail-changed-concept"
        >
            <Link2 className="size-[18px] shrink-0" aria-hidden />
            <div className="flex min-w-0 flex-1 flex-col">
                <span className="text-sm font-semibold">
                    {__('Its description changed')}
                </span>
                <span className="text-[13px] text-pretty wrap-anywhere text-muted-foreground">
                    {__(
                        'Since :date it arrives as “:name”. We linked it for you.',
                        {
                            date: formatDate(changed.since, 'd MMM', locale),
                            name: changed.name,
                        },
                    )}
                </span>
            </div>
            <Button
                variant="link"
                size="sm"
                className="h-11 px-2 underline md:h-8"
                disabled={busy}
                onClick={onUndo}
                data-test="recurring-detail-changed-concept-undo"
            >
                {__('Undo')}
            </Button>
        </Card>
    );
}

interface KindControlsProps {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
    dismiss: DismissRecurringCharge;
}

/** "Not recurring": quieter than the kinds, so it does not compete with them. */
function NotRecurringButton({
    charge,
    busy,
    dismiss,
    size,
    className,
}: Omit<KindControlsProps, 'run'> & {
    size?: 'sm' | 'default';
    className?: string;
}) {
    return (
        <Button
            variant="outline"
            size={size}
            className={cn('text-muted-foreground', className)}
            disabled={busy}
            onClick={() => dismiss(charge)}
            data-test="recurring-detail-not-recurring"
        >
            <CircleOff aria-hidden />
            {__('Not recurring')}
        </Button>
    );
}

/**
 * Unclassified: "What kind of charge is it?", two big buttons and a quieter
 * "Not recurring".
 */
function AskKind({ charge, busy, run, dismiss }: KindControlsProps) {
    return (
        <div
            className="flex flex-col gap-3 rounded-xl border bg-muted/40 p-4"
            data-test="recurring-detail-ask-kind"
        >
            <div className="flex flex-col gap-0.5">
                <span className="text-[15px] font-semibold">
                    {__('What kind of charge is it?')}
                </span>
                <span className="text-[13px] text-pretty text-muted-foreground">
                    {__(
                        'So you know how much goes to subscriptions and how much to fixed costs.',
                    )}
                </span>
            </div>
            <div className="grid grid-cols-2 gap-2.5">
                {kinds.map((kind) => {
                    const { icon: Icon, label } = kindLabels[kind];

                    return (
                        <Button
                            key={kind}
                            size="lg"
                            className="h-12 text-[15px]"
                            disabled={busy}
                            onClick={() =>
                                run(moveKind(), { key: charge.key, kind })
                            }
                            data-test={`recurring-detail-classify-${kind}`}
                        >
                            <Icon className="size-[18px]" aria-hidden />
                            {label()}
                        </Button>
                    );
                })}
            </div>
            <NotRecurringButton
                charge={charge}
                busy={busy}
                dismiss={dismiss}
                className="h-11 md:h-9"
            />
        </div>
    );
}

/**
 * Classified: "Charge type [Subscription | Fixed]", to move it over, and
 * "Not recurring" under it.
 */
function SwitchKind({ charge, busy, run, dismiss }: KindControlsProps) {
    return (
        <div className="flex flex-col gap-3">
            <div className="flex items-center justify-between gap-3">
                <span className="text-[13px] text-muted-foreground">
                    {__('Charge type')}
                </span>
                <ToggleGroup
                    type="single"
                    variant="outline"
                    size="sm"
                    value={charge.kind ?? ''}
                    disabled={busy}
                    onValueChange={(next) => {
                        if (next && next !== charge.kind) {
                            run(moveKind(), { key: charge.key, kind: next });
                        }
                    }}
                    aria-label={__('Charge type')}
                    data-test="recurring-detail-switch-kind"
                >
                    {kinds.map((kind) => (
                        <ToggleGroupItem
                            key={kind}
                            value={kind}
                            className="h-11 cursor-pointer px-3.5 text-[13px] aria-checked:bg-muted aria-checked:font-medium md:h-8"
                            data-test={`recurring-detail-kind-option-${kind}`}
                        >
                            {kindLabels[kind].label()}
                        </ToggleGroupItem>
                    ))}
                </ToggleGroup>
            </div>
            <NotRecurringButton
                charge={charge}
                busy={busy}
                dismiss={dismiss}
                size="sm"
                className="h-11 self-end md:h-8"
            />
        </div>
    );
}

function Stats({
    history,
    currencyCode,
}: {
    history: RecurringChargeHistory;
    currencyCode: string;
}) {
    const tiles = [
        {
            label: __('Last charge'),
            amount: history.lastCharge,
            test: 'last',
            // The phone keeps the average and the total, as the design does.
            className: 'hidden md:flex',
        },
        {
            label: __('Monthly average'),
            amount: history.average,
            test: 'average',
            className: '',
        },
        {
            label: __('Last 12 months'),
            amount: history.total,
            test: 'total',
            className: '',
        },
    ];

    return (
        <div className="grid grid-cols-2 gap-3 md:grid-cols-3">
            {tiles.map((tile) => (
                <StatTile
                    key={tile.test}
                    variant="muted"
                    size="sm"
                    className={tile.className}
                    data-test={`recurring-detail-${tile.test}`}
                >
                    <StatTileLabel>{tile.label}</StatTileLabel>
                    <StatTileValue className="tabular-nums">
                        {tile.amount === null ? (
                            '—'
                        ) : (
                            <AmountDisplay
                                amountInCents={-tile.amount}
                                currencyCode={currencyCode}
                            />
                        )}
                    </StatTileValue>
                </StatTile>
            ))}
        </div>
    );
}

function MonthlySpend({
    history,
    currencyCode,
}: {
    history: RecurringChargeHistory;
    currencyCode: string;
}) {
    const locale = useLocale();
    const range = (month: string) =>
        formatDate(`${month}-01`, 'MMM yyyy', locale);

    return (
        <section
            className="flex flex-col gap-3"
            aria-label={__('Spend per month')}
        >
            <div className="flex items-baseline justify-between gap-2">
                <h3 className="text-sm font-semibold">
                    {__('Spend per month')}
                </h3>
                <span className="text-xs text-muted-foreground">
                    {`${range(history.months[0].month)} – ${range(history.months[history.months.length - 1].month)}`}
                </span>
            </div>
            <RecurringChargeChart
                months={history.months}
                currencyCode={currencyCode}
            />
        </section>
    );
}

/** "Since 2 Jan 2027" for a linked concept, "24 transactions until 3 Dec 2026" for the charge's own. */
function conceptDetails(
    { id, firstDate, lastDate, count }: RecurringChargeConcept,
    locale: string,
): string {
    if (firstDate === null || lastDate === null) {
        return __('No transactions in this charge');
    }

    const transactions =
        count === 1
            ? __('1 transaction')
            : __(':count transactions', { count });

    return id === null
        ? __(':transactions until :date', {
              transactions,
              date: formatDate(lastDate, 'd MMM yyyy', locale),
          })
        : __('Since :date · :transactions', {
              date: formatDate(firstDate, 'd MMM yyyy', locale),
              transactions,
          });
}

/** The descriptions the charge has come under, the latest linked first and its own last. */
function Concepts({
    history,
    busy,
    onUnlink,
}: {
    history: RecurringChargeHistory;
    busy: boolean;
    onUnlink: (link: { id: string; name: string }) => void;
}) {
    const locale = useLocale();

    return (
        <section className="flex flex-col border-t" aria-label={__('Concepts')}>
            <h3 className="px-6 pt-4 pb-2 text-sm font-semibold">
                {__('Concepts · :count', { count: history.concepts.length })}
            </h3>
            <ul className="divide-y">
                {[...history.concepts].reverse().map(({ id, ...concept }) => (
                    <li
                        key={id}
                        className="flex min-h-13 items-center gap-3 px-6 py-1.5"
                        data-test="recurring-detail-concept"
                    >
                        <span className="flex min-w-0 flex-1 flex-col gap-px">
                            <span className="truncate text-sm">
                                {concept.name}
                            </span>
                            <span className="truncate text-xs text-muted-foreground">
                                {conceptDetails({ id, ...concept }, locale)}
                            </span>
                        </span>
                        {id !== null && (
                            <Button
                                variant="ghost"
                                size="sm"
                                className="-mr-2 h-11 px-2 text-[13px] text-muted-foreground md:h-8"
                                disabled={busy}
                                onClick={() =>
                                    onUnlink({ id, name: concept.name })
                                }
                                aria-label={__('Unlink :name', {
                                    name: concept.name,
                                })}
                                data-test="recurring-detail-unlink"
                            >
                                {__('Unlink')}
                            </Button>
                        )}
                    </li>
                ))}
            </ul>
        </section>
    );
}

function TransactionRow({
    transaction,
}: {
    transaction: RecurringChargeTransaction;
}) {
    const locale = useLocale();
    const date = formatDate(transaction.date, 'd MMM yyyy', locale);
    const where = [transaction.accountName, transaction.categoryName]
        .filter(Boolean)
        .join(' · ');

    return (
        <li
            className="flex items-center gap-3 px-6 py-2.5"
            data-test="recurring-detail-transaction"
        >
            <span className="hidden w-24 shrink-0 text-xs text-muted-foreground tabular-nums md:block">
                {date}
            </span>
            <span className="flex min-w-0 flex-1 flex-col gap-px">
                <span className="flex min-w-0 items-center gap-1.5">
                    <span className="truncate text-sm">
                        {transaction.description}
                    </span>
                    {transaction.linkId !== null && (
                        <Badge variant="secondary" className="px-1.5 py-0">
                            <Link2 aria-hidden />
                            {__('Linked (to a charge)')}
                        </Badge>
                    )}
                </span>
                <span className="truncate text-xs text-muted-foreground">
                    <span className="md:hidden">
                        {where ? `${date} · ${where}` : date}
                    </span>
                    <span className="hidden md:inline">{where}</span>
                </span>
            </span>
            <AmountDisplay
                amountInCents={transaction.amount}
                currencyCode={transaction.currencyCode}
                className="shrink-0 text-sm font-medium tabular-nums"
            />
        </li>
    );
}

function Transactions({
    history,
    addButton,
    onAdd,
}: {
    history: RecurringChargeHistory;
    addButton: RefObject<HTMLButtonElement | null>;
    onAdd: () => void;
}) {
    return (
        <section
            className="flex flex-col border-t"
            aria-label={__('Transactions')}
        >
            <div className="flex min-h-12 items-center justify-between gap-2 px-6">
                <h3 className="text-sm font-semibold">
                    {__('Transactions · :count', {
                        count: history.transactions.length,
                    })}
                </h3>
                {history.canLinkConcepts && (
                    <Button
                        variant="ghost"
                        size="sm"
                        className="-mr-2 h-11 px-2 md:h-8"
                        ref={addButton}
                        onClick={onAdd}
                        aria-label={__('Add a transaction')}
                        data-test="recurring-detail-add"
                    >
                        <Plus aria-hidden />
                        {__('Add (to a charge)')}
                    </Button>
                )}
            </div>
            {history.transactions.length === 0 ? (
                <div className="px-6 pb-4">
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__('No charges in the last 12 months.')}
                        </EmptyStateDescription>
                    </EmptyState>
                </div>
            ) : (
                <ul className="divide-y">
                    {history.transactions.map((transaction) => (
                        <TransactionRow
                            key={transaction.id}
                            transaction={transaction}
                        />
                    ))}
                </ul>
            )}
        </section>
    );
}

function HistorySkeleton() {
    return (
        <div
            className="flex flex-col gap-5 px-6"
            data-test="recurring-detail-loading"
        >
            <div className="grid grid-cols-2 gap-3 md:grid-cols-3">
                <Skeleton className="h-16" />
                <Skeleton className="h-16" />
                <Skeleton className="hidden h-16 md:block" />
            </div>
            <Skeleton className="h-44" />
            <div className="flex flex-col gap-3">
                <Skeleton className="h-5 w-2/3" />
                <Skeleton className="h-5 w-1/2" />
                <Skeleton className="h-5 w-3/5" />
            </div>
        </div>
    );
}

/**
 * The body of one opened charge, under its heading: the concept it was linked
 * to by itself, if it was lately, its kind controls, what it cost over the last 12 months (tiles and a bar a month), the concepts it
 * is made of when there are several and the transactions it was detected from,
 * with a way to add others.
 */
export function RecurringChargeDetail({
    charge,
    busy,
    run,
    dismiss,
    unlink,
}: KindControlsProps & { unlink: UnlinkRecurringConcept }) {
    const { state, retry } = useRecurringChargeHistory(charge);
    const [adding, setAdding] = useState(false);
    const addButton = useRef<HTMLButtonElement>(null);
    const KindControls = charge.kind === null ? AskKind : SwitchKind;
    const changed = charge.changedConcept;

    // One of its payments is what links the concept again.
    const unlinkConcept = (link: { id: string; name: string }) =>
        unlink(
            charge,
            link,
            (state.status === 'loaded' &&
                state.history.transactions.find(
                    (transaction) => transaction.linkId === link.id,
                )?.id) ||
                null,
        );

    return (
        <div
            className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto pb-[calc(env(safe-area-inset-bottom)+2rem)]"
            data-test="recurring-charge-detail"
        >
            <div className="flex flex-col gap-4 px-6">
                {changed !== null && (
                    <ChangedConcept
                        changed={changed}
                        // Without its payments, undoing it couldn't be undone.
                        busy={busy || state.status === 'loading'}
                        onUndo={() =>
                            unlinkConcept({
                                id: changed.linkId,
                                name: changed.name,
                            })
                        }
                    />
                )}
                <KindControls
                    charge={charge}
                    busy={busy}
                    run={run}
                    dismiss={dismiss}
                />
            </div>
            {state.status === 'loading' && <HistorySkeleton />}
            {state.status === 'error' && (
                <div className="px-6">
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__('Could not load this charge.')}
                        </EmptyStateDescription>
                        <EmptyStateContent>
                            <Button
                                variant="outline"
                                size="sm"
                                onClick={retry}
                                data-test="recurring-detail-retry"
                            >
                                {__('Try again')}
                            </Button>
                        </EmptyStateContent>
                    </EmptyState>
                </div>
            )}
            {state.status === 'loaded' && (
                <>
                    <div className="flex flex-col gap-5 px-6">
                        <Stats
                            history={state.history}
                            currencyCode={charge.currencyCode}
                        />
                        <MonthlySpend
                            history={state.history}
                            currencyCode={charge.currencyCode}
                        />
                    </div>
                    {/* One block, so their borders meet. */}
                    <div className="flex flex-col">
                        {state.history.concepts.length > 1 && (
                            <Concepts
                                history={state.history}
                                busy={busy}
                                onUnlink={unlinkConcept}
                            />
                        )}
                        <Transactions
                            history={state.history}
                            addButton={addButton}
                            onAdd={() => setAdding(true)}
                        />
                    </div>
                    <RecurringChargeLinkPicker
                        open={adding}
                        opener={addButton}
                        charge={charge}
                        busy={busy}
                        run={run}
                        onClose={() => setAdding(false)}
                    />
                </>
            )}
        </div>
    );
}
