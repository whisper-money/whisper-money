import { index as categoriesIndex } from '@/actions/App/Http/Controllers/Settings/CategoryController';
import { AddTransactionButton } from '@/components/transactions/add-transaction-button';
import { RecurringChargesButton } from '@/components/transactions/recurring-charges-button';
import {
    CategorizeButton,
    CategorizeMenuItem,
    useReEvaluateRules,
} from '@/components/transactions/transaction-actions-menu';
import {
    type TransactionExportButtonProps,
    useTransactionExport,
} from '@/components/transactions/transaction-export-button';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import { Download, Ellipsis, Layers, WandSparkles } from 'lucide-react';

interface TransactionsHeaderActionsProps {
    transactions: ServerTransaction[];
    /** Whether the user owns an account a manual transaction can be filed in. */
    hasTransactionalAccounts: boolean;
    onReEvaluateComplete: () => void;
    exportOptions: TransactionExportButtonProps;
    /**
     * Beside the title on a phone: 44px icon buttons, Categorize folded into
     * "⋯" with the rest.
     */
    compact?: boolean;
    /**
     * The "Recurring" button, with the flag on: how many charges are left
     * to review (undefined while they load) and what opening it does.
     */
    recurring?: {
        unreviewedCount: number | undefined;
        onOpen: () => void;
    };
}

/**
 * The transactions page's actions beside its title: Recurring (behind its
 * flag), Categorize, "⋯" for the
 * rest (updating categories by the rules, exporting, and the way to the
 * Categorization hub), and adding a transaction as the main one.
 */
export function TransactionsHeaderActions({
    transactions,
    hasTransactionalAccounts,
    onReEvaluateComplete,
    exportOptions,
    compact = false,
    recurring,
}: TransactionsHeaderActionsProps) {
    const { reEvaluate, isReEvaluating } =
        useReEvaluateRules(onReEvaluateComplete);
    const exporter = useTransactionExport(exportOptions);

    return (
        <div
            className="flex items-center gap-2"
            data-testid="transactions-header-actions"
        >
            {recurring && (
                <RecurringChargesButton
                    unreviewedCount={recurring.unreviewedCount}
                    onClick={recurring.onOpen}
                    compact={compact}
                />
            )}

            {!compact && <CategorizeButton transactions={transactions} />}

            <DropdownMenu>
                <DropdownMenuTrigger asChild>
                    <Button
                        variant="outline"
                        size="icon"
                        className={compact ? 'size-11' : undefined}
                        aria-label={__('More actions')}
                    >
                        <Ellipsis className="h-4 w-4" />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                    {compact && (
                        <CategorizeMenuItem transactions={transactions} />
                    )}
                    <DropdownMenuItem
                        onClick={reEvaluate}
                        disabled={isReEvaluating}
                    >
                        <WandSparkles className="mr-2 h-4 w-4" />
                        {__('Apply rules to existing transactions')}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                        onSelect={exporter.start}
                        disabled={exporter.disabled}
                    >
                        <Download className="mr-2 h-4 w-4" />
                        {__('Export CSV')}
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem asChild>
                        <Link href={categoriesIndex()}>
                            <Layers className="mr-2 h-4 w-4" />
                            {__('Categories, labels & rules')}
                        </Link>
                    </DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>

            <AddTransactionButton
                hasTransactionalAccounts={hasTransactionalAccounts}
                className={compact ? 'h-11 max-sm:w-11' : undefined}
            />

            {exporter.dialog}
        </div>
    );
}
