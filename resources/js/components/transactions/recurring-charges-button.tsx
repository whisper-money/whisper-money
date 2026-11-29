import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { Repeat } from 'lucide-react';

/**
 * "Recurring" beside the Transactions page's title: opens the recurring
 * charges panel, with how many the user has not kept or dropped yet. A
 * 44px icon button on a phone, the count on its corner.
 */
export function RecurringChargesButton({
    unreviewedCount,
    onClick,
    compact = false,
}: {
    /** Undefined while the charges load. */
    unreviewedCount: number | undefined;
    onClick: () => void;
    compact?: boolean;
}) {
    const pending = unreviewedCount !== undefined && unreviewedCount > 0;
    const label = pending
        ? __('Recurring, :count to review', { count: unreviewedCount })
        : __('Recurring (charges)');
    const badge = pending && (
        <span
            className={cn(
                'inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-primary px-1.5 text-xs font-bold text-primary-foreground tabular-nums',
                compact && 'absolute -top-1.5 -right-1.5',
            )}
            data-testid="recurring-charges-count"
        >
            {unreviewedCount}
        </span>
    );

    return (
        <Button
            variant="outline"
            size={compact ? 'icon' : 'default'}
            className={cn(compact && 'relative size-11')}
            onClick={onClick}
            aria-label={label}
            data-testid="recurring-charges-button"
        >
            <Repeat className="h-4 w-4" aria-hidden />
            {!compact && __('Recurring (charges)')}
            {badge}
        </Button>
    );
}
