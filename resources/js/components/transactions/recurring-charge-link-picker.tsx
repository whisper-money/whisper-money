import { store as linkConcept } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkController';
import InputError from '@/components/input-error';
import {
    keepOpenOnToast,
    type RunRecurringAction,
} from '@/components/transactions/recurring-charge-row';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerHeader,
    DrawerTitle,
} from '@/components/ui/drawer';
import {
    EmptyState,
    EmptyStateContent,
    EmptyStateDescription,
} from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group';
import { Skeleton } from '@/components/ui/skeleton';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { useRecurringLinkCandidates } from '@/hooks/use-recurring-link-candidates';
import {
    type ForecastRecurringCharge,
    type RecurringLinkCandidate,
    type RecurringLinkMatch,
} from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Link2, Search } from 'lucide-react';
import { type RefObject, useState } from 'react';
import { toast } from 'sonner';

function reasonLabel(reason: RecurringLinkMatch['reason']): string {
    return reason === 'same_amount'
        ? __('Same amount and day')
        : __('Similar amount and day');
}

/** What linking the transaction does: it is its description that is linked. */
function consequence({
    sourceText: name,
    count,
}: RecurringLinkCandidate): string {
    return count === 1
        ? __(
              'Its description is what gets linked: later charges that arrive as “:name” will be added by themselves.',
              { name },
          )
        : __(
              'Its description is what gets linked: all :count transactions that arrived as “:name” will be added, not only this one, and later ones by themselves.',
              { count, name },
          );
}

function CandidateRow({
    candidate,
    accountName,
    reason,
}: {
    candidate: RecurringLinkCandidate;
    accountName: string | null;
    reason?: RecurringLinkMatch['reason'];
}) {
    const locale = useLocale();

    return (
        <label
            className="flex min-h-11 cursor-pointer items-center gap-3 px-6 py-3 hover:bg-muted/50 has-[[data-state=checked]]:bg-muted"
            data-test="recurring-link-candidate"
        >
            <RadioGroupItem value={candidate.id} />
            <span className="flex min-w-0 flex-1 flex-col items-start gap-0.5">
                <span className="max-w-full truncate text-sm font-medium">
                    {candidate.name}
                </span>
                <span className="max-w-full truncate text-xs text-muted-foreground">
                    {[
                        formatDate(candidate.date, 'd MMM yyyy', locale),
                        accountName,
                        candidate.description !== candidate.name &&
                            candidate.description,
                        candidate.chargeName !== null &&
                            __('In “:name”', { name: candidate.chargeName }),
                    ]
                        .filter(Boolean)
                        .join(' · ')}
                </span>
                {reason !== undefined && (
                    <Badge variant="outline" className="mt-0.5 bg-background">
                        {reasonLabel(reason)}
                    </Badge>
                )}
            </span>
            <AmountDisplay
                amountInCents={candidate.amount}
                currencyCode={candidate.currencyCode}
                className="shrink-0 text-sm font-medium tabular-nums"
            />
        </label>
    );
}

function ListHeading({ children }: { children: string }) {
    return (
        <h3 className="px-6 pt-3.5 pb-2 text-[13px] font-semibold text-muted-foreground">
            {children}
        </h3>
    );
}

function CandidatesSkeleton() {
    return (
        <div
            className="flex flex-col gap-4 px-6 pt-4"
            data-test="recurring-link-loading"
        >
            <Skeleton className="h-10" />
            <Skeleton className="h-10" />
            <Skeleton className="h-10" />
        </div>
    );
}

interface PickerProps {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
    onClose: () => void;
}

/** Mounted while the picker is open, so each opening starts over. */
function PickerBody({ charge, busy, run, onClose }: PickerProps) {
    const [search, setSearch] = useState('');
    const [pickedId, setPickedId] = useState<string | null>(null);
    const [error, setError] = useState<string>();
    const { state, retry } = useRecurringLinkCandidates(
        charge.key,
        search.trim(),
    );
    const { match, others } =
        state.status === 'loaded'
            ? state.candidates
            : { match: null, others: [] };
    const searched = state.status === 'loaded' && state.search !== '';
    // Only what is on screen can be linked, and the match unless another is picked.
    const picked =
        others.find((candidate) => candidate.id === pickedId) ?? match;

    const link = (candidate: RecurringLinkCandidate) =>
        run(
            linkConcept(),
            { key: charge.key, transaction_id: candidate.id },
            () => {
                onClose();
                toast.success(
                    __('“:name” is now part of this recurring charge.', {
                        name: candidate.name,
                    }),
                );
            },
            setError,
        );

    return (
        <>
            <div className="relative mx-6">
                <Search
                    className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
                    aria-hidden
                />
                <Input
                    type="search"
                    value={search}
                    onChange={(event) => {
                        setSearch(event.target.value);
                        setError(undefined);
                    }}
                    placeholder={__('Search for a transaction')}
                    aria-label={__('Search for a transaction')}
                    className="h-11 pl-9 md:h-9"
                />
            </div>
            <div className="mt-2 min-h-0 flex-1 overflow-y-auto">
                {state.status === 'loading' && <CandidatesSkeleton />}
                {state.status === 'error' && (
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__('Could not load the transactions.')}
                        </EmptyStateDescription>
                        <EmptyStateContent>
                            <Button variant="outline" size="sm" onClick={retry}>
                                {__('Try again')}
                            </Button>
                        </EmptyStateContent>
                    </EmptyState>
                )}
                {state.status === 'loaded' &&
                    match === null &&
                    others.length === 0 && (
                        <EmptyState size="inline">
                            <EmptyStateDescription>
                                {searched
                                    ? __(
                                          'No payment in this account matches your search.',
                                      )
                                    : __(
                                          'This account has no other payments to add.',
                                      )}
                            </EmptyStateDescription>
                        </EmptyState>
                    )}
                <RadioGroup
                    value={picked?.id ?? ''}
                    onValueChange={(id) => {
                        setPickedId(id);
                        setError(undefined);
                    }}
                    aria-label={__('Transaction to add')}
                    className="grid-cols-1 gap-0"
                >
                    {match !== null && (
                        <>
                            <ListHeading>
                                {__('Looks like this one')}
                            </ListHeading>
                            <div className="border-y">
                                <CandidateRow
                                    candidate={match}
                                    accountName={charge.accountName}
                                    reason={match.reason}
                                />
                            </div>
                        </>
                    )}
                    {others.length > 0 && (
                        <>
                            <ListHeading>
                                {searched
                                    ? __('Results')
                                    : match === null
                                      ? __('Recent transactions')
                                      : __('Other recent transactions')}
                            </ListHeading>
                            <div className="divide-y border-y">
                                {others.map((candidate) => (
                                    <CandidateRow
                                        key={candidate.id}
                                        candidate={candidate}
                                        accountName={charge.accountName}
                                    />
                                ))}
                            </div>
                        </>
                    )}
                </RadioGroup>
            </div>
            <div className="flex flex-col gap-3 border-t px-6 pt-4 pb-[calc(env(safe-area-inset-bottom)+1.25rem)]">
                {picked !== null && (
                    <p
                        className="text-[13px] text-pretty text-muted-foreground"
                        data-test="recurring-link-consequence"
                    >
                        {consequence(picked)}
                        {picked.chargeName !== null &&
                            ` ${__('It will move here from the recurring charge “:name”.', { name: picked.chargeName })}`}
                    </p>
                )}
                <InputError message={error} role="alert" />
                <Button
                    className="h-11 md:h-9"
                    disabled={busy || picked === null}
                    onClick={() => picked !== null && link(picked)}
                    data-test="recurring-link-submit"
                >
                    <Link2 aria-hidden />
                    {__('Link (to a charge)')}
                </Button>
            </div>
        </>
    );
}

/**
 * Picks a transaction whose description is added to a recurring charge, over
 * the charge's detail: a dialog on desktop, a second drawer on the phone.
 */
export function RecurringChargeLinkPicker({
    open,
    opener,
    ...props
}: PickerProps & {
    open: boolean;
    /** The button that opens it, which takes the focus back. */
    opener: RefObject<HTMLButtonElement | null>;
}) {
    const isMobile = useIsMobile();
    const onOpenChange = (next: boolean) => {
        // While it is being saved it stays, to show why if it is refused.
        if (!next && !props.busy) {
            props.onClose();
        }
    };
    const returnFocus = (event: Event) => {
        event.preventDefault();
        opener.current?.focus();
    };
    const title = __('Add a transaction');
    const description = __('To :name', { name: props.charge.name });

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent
                    className="h-[80dvh]"
                    onInteractOutside={keepOpenOnToast}
                    onCloseAutoFocus={returnFocus}
                    // On the drawer itself: on the search it would bring the keyboard up over the list.
                    onOpenAutoFocus={(event) => {
                        event.preventDefault();
                        (event.currentTarget as HTMLElement).focus();
                    }}
                    data-test="recurring-link-picker"
                >
                    <DrawerHeader className="px-6 group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                        <DrawerTitle className="text-lg">{title}</DrawerTitle>
                        <DrawerDescription>{description}</DrawerDescription>
                    </DrawerHeader>
                    <PickerBody {...props} />
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent
                className="flex h-[min(85dvh,680px)] flex-col gap-0 p-0 sm:max-w-[480px]"
                onInteractOutside={keepOpenOnToast}
                onCloseAutoFocus={returnFocus}
                data-test="recurring-link-picker"
            >
                <DialogHeader className="gap-1 px-6 pt-6 pb-4">
                    <DialogTitle>{title}</DialogTitle>
                    <DialogDescription>{description}</DialogDescription>
                </DialogHeader>
                <PickerBody {...props} />
            </DialogContent>
        </Dialog>
    );
}
