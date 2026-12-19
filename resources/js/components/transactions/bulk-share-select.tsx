import {
    SharePercentageField,
    useTransactionShareForm,
} from '@/components/transactions/transaction-share-form';
import {
    type PickerDrawer,
    PopoverOrDrawer,
} from '@/components/ui/adaptive-popover';
import { Button } from '@/components/ui/button';
import { useLocale } from '@/hooks/use-locale';
import { bulkSelectionTitle } from '@/lib/bulk-selection-title';
import {
    BULK_SHARE_PRESETS,
    formatSharePercentage,
} from '@/lib/transaction-share';
import { __ } from '@/utils/i18n';
import { ChevronLeft } from 'lucide-react';
import { type ReactElement, useState } from 'react';

/** "My share of 3 transactions", or of every row matching the filters. */
function bulkShareTitle(count: number, isSelectingAll: boolean): string {
    return bulkSelectionTitle(count, isSelectingAll, {
        all: () => __('My share of every matching transaction'),
        one: () => __('My share of 1 transaction'),
        many: (count) => __('My share of :count transactions', { count }),
    });
}

interface BulkShareSelectProps {
    /** A share for every selected row; null hands each back to its account's. */
    onShareChange: (percentage: number | null) => void;
    selectedCount: number;
    /** Every row matching the filters is selected, not only the ticked ones. */
    isSelectingAll: boolean;
    trigger: ReactElement;
    /** Opens the picker as a bottom drawer, as the phone's bar does. */
    drawer?: PickerDrawer;
}

/**
 * Sets the user's share of every selected row at once: a preset, another
 * percentage, or each row's own account's share.
 */
export function BulkShareSelect({
    onShareChange,
    selectedCount,
    isSelectingAll,
    trigger,
    drawer,
}: BulkShareSelectProps) {
    const [open, setOpen] = useState(false);
    const title = bulkShareTitle(selectedCount, isSelectingAll);

    function pick(percentage: number | null) {
        setOpen(false);
        onShareChange(percentage);
    }

    return (
        <PopoverOrDrawer
            asDrawer={drawer !== undefined}
            open={open}
            onOpenChange={setOpen}
            trigger={trigger}
            title={drawer?.title ?? title}
            description={drawer?.description}
            side="top"
            align="center"
            className="w-[320px]"
        >
            {/* Remounted on every opening, so "Other" starts closed. */}
            {open && (
                <BulkSharePicker
                    // The drawer's header already says what is selected.
                    title={drawer ? undefined : title}
                    onPick={pick}
                />
            )}
        </PopoverOrDrawer>
    );
}

function BulkSharePicker({
    title,
    onPick,
}: {
    title?: string;
    onPick: (percentage: number | null) => void;
}) {
    const locale = useLocale();
    const [isOther, setIsOther] = useState(false);
    const form = useTransactionShareForm(100);

    if (isOther) {
        return (
            <form
                className="flex flex-col gap-3 p-3"
                data-testid="bulk-share-other"
                onSubmit={(event) => {
                    event.preventDefault();

                    if (form.percentage !== null) {
                        onPick(form.percentage);
                    }
                }}
            >
                <div className="flex items-center gap-1">
                    <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="-ml-1 size-11 md:size-8"
                        aria-label={__('Back')}
                        onClick={() => setIsOther(false)}
                    >
                        <ChevronLeft />
                    </Button>
                    {title && (
                        <span className="text-sm text-muted-foreground">
                            {title}
                        </span>
                    )}
                </div>
                <SharePercentageField form={form} />
                <Button
                    type="submit"
                    className="h-12 w-full md:h-9"
                    disabled={form.percentage === null}
                >
                    {__('Apply')}
                </Button>
            </form>
        );
    }

    return (
        <div className="flex flex-col gap-1 p-2" data-testid="bulk-share-menu">
            {title && (
                <span className="px-2 pt-1 pb-1 text-xs text-muted-foreground">
                    {title}
                </span>
            )}
            <div className="grid grid-cols-4 gap-1.5 px-1">
                {BULK_SHARE_PRESETS.map((preset) => (
                    <Button
                        key={preset}
                        type="button"
                        variant="outline"
                        className="h-11 font-mono md:h-9"
                        onClick={() => onPick(preset)}
                    >
                        {formatSharePercentage(preset, locale)}
                    </Button>
                ))}
                <Button
                    type="button"
                    variant="outline"
                    className="h-11 md:h-9"
                    onClick={() => setIsOther(true)}
                >
                    {__('Other share')}
                </Button>
            </div>
            <Button
                type="button"
                variant="ghost"
                className="h-11 text-muted-foreground md:h-9"
                onClick={() => onPick(null)}
            >
                {__("Use each account's")}
            </Button>
        </div>
    );
}
