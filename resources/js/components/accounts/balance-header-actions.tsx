import { MoreOptionsMenu } from '@/components/more-options-menu';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useReadOnly } from '@/hooks/use-read-only';
import { type BalanceActionLabels } from '@/types/account';
import { __ } from '@/utils/i18n';
import { ChevronDown, Pencil } from 'lucide-react';
import { type ReactNode } from 'react';

/** What the property and its mortgage are worth now, once the chart has loaded them. */
export interface RealEstateCurrentValues {
    marketValue: number | null;
    mortgageOwed: number | null;
    currencyCode: string;
}

/**
 * A mortgaged property updates one of two figures: the header asks which,
 * each with what it reads now.
 */
export interface MortgageUpdate {
    currentValues: RealEstateCurrentValues | null;
    onUpdateOwedAmount: () => void;
}

interface BalanceHeaderActionsProps {
    labels: BalanceActionLabels;
    mortgage?: MortgageUpdate | null;
    onUpdate: () => void;
    onSeeHistory: () => void;
    onImportHistory: () => void;
    onEdit: () => void;
    archiveMenuItem: ReactNode;
}

/**
 * An account's header actions: one update button that always fits a phone's
 * row next to "More options", which holds seeing and importing the history.
 * A mortgaged property's button asks which figure to update (see
 * `MortgageUpdate`); any other account's updates its balance directly.
 *
 * The button fills the phone's row through `flex-1`, so the page gives the
 * header's actions a full-width row there (`PageHeader`'s
 * `actionsClassName="w-full sm:w-auto"`).
 */
export function BalanceHeaderActions({
    labels,
    mortgage,
    onUpdate,
    onSeeHistory,
    onImportHistory,
    onEdit,
    archiveMenuItem,
}: BalanceHeaderActionsProps) {
    const isReadOnly = useReadOnly();

    return (
        <>
            {mortgage ? (
                <UpdateMenu
                    currentValues={mortgage.currentValues}
                    onUpdateMarketValue={onUpdate}
                    onUpdateOwedAmount={mortgage.onUpdateOwedAmount}
                />
            ) : (
                <Button
                    variant="outline"
                    className="flex-1 sm:flex-none"
                    disabled={isReadOnly}
                    onClick={onUpdate}
                >
                    {labels.update}
                </Button>
            )}
            <MoreOptionsMenu>
                <DropdownMenuItem onClick={onSeeHistory}>
                    {labels.seeHistory}
                </DropdownMenuItem>
                <DropdownMenuItem
                    onClick={onImportHistory}
                    disabled={isReadOnly}
                >
                    {labels.importHistory}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem onClick={onEdit} disabled={isReadOnly}>
                    <Pencil className="size-4" />
                    {__('Edit…')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                {archiveMenuItem}
            </MoreOptionsMenu>
        </>
    );
}

function UpdateMenu({
    currentValues,
    onUpdateMarketValue,
    onUpdateOwedAmount,
}: MortgageUpdate & { onUpdateMarketValue: () => void }) {
    const isReadOnly = useReadOnly();
    const { formatAmount } = useFormatAmount();

    const nowLine = (amount: number | null | undefined) =>
        amount === null || amount === undefined || !currentValues
            ? null
            : __('Now: :amount', {
                  amount: formatAmount(amount, currentValues.currencyCode),
              });

    return (
        <DropdownMenu>
            <DropdownMenuTrigger asChild>
                <Button
                    variant="outline"
                    className="flex-1 sm:flex-none"
                    disabled={isReadOnly}
                >
                    {__('Update')}
                    <ChevronDown className="size-4" />
                </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-64">
                <UpdateMenuItem
                    label={__('Market value')}
                    currentValue={nowLine(currentValues?.marketValue)}
                    onSelect={onUpdateMarketValue}
                />
                <UpdateMenuItem
                    label={__('Mortgage owed amount')}
                    currentValue={nowLine(currentValues?.mortgageOwed)}
                    onSelect={onUpdateOwedAmount}
                />
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

function UpdateMenuItem({
    label,
    currentValue,
    onSelect,
}: {
    label: string;
    currentValue: string | null;
    onSelect: () => void;
}) {
    return (
        <DropdownMenuItem
            onClick={onSelect}
            className="flex-col items-start gap-0.5"
        >
            <span>{label}</span>
            {currentValue && (
                <span className="text-xs text-muted-foreground tabular-nums">
                    {currentValue}
                </span>
            )}
        </DropdownMenuItem>
    );
}
