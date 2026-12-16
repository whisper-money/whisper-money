import { index, show } from '@/actions/App/Http/Controllers/BudgetController';
import { ArchiveBudgetDialog } from '@/components/budgets/archive-budget-dialog';
import { BudgetPeriodNavigation } from '@/components/budgets/budget-period-navigation';
import { BudgetSpendingChart } from '@/components/budgets/budget-spending-chart';
import { DeleteBudgetDialog } from '@/components/budgets/delete-budget-dialog';
import { EditBudgetDialog } from '@/components/budgets/edit-budget-dialog';
import { MobileBackButton } from '@/components/mobile-back-button';
import { PageHeader } from '@/components/page-header';
import { CategoryBadge } from '@/components/shared/category-combobox';
import { LabelBadge } from '@/components/shared/label-combobox';
import { TransactionList } from '@/components/transactions/transaction-list';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Skeleton } from '@/components/ui/skeleton';
import { useTransactionShareFlag } from '@/hooks/use-transaction-share-flag';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import { effectiveSharePercentage } from '@/lib/transaction-share';
import { BreadcrumbItem } from '@/types';
import { Account, Bank } from '@/types/account';
import { Budget, BudgetPeriod } from '@/types/budget';
import { Category } from '@/types/category';
import { Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { Head, router } from '@inertiajs/react';
import { ChevronDown, Loader2 } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';

/**
 * Whether the rows read differently from the totals above: the totals count
 * only the user's share of each transaction (its own share, else its
 * account's), while the rows show the full amount unless they show the share
 * themselves (`showShare`, the `TransactionShare` flag).
 */
export function rowsShowMoreThanTheTotalsCount(
    transactions: ServerTransaction[],
    showShare: boolean,
): boolean {
    return (
        !showShare &&
        transactions.some(
            (transaction) => effectiveSharePercentage(transaction) < 100,
        )
    );
}

interface Props {
    budget: Budget;
    currentPeriod: BudgetPeriod;
    previousPeriod: BudgetPeriod | null;
    nextPeriod: BudgetPeriod | null;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    currencyCode: string;
}

export default function BudgetShow({
    budget,
    currentPeriod,
    previousPeriod,
    nextPeriod,
    categories,
    accounts,
    banks,
    labels,
    currencyCode,
}: Props) {
    const [editOpen, setEditOpen] = useState(false);
    const [deleteOpen, setDeleteOpen] = useState(false);
    const [archiveOpen, setArchiveOpen] = useState(false);
    const archived = budget.archived_at !== null;

    // Poll for updates when processing historical transactions
    useEffect(() => {
        if (!currentPeriod.processing_historical) {
            return;
        }

        const interval = setInterval(() => {
            router.reload({
                only: ['currentPeriod'],
            });
        }, 3000); // Poll every 3 seconds

        return () => clearInterval(interval);
    }, [currentPeriod.processing_historical]);

    const breadcrumbs: BreadcrumbItem[] = [
        {
            title: 'Budgets',
            href: index().url,
        },
        {
            title: budget.name,
            href: show({ budget: budget.id }).url,
        },
    ];

    const trackingCount =
        (budget.categories?.length ?? 0) + (budget.labels?.length ?? 0);

    const periodTransactions = useMemo(() => {
        return (
            currentPeriod.budget_transactions
                ?.map((bt) => bt.transaction)
                .filter((t) => t !== undefined && t !== null) || []
        );
    }, [currentPeriod]);

    const showShare = useTransactionShareFlag();

    const rowsShowFullAmounts = useMemo(
        () => rowsShowMoreThanTheTotalsCount(periodTransactions, showShare),
        [periodTransactions, showShare],
    );

    return (
        <AppSidebarLayout
            breadcrumbs={breadcrumbs}
            mobileLeading={<MobileBackButton href={index().url} />}
        >
            <Head title={budget.name} />

            <div className="space-y-6 p-6">
                <PageHeader
                    title={budget.name}
                    description={
                        <div className="flex flex-row flex-wrap items-center gap-1">
                            {archived && (
                                <Badge variant="secondary">
                                    {__('Archived')}
                                </Badge>
                            )}
                            {budget.is_catch_all ? (
                                <Badge variant="secondary">
                                    {__('All untracked expenses')}
                                </Badge>
                            ) : trackingCount > 0 ? (
                                <>
                                    <span>{__('Tracking')} </span>
                                    {budget.categories?.map((category) => (
                                        <CategoryBadge
                                            key={category.id}
                                            category={category}
                                        />
                                    ))}
                                    {budget.labels?.map((label) => (
                                        <LabelBadge
                                            key={label.id}
                                            label={label}
                                        />
                                    ))}
                                </>
                            ) : (
                                <span>{__('No tracking')}</span>
                            )}
                        </div>
                    }
                    actions={
                        <>
                            <BudgetPeriodNavigation
                                budget={budget}
                                currentPeriod={currentPeriod}
                                previousPeriod={previousPeriod}
                                nextPeriod={nextPeriod}
                            />

                            <DropdownMenu>
                                <DropdownMenuTrigger asChild>
                                    <Button
                                        variant="outline"
                                        size="icon"
                                        aria-label={__('More options')}
                                    >
                                        <ChevronDown className="h-4 w-4" />
                                    </Button>
                                </DropdownMenuTrigger>
                                <DropdownMenuContent align="end">
                                    {/* An archived budget is read-only, so editing
                                    and archiving are both gone — only deleting
                                    it outright is still on offer. */}
                                    {!archived && (
                                        <>
                                            <DropdownMenuItem
                                                onClick={() =>
                                                    setEditOpen(true)
                                                }
                                            >
                                                {__('Edit budget')}
                                            </DropdownMenuItem>
                                            <DropdownMenuItem
                                                onClick={() =>
                                                    setArchiveOpen(true)
                                                }
                                            >
                                                {__('Archive budget')}
                                            </DropdownMenuItem>
                                        </>
                                    )}
                                    <DropdownMenuItem
                                        onClick={() => setDeleteOpen(true)}
                                        variant="destructive"
                                    >
                                        {__('Delete budget')}
                                    </DropdownMenuItem>
                                </DropdownMenuContent>
                            </DropdownMenu>
                        </>
                    }
                />

                <BudgetSpendingChart
                    currentPeriod={currentPeriod}
                    previousPeriod={previousPeriod}
                    budgetName={budget.name}
                    currencyCode={currencyCode}
                />

                {currentPeriod.processing_historical ? (
                    <Card>
                        <CardContent className="space-y-4">
                            <div className="flex items-center gap-3">
                                <Loader2 className="h-5 w-5 animate-spin text-muted-foreground" />
                                <div>
                                    <h3 className="text-sm font-medium">
                                        {__('Finding historical transactions')}
                                    </h3>
                                    <p className="text-sm text-muted-foreground">
                                        {__(
                                            "We're looking through your transaction\n                                    history to find expenses that match this\n                                    budget. This usually takes a few seconds.",
                                        )}
                                    </p>
                                </div>
                            </div>

                            <div className="space-y-3">
                                <Skeleton className="h-16 w-full" />
                                <Skeleton className="h-16 w-full" />
                                <Skeleton className="h-16 w-full" />
                            </div>
                        </CardContent>
                    </Card>
                ) : (
                    <>
                        {rowsShowFullAmounts && (
                            <p className="text-xs text-muted-foreground">
                                {__(
                                    'Each row shows the full amount charged by the bank. The totals above only count your share of it.',
                                )}
                            </p>
                        )}
                        <TransactionList
                            categories={categories}
                            accounts={accounts}
                            banks={banks}
                            labels={labels}
                            transactions={periodTransactions}
                            pageSize={10}
                            showActionsMenu={false}
                            maxHeight={600}
                        />
                    </>
                )}
            </div>

            <EditBudgetDialog
                budget={budget}
                currentPeriod={currentPeriod}
                currencyCode={currencyCode}
                open={editOpen}
                onOpenChange={setEditOpen}
            />

            <ArchiveBudgetDialog
                budget={budget}
                open={archiveOpen}
                onOpenChange={setArchiveOpen}
            />

            <DeleteBudgetDialog
                budget={budget}
                open={deleteOpen}
                onOpenChange={setDeleteOpen}
                redirectTo={index().url}
            />
        </AppSidebarLayout>
    );
}
