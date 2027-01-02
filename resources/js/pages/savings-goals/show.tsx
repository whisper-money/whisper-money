import { index } from '@/actions/App/Http/Controllers/BudgetController';
import { show } from '@/actions/App/Http/Controllers/SavingsGoalController';
import { MobileBackButton } from '@/components/mobile-back-button';
import { PageHeader } from '@/components/page-header';
import { ArchiveSavingsGoalDialog } from '@/components/savings-goals/archive-savings-goal-dialog';
import { ChangeCountingDialog } from '@/components/savings-goals/change-counting-dialog';
import { DeleteSavingsGoalDialog } from '@/components/savings-goals/delete-savings-goal-dialog';
import { EditSavingsGoalDialog } from '@/components/savings-goals/edit-savings-goal-dialog';
import { LinkTransactionsDialog } from '@/components/savings-goals/link-transactions-dialog';
import { MonthlyBadge } from '@/components/savings-goals/monthly/month-status';
import { MonthlyTargetRule } from '@/components/savings-goals/monthly/monthly-goal-figures';
import { MonthlySavingsGoalView } from '@/components/savings-goals/monthly/monthly-savings-goal-view';
import { SavingsGoalProgressChart } from '@/components/savings-goals/savings-goal-progress-chart';
import { LabelBadge } from '@/components/shared/label-combobox';
import { TransactionList } from '@/components/transactions/transaction-list';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Progress } from '@/components/ui/progress';
import {
    StatTile,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { useEditLocked, useReadOnly } from '@/hooks/use-read-only';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import { BreadcrumbItem } from '@/types';
import { Account, Bank } from '@/types/account';
import { Category } from '@/types/category';
import { Label } from '@/types/label';
import {
    AutoTagAccount,
    getSavingsGoalStatusColor,
    getSavingsGoalStatusLabel,
    MonthlySavingsStats,
    SavingsGoal,
    SavingsGoalStats,
} from '@/types/savings-goal';
import { ServerTransaction } from '@/types/transaction';
import { formatDate, formatMonthYear } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Head } from '@inertiajs/react';
import {
    ChevronDown,
    Info,
    Landmark,
    SlidersHorizontal,
    Tag,
    Wand2,
} from 'lucide-react';
import { useState } from 'react';

interface Props {
    savingsGoal: SavingsGoal;
    transactions: ServerTransaction[];
    /** One-off goals only. */
    stats?: SavingsGoalStats | null;
    /** Monthly goals only. */
    monthly?: MonthlySavingsStats | null;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    currencyCode: string;
    recentTransactions?: ServerTransaction[];
    recentPageSize: number;
    /** Only once the "how we count" dialog asks for them. */
    autoTagAccounts?: AutoTagAccount[];
}

export default function SavingsGoalShow({
    savingsGoal,
    transactions,
    stats,
    monthly,
    categories,
    accounts,
    banks,
    labels,
    currencyCode,
    recentTransactions,
    recentPageSize,
    autoTagAccounts,
}: Props) {
    const locale = useLocale();
    const isReadOnly = useReadOnly();
    const isEditLocked = useEditLocked();
    const [linkOpen, setLinkOpen] = useState(false);
    const [countingOpen, setCountingOpen] = useState(false);
    const [editOpen, setEditOpen] = useState(false);
    const [deleteOpen, setDeleteOpen] = useState(false);
    const [archiveOpen, setArchiveOpen] = useState(false);
    const archived = savingsGoal.archived_at !== null;
    const autoTagAccount = accounts.find(
        (account) => account.id === savingsGoal.auto_tag_account_id,
    );

    const breadcrumbs: BreadcrumbItem[] = [
        {
            title: 'Budgets',
            href: index().url,
        },
        {
            title: savingsGoal.name,
            href: show({ savingsGoal: savingsGoal.id }).url,
        },
    ];

    return (
        <AppSidebarLayout
            breadcrumbs={breadcrumbs}
            mobileLeading={<MobileBackButton href={index().url} />}
        >
            <Head title={savingsGoal.name} />

            <div className="space-y-6 p-6">
                <PageHeader
                    title={savingsGoal.name}
                    description={
                        <div className="flex flex-row flex-wrap items-center gap-1">
                            {archived && (
                                <Badge variant="secondary">
                                    {__('Archived')}
                                </Badge>
                            )}
                            {savingsGoal.kind === 'monthly' && (
                                <MonthlyBadge>
                                    {__('Monthly')} ·{' '}
                                    <MonthlyTargetRule
                                        goal={savingsGoal}
                                        currencyCode={currencyCode}
                                    />
                                </MonthlyBadge>
                            )}
                            {savingsGoal.label && (
                                <span className="max-w-full truncate">
                                    <LabelBadge label={savingsGoal.label} />
                                </span>
                            )}
                            {/* A one-off goal names its account in the summary. */}
                            {savingsGoal.kind === 'monthly' &&
                                autoTagAccount &&
                                !archived && (
                                    <Badge
                                        variant="outline"
                                        className="max-w-full gap-1"
                                    >
                                        <Wand2 className="size-3 shrink-0" />
                                        <span className="truncate">
                                            {__(
                                                'Auto-tags transfers into :account',
                                                {
                                                    account:
                                                        autoTagAccount.name,
                                                },
                                            )}
                                        </span>
                                    </Badge>
                                )}
                            {savingsGoal.kind === 'monthly' && (
                                <span>
                                    {__('Since :month', {
                                        month: formatMonthYear(
                                            new Date(savingsGoal.created_at),
                                            locale,
                                        ),
                                    })}
                                </span>
                            )}
                            {savingsGoal.target_date && (
                                <span>
                                    {__('Target :date', {
                                        date: formatDate(
                                            savingsGoal.target_date,
                                            'MMM d, yyyy',
                                            locale,
                                        ),
                                    })}
                                </span>
                            )}
                        </div>
                    }
                    actions={
                        <>
                            {/* Linking would change a frozen amount, so it goes
                            away with the rest of the editing. */}
                            {!archived && (
                                <>
                                    {savingsGoal.kind === 'one_off' && (
                                        <Button
                                            variant="outline"
                                            disabled={isEditLocked}
                                            onClick={() =>
                                                setCountingOpen(true)
                                            }
                                        >
                                            <SlidersHorizontal />
                                            {__('Change how we count')}
                                        </Button>
                                    )}
                                    <Button
                                        disabled={isEditLocked}
                                        onClick={() => setLinkOpen(true)}
                                    >
                                        {__('Link transactions')}
                                    </Button>
                                    <Button
                                        variant="outline"
                                        disabled={isEditLocked}
                                        onClick={() => setEditOpen(true)}
                                    >
                                        {__('Edit')}
                                    </Button>
                                    <Button
                                        variant="outline"
                                        disabled={isReadOnly}
                                        onClick={() => setArchiveOpen(true)}
                                    >
                                        {__('Archive')}
                                    </Button>
                                </>
                            )}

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
                                    <DropdownMenuItem
                                        disabled={isReadOnly}
                                        onClick={() => setDeleteOpen(true)}
                                        variant="destructive"
                                    >
                                        {__('Delete goal')}
                                    </DropdownMenuItem>
                                </DropdownMenuContent>
                            </DropdownMenu>
                        </>
                    }
                />

                {monthly ? (
                    <MonthlySavingsGoalView
                        savingsGoal={savingsGoal}
                        monthly={monthly}
                        archived={archived}
                        transactions={transactions}
                        categories={categories}
                        accounts={accounts}
                        banks={banks}
                        labels={labels}
                        currencyCode={currencyCode}
                    />
                ) : (
                    stats && (
                        <OneOffGoalBody
                            savingsGoal={savingsGoal}
                            autoTagAccount={autoTagAccount}
                            stats={stats}
                            transactions={transactions}
                            categories={categories}
                            accounts={accounts}
                            banks={banks}
                            labels={labels}
                            currencyCode={currencyCode}
                        />
                    )
                )}
            </div>

            <LinkTransactionsDialog
                savingsGoal={savingsGoal}
                transactions={transactions}
                recentTransactions={recentTransactions}
                recentPageSize={recentPageSize}
                currencyCode={currencyCode}
                open={linkOpen}
                onOpenChange={setLinkOpen}
            />

            {savingsGoal.kind === 'one_off' && !archived && (
                <ChangeCountingDialog
                    savingsGoal={savingsGoal}
                    currencyCode={currencyCode}
                    savingsAccounts={autoTagAccounts}
                    open={countingOpen}
                    onOpenChange={setCountingOpen}
                />
            )}

            <ArchiveSavingsGoalDialog
                savingsGoal={savingsGoal}
                open={archiveOpen}
                onOpenChange={setArchiveOpen}
            />

            <EditSavingsGoalDialog
                savingsGoal={savingsGoal}
                currencyCode={currencyCode}
                open={editOpen}
                onOpenChange={setEditOpen}
            />

            <DeleteSavingsGoalDialog
                savingsGoal={savingsGoal}
                open={deleteOpen}
                onOpenChange={setDeleteOpen}
                redirectTo={index().url}
            />
        </AppSidebarLayout>
    );
}

/**
 * A one-off goal's progress towards its total: the figures, the projection
 * chart and every tagged transaction.
 */
function OneOffGoalBody({
    savingsGoal,
    autoTagAccount,
    stats,
    transactions,
    categories,
    accounts,
    banks,
    labels,
    currencyCode,
}: {
    savingsGoal: SavingsGoal;
    /** The savings account the goal counts from, if any. */
    autoTagAccount?: Account;
    stats: SavingsGoalStats;
    transactions: ServerTransaction[];
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    currencyCode: string;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const statusColor = stats.status
        ? getSavingsGoalStatusColor(stats.status)
        : 'text-muted-foreground';
    const isStarting = stats.status === 'starting';

    return (
        <>
            <Card>
                <CardHeader>
                    <CardTitle className="flex items-center justify-between">
                        <span>
                            <AmountDisplay
                                amountInCents={stats.saved}
                                currencyCode={currencyCode}
                            />{' '}
                            <span className="text-base font-normal text-muted-foreground">
                                {__('of')}{' '}
                                <AmountDisplay
                                    amountInCents={stats.target}
                                    currencyCode={currencyCode}
                                />
                            </span>
                        </span>
                        {stats.status && (
                            <Badge variant="outline" className={statusColor}>
                                {getSavingsGoalStatusLabel(stats.status)}
                            </Badge>
                        )}
                    </CardTitle>
                </CardHeader>
                <CardContent className="space-y-4">
                    {savingsGoal.initial_amount > 0 && (
                        <p className="text-sm text-muted-foreground">
                            {__('Includes :amount you had already saved.', {
                                amount: formatAmount(
                                    savingsGoal.initial_amount,
                                    currencyCode,
                                ),
                            })}
                        </p>
                    )}
                    <div className="flex items-center gap-3">
                        <Progress
                            value={Math.min(Math.max(stats.percentage, 0), 100)}
                            className="h-2 flex-1"
                        />
                        <span className="text-sm font-medium tabular-nums">
                            {Math.max(0, Math.round(stats.percentage))}%
                        </span>
                    </div>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                        <StatTile size="sm">
                            <StatTileLabel>{__('Counting from')}</StatTileLabel>
                            <StatTileValue className="flex items-center gap-1.5 font-medium">
                                {autoTagAccount ? (
                                    <>
                                        <Landmark className="size-4 shrink-0 text-muted-foreground" />
                                        <span className="truncate">
                                            {autoTagAccount.bank
                                                ? `${autoTagAccount.name} · ${autoTagAccount.bank.name}`
                                                : autoTagAccount.name}
                                        </span>
                                    </>
                                ) : (
                                    <>
                                        <Tag className="size-4 shrink-0 text-muted-foreground" />
                                        <span className="truncate">
                                            {__(
                                                'Transactions tagged “:label”',
                                                {
                                                    label:
                                                        savingsGoal.label
                                                            ?.name ??
                                                        savingsGoal.name,
                                                },
                                            )}
                                        </span>
                                    </>
                                )}
                            </StatTileValue>
                        </StatTile>
                        {stats.required_per_month !== null &&
                            stats.required_per_month > 0 && (
                                <StatTile size="sm">
                                    <StatTileLabel>
                                        {__('Save each month')}
                                    </StatTileLabel>
                                    <StatTileValue>
                                        <AmountDisplay
                                            amountInCents={
                                                stats.required_per_month
                                            }
                                            currencyCode={currencyCode}
                                        />
                                    </StatTileValue>
                                </StatTile>
                            )}
                        {isStarting && stats.first_check ? (
                            <StatTile size="sm">
                                <StatTileLabel>
                                    {__('First check')}
                                </StatTileLabel>
                                <StatTileValue>
                                    {formatDate(
                                        stats.first_check,
                                        'MMM d, yyyy',
                                        locale,
                                    )}
                                </StatTileValue>
                            </StatTile>
                        ) : (
                            savingsGoal.target_date &&
                            stats.estimated_date && (
                                <StatTile size="sm">
                                    <StatTileLabel>
                                        {__('Estimated completion')}
                                    </StatTileLabel>
                                    <StatTileValue>
                                        {formatDate(
                                            stats.estimated_date,
                                            'MMM d, yyyy',
                                            locale,
                                        )}
                                    </StatTileValue>
                                </StatTile>
                            )
                        )}
                    </div>
                    {isStarting && (
                        <p className="flex items-start gap-2 rounded-md bg-muted p-3 text-sm text-muted-foreground">
                            <Info className="mt-0.5 size-4 shrink-0" />
                            {__(
                                'We’ll say whether you’re on track after your first month. Until then nothing is late.',
                            )}
                        </p>
                    )}
                </CardContent>
            </Card>

            <SavingsGoalProgressChart
                savingsGoal={savingsGoal}
                stats={stats}
                transactions={transactions}
                currencyCode={currencyCode}
            />

            <TransactionList
                categories={categories}
                accounts={accounts}
                banks={banks}
                labels={labels}
                transactions={transactions}
                pageSize={10}
                showActionsMenu={false}
                maxHeight={600}
                hiddenLabelId={savingsGoal.label_id ?? undefined}
            />
        </>
    );
}
