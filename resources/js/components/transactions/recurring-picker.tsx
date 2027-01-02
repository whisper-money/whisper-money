import InputError from '@/components/input-error';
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
import { useIsMobile } from '@/hooks/use-mobile';
import { keepOpenOnToast } from '@/lib/keep-open-on-toast';
import {
    type RecurringLinkCandidate,
    type RecurringLinkMatch,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { Link2, Search } from 'lucide-react';
import { type ReactNode, useState } from 'react';

/*
 * What the two pickers that add a transaction to a recurring charge share: the
 * one of a charge, which lists transactions, and the one of a transaction,
 * which lists charges.
 */

/** What linking a transaction does: it is its description that is linked. */
export function linkConsequence({
    sourceText: name,
    count,
}: Pick<RecurringLinkCandidate, 'sourceText' | 'count'>): string {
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

/** One thing to pick. */
export interface RecurringPickerOption {
    id: string;
    name: string;
    details: string;
    /** Signed, in minor units. */
    amount: number;
    currencyCode: string;
    /** Why it is the one proposed. */
    reason?: RecurringLinkMatch['reason'];
}

function OptionRow({ option }: { option: RecurringPickerOption }) {
    return (
        <label
            className="flex min-h-11 cursor-pointer items-center gap-3 px-6 py-3 hover:bg-muted/50 has-[[data-state=checked]]:bg-muted"
            data-test="recurring-link-candidate"
        >
            <RadioGroupItem value={option.id} />
            <span className="flex min-w-0 flex-1 flex-col items-start gap-0.5">
                <span className="max-w-full truncate text-sm font-medium">
                    {option.name}
                </span>
                <span className="max-w-full truncate text-xs text-muted-foreground">
                    {option.details}
                </span>
                {option.reason !== undefined && (
                    <Badge variant="outline" className="mt-0.5 bg-background">
                        {option.reason === 'same_amount'
                            ? __('Same amount and day')
                            : __('Similar amount and day')}
                    </Badge>
                )}
            </span>
            <AmountDisplay
                amountInCents={option.amount}
                currencyCode={option.currencyCode}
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

interface RecurringPickerBodyProps {
    status: 'loading' | 'error' | 'loaded';
    onRetry: () => void;
    /** Said when they can't be loaded. */
    loadError: string;
    search: string;
    onSearchChange: (search: string) => void;
    searchLabel: string;
    /** What the list is of, for a screen reader. */
    listLabel: string;
    /** The one proposed, apart and first. */
    match: RecurringPickerOption | null;
    others: RecurringPickerOption[];
    othersHeading: string;
    /** Said when there is nothing to pick. */
    empty: string;
    /** No search would find any: `empty` is all there is to show. */
    nothingToPick?: boolean;
    picked: RecurringPickerOption | null;
    onPick: (id: string) => void;
    /** What linking the picked one does. */
    consequence: string | null;
    busy: boolean;
    /** Links the picked one, or shows why it was refused. */
    onLink: (showError: (message: string) => void) => void;
}

/** The search, the list and the button. Mount it anew to start over. */
export function RecurringPickerBody({
    status,
    onRetry,
    loadError,
    search,
    onSearchChange,
    searchLabel,
    listLabel,
    match,
    others,
    othersHeading,
    empty,
    nothingToPick = false,
    picked,
    onPick,
    consequence,
    busy,
    onLink,
}: RecurringPickerBodyProps) {
    const [error, setError] = useState<string>();

    return (
        <>
            {!nothingToPick && (
                <div className="relative mx-6">
                    <Search
                        className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground"
                        aria-hidden
                    />
                    <Input
                        type="search"
                        value={search}
                        onChange={(event) => {
                            onSearchChange(event.target.value);
                            setError(undefined);
                        }}
                        placeholder={searchLabel}
                        aria-label={searchLabel}
                        className="h-11 pl-9 md:h-9"
                    />
                </div>
            )}
            <div className="mt-2 min-h-0 flex-1 overflow-y-auto">
                {status === 'loading' && (
                    <div
                        className="flex flex-col gap-4 px-6 pt-4"
                        data-test="recurring-link-loading"
                    >
                        <Skeleton className="h-10" />
                        <Skeleton className="h-10" />
                        <Skeleton className="h-10" />
                    </div>
                )}
                {status === 'error' && (
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {loadError}
                        </EmptyStateDescription>
                        <EmptyStateContent>
                            <Button
                                variant="outline"
                                size="sm"
                                onClick={onRetry}
                            >
                                {__('Try again')}
                            </Button>
                        </EmptyStateContent>
                    </EmptyState>
                )}
                {status === 'loaded' &&
                    match === null &&
                    others.length === 0 && (
                        <EmptyState size="inline">
                            <EmptyStateDescription>
                                {empty}
                            </EmptyStateDescription>
                        </EmptyState>
                    )}
                <RadioGroup
                    value={picked?.id ?? ''}
                    onValueChange={(id) => {
                        onPick(id);
                        setError(undefined);
                    }}
                    aria-label={listLabel}
                    className="grid-cols-1 gap-0"
                >
                    {match !== null && (
                        <>
                            <ListHeading>
                                {__('Looks like this one')}
                            </ListHeading>
                            <div className="border-y">
                                <OptionRow option={match} />
                            </div>
                        </>
                    )}
                    {others.length > 0 && (
                        <>
                            <ListHeading>{othersHeading}</ListHeading>
                            <div className="divide-y border-y">
                                {others.map((option) => (
                                    <OptionRow
                                        key={option.id}
                                        option={option}
                                    />
                                ))}
                            </div>
                        </>
                    )}
                </RadioGroup>
            </div>
            {!nothingToPick && (
                <div className="flex flex-col gap-3 border-t px-6 pt-4 pb-[calc(env(safe-area-inset-bottom)+1.25rem)]">
                    {consequence !== null && error === undefined && (
                        <p
                            className="text-[13px] text-pretty text-muted-foreground"
                            data-test="recurring-link-consequence"
                        >
                            {consequence}
                        </p>
                    )}
                    <InputError message={error} role="alert" />
                    <Button
                        className="h-11 md:h-9"
                        disabled={
                            busy || picked === null || error !== undefined
                        }
                        onClick={() => onLink(setError)}
                        data-test="recurring-link-submit"
                    >
                        <Link2 aria-hidden />
                        {__('Link (to a charge)')}
                    </Button>
                </div>
            )}
        </>
    );
}

/** The overlay of a picker: a dialog on desktop, a drawer on the phone. */
export function RecurringPickerOverlay({
    open,
    onClose,
    busy,
    title,
    description,
    returnFocus,
    children,
}: {
    open: boolean;
    onClose: () => void;
    busy: boolean;
    title: string;
    description: ReactNode;
    /** Puts the focus back where it was opened from. */
    returnFocus: () => void;
    children: ReactNode;
}) {
    const isMobile = useIsMobile();
    const onOpenChange = (next: boolean) => {
        // While it is being saved it stays, to show why if it is refused.
        if (!next && !busy) {
            onClose();
        }
    };
    const onCloseAutoFocus = (event: Event) => {
        event.preventDefault();
        returnFocus();
    };

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent
                    className="h-[80dvh] outline-none"
                    onInteractOutside={keepOpenOnToast}
                    onCloseAutoFocus={onCloseAutoFocus}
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
                    {children}
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent
                className="flex h-[min(85dvh,680px)] flex-col gap-0 p-0 outline-none sm:max-w-[480px]"
                onInteractOutside={keepOpenOnToast}
                onCloseAutoFocus={onCloseAutoFocus}
                data-test="recurring-link-picker"
            >
                <DialogHeader className="gap-1 px-6 pt-6 pb-4">
                    <DialogTitle>{title}</DialogTitle>
                    <DialogDescription>{description}</DialogDescription>
                </DialogHeader>
                {children}
            </DialogContent>
        </Dialog>
    );
}
