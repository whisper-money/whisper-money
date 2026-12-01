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
import { __ } from '@/utils/i18n';
import { ChevronDown, Pencil } from 'lucide-react';
import { type ReactNode } from 'react';

/** What the property and its mortgage are worth now, once the chart has loaded them. */
export interface RealEstateCurrentValues {
    marketValue: number | null;
    mortgageOwed: number | null;
    currencyCode: string;
}

interface RealEstateHeaderActionsProps {
    hasLinkedLoan: boolean;
    currentValues: RealEstateCurrentValues | null;
    onUpdateMarketValue: () => void;
    onUpdateOwedAmount: () => void;
    onSeeMarketValues: () => void;
    onImportMarketValues: () => void;
    onEdit: () => void;
    archiveMenuItem: ReactNode;
}

/**
 * A property's header actions: one button that always fits a phone's row next
 * to "More options". With a mortgage it asks which of the two figures to
 * update, each with what it reads now; without one it updates the market
 * value directly.
 *
 * The button fills the phone's row through `flex-1`, so the page gives the
 * header's actions a full-width row there (`PageHeader`'s
 * `actionsClassName="w-full sm:w-auto"`).
 */
export function RealEstateHeaderActions({
    hasLinkedLoan,
    currentValues,
    onUpdateMarketValue,
    onUpdateOwedAmount,
    onSeeMarketValues,
    onImportMarketValues,
    onEdit,
    archiveMenuItem,
}: RealEstateHeaderActionsProps) {
    return (
        <>
            {hasLinkedLoan ? (
                <UpdateMenu
                    currentValues={currentValues}
                    onUpdateMarketValue={onUpdateMarketValue}
                    onUpdateOwedAmount={onUpdateOwedAmount}
                />
            ) : (
                <Button
                    variant="outline"
                    className="flex-1 sm:flex-none"
                    onClick={onUpdateMarketValue}
                >
                    {__('Update market value')}
                </Button>
            )}
            <MoreOptionsMenu>
                <DropdownMenuItem onClick={onSeeMarketValues}>
                    {__('See market values')}
                </DropdownMenuItem>
                <DropdownMenuItem onClick={onImportMarketValues}>
                    {__('Import market values')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem onClick={onEdit}>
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
}: Pick<
    RealEstateHeaderActionsProps,
    'currentValues' | 'onUpdateMarketValue' | 'onUpdateOwedAmount'
>) {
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
                <Button variant="outline" className="flex-1 sm:flex-none">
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
