import {
    index,
    show,
    updateArchived,
} from '@/actions/App/Http/Controllers/AccountController';
import {
    AccountBalanceChart,
    type BalanceDataPoint,
    type ChartComputedData,
} from '@/components/accounts/account-balance-chart';
import { ArchiveAccountDialog } from '@/components/accounts/archive-account-dialog';
import { BalancesModal } from '@/components/accounts/balances-modal';
import { CreditCardStatementCard } from '@/components/accounts/credit-card-statement-card';
import { CreditCardUsageChart } from '@/components/accounts/credit-card-usage-chart';
import {
    EditAccountDialog,
    type EditAccountTab,
    type LoanAccountOption,
} from '@/components/accounts/edit-account-dialog';
import { ImportBalancesDrawer } from '@/components/accounts/import-balances-drawer';
import { RealEstateHeaderActions } from '@/components/accounts/real-estate-header-actions';
import { UpdateBalanceDialog } from '@/components/accounts/update-balance-dialog';
import { BankLogo } from '@/components/bank-logo';
import { AmountTrendIndicator } from '@/components/dashboard/amount-trend-indicator';
import { MobileBackButton } from '@/components/mobile-back-button';
import { MoreOptionsMenu } from '@/components/more-options-menu';
import { PageHeader } from '@/components/page-header';
import { AddTransactionLabel } from '@/components/transactions/add-transaction-button';
import { EditTransactionDialog } from '@/components/transactions/edit-transaction-dialog';
import { TransactionList } from '@/components/transactions/transaction-list';
import { TransactionListSkeleton } from '@/components/transactions/transaction-list-skeleton';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import {
    DropdownMenuItem,
    DropdownMenuSeparator,
} from '@/components/ui/dropdown-menu';
import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import {
    StatTile,
    StatTileDescription,
    StatTileTrend,
    StatTileValue,
} from '@/components/ui/stat-tile';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import { chartRoleColors } from '@/lib/chart-colors';
import { BreadcrumbItem } from '@/types';
import {
    Account,
    Bank,
    formatAccountType,
    formatAreaUnit,
    formatPropertyType,
    isTransactionalAccount,
    supportsInvestedAmount,
    type CreditCardDetail,
    type CreditCardPayment,
    type CreditCardStatement,
    type CreditCardUsage,
    type LoanDetail,
    type RealEstateDetail,
} from '@/types/account';
import { AutomationRule } from '@/types/automation-rule';
import { Category } from '@/types/category';
import { Label as LabelType } from '@/types/label';
import { type Transaction } from '@/types/transaction';
import { formatDateMedium } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Deferred, Head, router } from '@inertiajs/react';
import { Archive, ArchiveRestore, Pencil } from 'lucide-react';
import { useCallback, useMemo, useState } from 'react';
import { Line, LineChart, ResponsiveContainer, Tooltip } from 'recharts';

interface AccountWithDetails extends Account {
    real_estate_detail?: RealEstateDetail;
    available_loan_accounts?: LoanAccountOption[];
    loan_detail?: LoanDetail;
    linked_loan_account?: Account;
    credit_card_detail?: CreditCardDetail | null;
    credit_card_statement?: CreditCardStatement | null;
    credit_card_usage?: CreditCardUsage;
}

interface Props {
    account: AccountWithDetails;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels?: LabelType[];
    automationRules?: AutomationRule[];
    transactions?: Transaction[];
}

/** One empty list for every render, so the chart's memoised work holds. */
const NO_PAYMENTS: CreditCardPayment[] = [];

export default function AccountShow({
    account,
    categories,
    accounts,
    banks,
    labels = [],
    automationRules = [],
    transactions = [],
}: Props) {
    const [editOpen, setEditOpen] = useState(false);
    const [editTab, setEditTab] = useState<EditAccountTab>('account');
    const [archiveOpen, setArchiveOpen] = useState(false);
    const [updateBalanceOpen, setUpdateBalanceOpen] = useState(false);
    const [updateLoanBalanceOpen, setUpdateLoanBalanceOpen] = useState(false);
    const [importBalancesOpen, setImportBalancesOpen] = useState(false);
    const [balancesOpen, setBalancesOpen] = useState(false);
    const [chartRefreshKey, setChartRefreshKey] = useState(0);
    const [createTransactionOpen, setCreateTransactionOpen] = useState(false);
    const [chartComputedData, setChartComputedData] =
        useState<ChartComputedData | null>(null);

    const handleChartDataLoaded = useCallback((data: ChartComputedData) => {
        setChartComputedData(data);
    }, []);

    /** Every edit, from the header or a card, goes through the one dialog. */
    function openEdit(tab: EditAccountTab = 'account') {
        setEditTab(tab);
        setEditOpen(true);
    }

    function handleBalanceUpdated() {
        setChartRefreshKey((prev) => prev + 1);
    }

    function handleAddTransaction() {
        setCreateTransactionOpen(true);
    }

    // A credit card has a limit and what is in use of it instead of a
    // balance: no balance chart and no balance actions.
    const isCreditCard = account.type === 'credit_card';
    const statementPayments = useMemo(
        () =>
            isCreditCard
                ? new Map(
                      (account.credit_card_statement?.payments ?? []).map(
                          (payment) => [payment.transaction_id, payment],
                      ),
                  )
                : undefined,
        [isCreditCard, account.credit_card_statement],
    );

    function handleTransactionCreated() {
        // A credit card's statement estimate is computed on the server from
        // the ledger, so it is refreshed along with it.
        router.reload({
            only: isCreditCard ? ['transactions', 'account'] : ['transactions'],
        });
        handleBalanceUpdated();
    }

    /** Edits and deletes from the list move the card's usage figures too. */
    function handleTransactionsChanged() {
        router.reload({ only: ['account'] });
    }

    const isArchived = !!account.archived_at;

    /**
     * Archiving explains itself first (see ArchiveAccountDialog); unarchiving is
     * a plain restore, so it just goes. Either way the user stays on the account:
     * it drops off the accounts list, so this screen and the archived section
     * at the bottom of the accounts page are the only places left to reach it.
     */
    function handleUnarchive() {
        router.patch(
            updateArchived.url(account.id),
            { archived: false },
            { preserveScroll: true },
        );
    }

    const isConnected = !!account.banking_connection_id;
    const isLoan = account.type === 'loan';
    const isRealEstate = account.type === 'real_estate';
    const realEstateDetail = account.real_estate_detail;
    const loanDetail = account.loan_detail;
    const linkedLoanAccount = account.linked_loan_account;
    const hasLinkedLoan = isRealEstate && !!linkedLoanAccount;

    const archiveMenuItem = isArchived ? (
        <DropdownMenuItem onClick={handleUnarchive}>
            <ArchiveRestore className="size-4" />
            {__('Unarchive account')}
        </DropdownMenuItem>
    ) : (
        <DropdownMenuItem onClick={() => setArchiveOpen(true)}>
            <Archive className="size-4" />
            {__('Archive account')}
        </DropdownMenuItem>
    );

    // Rendered right above the transactions list, so what was just entered can
    // be checked without scrolling back up past the chart. It shows wherever
    // the list does, on transactional accounts only. Connected accounts accept
    // manual transactions too: a sync only inserts rows it has not seen, so
    // they survive.
    const addTransactionButton = (
        <Button
            variant="outline"
            onClick={handleAddTransaction}
            aria-label={__('Add transaction')}
        >
            <AddTransactionLabel />
        </Button>
    );

    const breadcrumbs: BreadcrumbItem[] = [
        {
            title: 'Accounts',
            href: index().url,
        },
        {
            title: account.name,

            href: show.url(account.id),
        },
    ];

    const updateBalanceLabel = isLoan
        ? __('Update owed amount')
        : __('Update balance');

    const importBalancesLabel = isLoan
        ? __('Import owed amounts')
        : __('Import balances');

    const seeBalancesLabel = isLoan
        ? __('See owed amounts')
        : __('See balances');

    return (
        <AppSidebarLayout
            breadcrumbs={breadcrumbs}
            mobileLeading={<MobileBackButton href={index().url} />}
        >
            <Head title={__('Account Details')} />

            <div className="space-y-6 p-6">
                <PageHeader
                    media={
                        account.bank && (
                            <BankLogo
                                src={account.bank.logo}
                                name={account.bank.name}
                                className="size-12"
                                fallback="letter"
                            />
                        )
                    }
                    title={account.name}
                    description={
                        <div className="flex flex-wrap items-center gap-2">
                            <span>
                                {`${account.bank ? `${account.bank.name} · ` : ''}${formatAccountType(account.type)}`}
                            </span>
                            {isArchived && (
                                <Badge variant="secondary">
                                    {__('Archived')}
                                </Badge>
                            )}
                        </div>
                    }
                    actionsClassName={
                        isRealEstate ? 'w-full sm:w-auto' : undefined
                    }
                    actions={
                        isRealEstate ? (
                            <RealEstateHeaderActions
                                hasLinkedLoan={hasLinkedLoan}
                                currentValues={
                                    chartComputedData && {
                                        // No history yet reads as 0: say nothing rather than "Now: 0".
                                        marketValue:
                                            chartComputedData.chartData.length >
                                            0
                                                ? chartComputedData.currentBalance
                                                : null,
                                        mortgageOwed:
                                            chartComputedData.currentMortgageBalance,
                                        currencyCode:
                                            chartComputedData.currencyCode,
                                    }
                                }
                                onUpdateMarketValue={() =>
                                    setUpdateBalanceOpen(true)
                                }
                                onUpdateOwedAmount={() =>
                                    setUpdateLoanBalanceOpen(true)
                                }
                                onSeeMarketValues={() => setBalancesOpen(true)}
                                onImportMarketValues={() =>
                                    setImportBalancesOpen(true)
                                }
                                onEdit={() => openEdit()}
                                archiveMenuItem={archiveMenuItem}
                            />
                        ) : (
                            <ButtonGroup>
                                {!isCreditCard && (
                                    <>
                                        <Button
                                            variant="outline"
                                            onClick={() =>
                                                setUpdateBalanceOpen(true)
                                            }
                                        >
                                            {updateBalanceLabel}
                                        </Button>
                                        <Button
                                            variant="outline"
                                            onClick={() =>
                                                setImportBalancesOpen(true)
                                            }
                                        >
                                            {importBalancesLabel}
                                        </Button>
                                    </>
                                )}
                                <MoreOptionsMenu>
                                    {!isCreditCard && (
                                        <DropdownMenuItem
                                            onClick={() =>
                                                setBalancesOpen(true)
                                            }
                                        >
                                            {seeBalancesLabel}
                                        </DropdownMenuItem>
                                    )}
                                    <DropdownMenuItem
                                        onClick={() => openEdit()}
                                    >
                                        {__('Edit account')}
                                    </DropdownMenuItem>
                                    <DropdownMenuSeparator />
                                    {archiveMenuItem}
                                </MoreOptionsMenu>
                            </ButtonGroup>
                        )
                    }
                />

                {isCreditCard && account.credit_card_usage ? (
                    <CreditCardUsageChart
                        accountId={account.id}
                        currencyCode={account.currency_code}
                        usage={account.credit_card_usage}
                        detail={account.credit_card_detail ?? null}
                        payments={
                            account.credit_card_statement?.payments ??
                            NO_PAYMENTS
                        }
                    />
                ) : (
                    <AccountBalanceChart
                        account={account}
                        refreshKey={chartRefreshKey}
                        onBalanceClick={() => setUpdateBalanceOpen(true)}
                        onDataLoaded={handleChartDataLoaded}
                    />
                )}

                {isRealEstate &&
                    realEstateDetail &&
                    chartComputedData?.hasMortgageData && (
                        <EquitySummaryCards
                            chartData={chartComputedData.chartData}
                            currentBalance={chartComputedData.currentBalance}
                            currentMortgageBalance={
                                chartComputedData.currentMortgageBalance
                            }
                            currencyCode={chartComputedData.currencyCode}
                        />
                    )}

                {supportsInvestedAmount(account) &&
                    chartComputedData?.currentInvestedAmount != null && (
                        <InvestmentSummaryCards
                            chartData={chartComputedData.chartData}
                            currentBalance={chartComputedData.currentBalance}
                            currentInvestedAmount={
                                chartComputedData.currentInvestedAmount
                            }
                            currencyCode={chartComputedData.currencyCode}
                        />
                    )}

                {isRealEstate && realEstateDetail && (
                    <PropertyDetailsCard
                        detail={realEstateDetail}
                        account={account}
                        onEdit={() => openEdit('property')}
                    />
                )}

                {(hasLinkedLoan || isLoan) && (
                    <LoanDetailsCard
                        detail={loanDetail ?? null}
                        account={account}
                        onEdit={() => openEdit('loan')}
                    />
                )}

                {isCreditCard && (
                    <CreditCardStatementCard
                        accountId={account.id}
                        currencyCode={account.currency_code}
                        detail={account.credit_card_detail ?? null}
                        statement={account.credit_card_statement ?? null}
                    />
                )}

                {isTransactionalAccount(account) && (
                    <Deferred
                        data="transactions"
                        fallback={<TransactionListSkeleton />}
                    >
                        <TransactionList
                            categories={categories}
                            accounts={accounts}
                            banks={banks}
                            labels={labels}
                            automationRules={automationRules}
                            accountId={account.id}
                            transactions={transactions}
                            pageSize={50}
                            hideAccountFilter={true}
                            showActionsMenu={false}
                            maxHeight={600}
                            hideColumns={['bank', 'account']}
                            headerActions={addTransactionButton}
                            statementPayments={statementPayments}
                            reload={handleTransactionCreated}
                            onBalanceUpdated={() =>
                                setChartRefreshKey((key) => key + 1)
                            }
                            onTransactionsChanged={
                                isCreditCard
                                    ? handleTransactionsChanged
                                    : undefined
                            }
                        />
                    </Deferred>
                )}
            </div>

            <EditAccountDialog
                account={account}
                open={editOpen}
                onOpenChange={setEditOpen}
                initialTab={editTab}
                redirectTo={show.url(account.id)}
                deleteRedirectTo={isConnected ? undefined : index().url}
            />

            <ArchiveAccountDialog
                account={account}
                open={archiveOpen}
                onOpenChange={setArchiveOpen}
            />

            {!isCreditCard && (
                <UpdateBalanceDialog
                    account={account}
                    open={updateBalanceOpen}
                    onOpenChange={setUpdateBalanceOpen}
                    onSuccess={handleBalanceUpdated}
                />
            )}

            <EditTransactionDialog
                transaction={null}
                categories={categories}
                accounts={accounts}
                banks={banks}
                labels={labels}
                automationRules={automationRules}
                open={createTransactionOpen}
                onOpenChange={setCreateTransactionOpen}
                onSuccess={handleTransactionCreated}
                mode="create"
                initialAccountId={account.id}
                origin="account_page"
            />

            {!isCreditCard && (
                <>
                    <BalancesModal
                        account={account}
                        open={balancesOpen}
                        onOpenChange={setBalancesOpen}
                        onBalanceChange={handleBalanceUpdated}
                    />

                    <ImportBalancesDrawer
                        open={importBalancesOpen}
                        onOpenChange={setImportBalancesOpen}
                        accounts={accounts}
                        account={account}
                        accountId={account.id}
                        onSuccess={handleBalanceUpdated}
                    />
                </>
            )}

            {hasLinkedLoan && (
                <UpdateBalanceDialog
                    account={linkedLoanAccount}
                    open={updateLoanBalanceOpen}
                    onOpenChange={setUpdateLoanBalanceOpen}
                    onSuccess={handleBalanceUpdated}
                />
            )}
        </AppSidebarLayout>
    );
}

type SparklinePoint = { date: string; value: number };

/**
 * A history's first point read against its last, in the shape `SparklineCard`
 * takes. Null when there is nothing to compare against or the start is zero.
 */
function historyTrend(history: SparklinePoint[]) {
    if (history.length < 2) {
        return null;
    }

    const previous = history[0].value;
    const current = history[history.length - 1].value;

    if (previous === 0) {
        return null;
    }

    return { diff: current - previous, previous, current };
}

/**
 * The three series a summary card row draws: what the account is worth, the
 * companion figure recorded beside it (mortgage owed, amount invested) and
 * what is left once the companion comes off the value (equity, gain).
 *
 * @param companionOf reads the companion figure off a point, null where the
 *                    month has none recorded.
 */
function splitHistories(
    chartData: BalanceDataPoint[],
    companionOf: (point: BalanceDataPoint) => number | null | undefined,
): {
    valueHistory: SparklinePoint[];
    companionHistory: SparklinePoint[];
    remainderHistory: SparklinePoint[];
} {
    const recorded = chartData.filter(
        (point) =>
            companionOf(point) !== null && companionOf(point) !== undefined,
    );

    return {
        valueHistory: chartData.map((point) => ({
            date: point.month,
            value: point.value,
        })),
        companionHistory: recorded.map((point) => ({
            date: point.month,
            value: companionOf(point)!,
        })),
        remainderHistory: recorded.map((point) => ({
            date: point.month,
            value: point.value - companionOf(point)!,
        })),
    };
}

interface EquitySummaryCardsProps {
    chartData: BalanceDataPoint[];
    currentBalance: number;
    currentMortgageBalance: number | null;
    currencyCode: string;
}

function EquitySummaryCards({
    chartData,
    currentBalance,
    currentMortgageBalance,
    currencyCode,
}: EquitySummaryCardsProps) {
    const { accountMainLineColor, mortgageLineColor, equityLineColor } =
        chartRoleColors;

    const { valueHistory, companionHistory, remainderHistory } = useMemo(
        () => splitHistories(chartData, (point) => point.mortgage_balance),
        [chartData],
    );

    const equity =
        currentMortgageBalance !== null
            ? currentBalance - currentMortgageBalance
            : null;

    return (
        <div className="grid gap-4 md:grid-cols-3">
            <SparklineCard
                title={__('Market Value')}
                amountInCents={currentBalance}
                currencyCode={currencyCode}
                history={valueHistory}
                lineColor={accountMainLineColor}
                trend={historyTrend(valueHistory)}
            />
            <SparklineCard
                title={__('Mortgage Owed')}
                amountInCents={currentMortgageBalance ?? 0}
                currencyCode={currencyCode}
                history={companionHistory}
                lineColor={mortgageLineColor}
                trend={historyTrend(companionHistory)}
            />
            <SparklineCard
                title={__('Equity')}
                amountInCents={equity ?? 0}
                currencyCode={currencyCode}
                history={remainderHistory}
                lineColor={equityLineColor}
                trend={historyTrend(remainderHistory)}
            />
        </div>
    );
}

interface InvestmentSummaryCardsProps {
    chartData: BalanceDataPoint[];
    currentBalance: number;
    currentInvestedAmount: number;
    currencyCode: string;
}

function InvestmentSummaryCards({
    chartData,
    currentBalance,
    currentInvestedAmount,
    currencyCode,
}: InvestmentSummaryCardsProps) {
    const { accountMainLineColor, accountGainLineColor, equityLineColor } =
        chartRoleColors;

    const { valueHistory, companionHistory, remainderHistory } = useMemo(
        () => splitHistories(chartData, (point) => point.invested_amount),
        [chartData],
    );

    const gain = currentBalance - currentInvestedAmount;
    // Plain return on the money put in, not annualised: annualising needs the
    // date of the first contribution, which is not something we store.
    const gainPercent =
        currentInvestedAmount !== 0
            ? (gain / Math.abs(currentInvestedAmount)) * 100
            : null;

    return (
        <div className="grid gap-4 md:grid-cols-3">
            <SparklineCard
                title={__('Current Value')}
                amountInCents={currentBalance}
                currencyCode={currencyCode}
                history={valueHistory}
                lineColor={accountMainLineColor}
                trend={historyTrend(valueHistory)}
            />
            <SparklineCard
                title={__('Invested')}
                amountInCents={currentInvestedAmount}
                currencyCode={currencyCode}
                history={companionHistory}
                lineColor={accountGainLineColor}
                trend={historyTrend(companionHistory)}
            />
            <SparklineCard
                title={__('Gain')}
                amountInCents={gain}
                currencyCode={currencyCode}
                history={remainderHistory}
                lineColor={equityLineColor}
                trend={null}
                subtitle={
                    gainPercent !== null
                        ? __(':percent% of invested', {
                              percent: `${gainPercent >= 0 ? '+' : ''}${gainPercent.toFixed(1)}`,
                          })
                        : undefined
                }
            />
        </div>
    );
}

function SparklineCard({
    title,
    amountInCents,
    currencyCode,
    history,
    lineColor,
    trend,
    subtitle,
}: {
    title: string;
    amountInCents: number;
    currencyCode: string;
    history: Array<{ date: string; value: number }>;
    lineColor: string;
    trend: { diff: number; previous: number; current: number } | null;
    subtitle?: string;
}) {
    return (
        <Card>
            <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
                <CardTitle className="text-sm font-medium">{title}</CardTitle>
            </CardHeader>
            <CardContent>
                <div className="flex items-center justify-between gap-6">
                    <StatTile size="lg">
                        <StatTileValue className="py-1">
                            <AmountDisplay
                                amountInCents={amountInCents}
                                currencyCode={currencyCode}
                                minimumFractionDigits={0}
                                maximumFractionDigits={0}
                            />
                        </StatTileValue>
                        {trend && (
                            <StatTileTrend>
                                <AmountTrendIndicator
                                    isPositive={trend.diff >= 0}
                                    trend={Math.abs(trend.diff)}
                                    label={__('vs start')}
                                    previousAmount={trend.previous}
                                    currentAmount={trend.current}
                                    tooltipSide="bottom"
                                    currencyCode={currencyCode}
                                />
                            </StatTileTrend>
                        )}
                        {subtitle && (
                            <StatTileDescription>
                                {subtitle}
                            </StatTileDescription>
                        )}
                    </StatTile>
                    {history.length > 1 && (
                        <div className="h-[70px] w-full max-w-[250px] flex-1">
                            <ResponsiveContainer
                                width="100%"
                                height="100%"
                                initialDimension={{ width: 1, height: 1 }}
                            >
                                <LineChart data={history}>
                                    <Tooltip
                                        content={({ active, payload }) => {
                                            if (!active || !payload?.length)
                                                return null;
                                            const data = payload[0].payload as {
                                                date: string;
                                                value: number;
                                            };
                                            return (
                                                <div className="rounded-lg border border-border/50 bg-background px-2.5 py-1.5 text-xs shadow-xl">
                                                    <p className="mb-1 text-muted-foreground">
                                                        {data.date}
                                                    </p>
                                                    <p className="font-mono font-medium text-foreground tabular-nums">
                                                        <AmountDisplay
                                                            amountInCents={
                                                                data.value
                                                            }
                                                            currencyCode={
                                                                currencyCode
                                                            }
                                                            minimumFractionDigits={
                                                                0
                                                            }
                                                            maximumFractionDigits={
                                                                0
                                                            }
                                                        />
                                                    </p>
                                                </div>
                                            );
                                        }}
                                    />
                                    <Line
                                        type="monotone"
                                        dataKey="value"
                                        stroke={lineColor}
                                        strokeWidth={2}
                                        dot={false}
                                    />
                                </LineChart>
                            </ResponsiveContainer>
                        </div>
                    )}
                </div>
            </CardContent>
        </Card>
    );
}

function PropertyDetailsCard({
    detail,
    account,
    onEdit,
}: {
    detail: RealEstateDetail;
    account: AccountWithDetails;
    onEdit: () => void;
}) {
    const linkedLoan = detail.linked_loan_account;

    return (
        <Card>
            <CardHeader className="flex flex-row items-center justify-between">
                <CardTitle>{__('Property Details')}</CardTitle>
                <Button variant="ghost" size="sm" onClick={onEdit}>
                    <Pencil className="mr-1 h-3.5 w-3.5" />
                    {__('Edit')}
                </Button>
            </CardHeader>
            <CardContent>
                <dl className="grid gap-4 sm:grid-cols-2">
                    <div>
                        <dt className="text-sm text-muted-foreground">
                            {__('Property Type')}
                        </dt>
                        <dd className="font-medium">
                            {formatPropertyType(detail.property_type)}
                        </dd>
                    </div>

                    {detail.address && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Address')}
                            </dt>
                            <dd className="font-medium">{detail.address}</dd>
                        </div>
                    )}

                    {detail.purchase_price !== null && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Purchase Price')}
                            </dt>
                            <dd className="font-medium">
                                <AmountDisplay
                                    amountInCents={detail.purchase_price}
                                    currencyCode={account.currency_code}
                                />
                            </dd>
                        </div>
                    )}

                    {detail.purchase_date && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Purchase Date')}
                            </dt>
                            <dd className="font-medium">
                                {formatDateMedium(detail.purchase_date)}
                            </dd>
                        </div>
                    )}

                    {detail.area_value && detail.area_unit && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Area')}
                            </dt>
                            <dd className="font-medium">
                                {detail.area_value}{' '}
                                {formatAreaUnit(detail.area_unit)}
                            </dd>
                        </div>
                    )}

                    {linkedLoan && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Linked Mortgage / Loan')}
                            </dt>
                            <dd className="font-medium">
                                <a
                                    href={show.url(linkedLoan.id)}
                                    className="text-primary underline-offset-4 hover:underline"
                                >
                                    {linkedLoan.name}
                                    {linkedLoan.bank
                                        ? ` (${linkedLoan.bank.name})`
                                        : ''}
                                </a>
                            </dd>
                        </div>
                    )}

                    {detail.revaluation_percentage != null && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Annual Revaluation')}
                            </dt>
                            <dd className="font-medium">
                                {Number(detail.revaluation_percentage) > 0
                                    ? '+'
                                    : ''}
                                {detail.revaluation_percentage}%{__('/year')}
                            </dd>
                        </div>
                    )}
                </dl>

                {detail.notes && (
                    <div className="mt-4 border-t pt-4">
                        <dt className="text-sm text-muted-foreground">
                            {__('Notes')}
                        </dt>
                        <dd className="mt-1 text-sm whitespace-pre-wrap">
                            {detail.notes}
                        </dd>
                    </div>
                )}
            </CardContent>
        </Card>
    );
}

function LoanDetailsCard({
    detail,
    account,
    onEdit,
}: {
    detail: LoanDetail | null;
    account: AccountWithDetails;
    onEdit: () => void;
}) {
    if (!detail) {
        return (
            <Card>
                <CardHeader className="flex flex-row items-center justify-between">
                    <CardTitle>{__('Loan Details')}</CardTitle>
                    <Button variant="ghost" size="sm" onClick={onEdit}>
                        <Pencil className="mr-1 h-3.5 w-3.5" />
                        {__('Add')}
                    </Button>
                </CardHeader>
                <CardContent>
                    <EmptyState size="inline">
                        <EmptyStateDescription>
                            {__(
                                'No loan details yet. Add interest rate, term, and amount to track amortization.',
                            )}
                        </EmptyStateDescription>
                    </EmptyState>
                </CardContent>
            </Card>
        );
    }

    return (
        <Card>
            <CardHeader className="flex flex-row items-center justify-between">
                <CardTitle>{__('Loan Details')}</CardTitle>
                <Button variant="ghost" size="sm" onClick={onEdit}>
                    <Pencil className="mr-1 h-3.5 w-3.5" />
                    {__('Edit')}
                </Button>
            </CardHeader>
            <CardContent>
                <dl className="grid gap-4 sm:grid-cols-2">
                    <div>
                        <dt className="text-sm text-muted-foreground">
                            {__('Annual Interest Rate')}
                        </dt>
                        <dd className="font-medium">
                            {detail.annual_interest_rate}%
                        </dd>
                    </div>

                    <div>
                        <dt className="text-sm text-muted-foreground">
                            {__('Loan Term')}
                        </dt>
                        <dd className="font-medium">
                            {detail.loan_term_months} {__('months')}
                            {detail.loan_term_months >= 12 && (
                                <span className="ml-1 text-sm text-muted-foreground">
                                    ({Math.floor(detail.loan_term_months / 12)}{' '}
                                    {__('years')})
                                </span>
                            )}
                        </dd>
                    </div>

                    <div>
                        <dt className="text-sm text-muted-foreground">
                            {__('Start Date')}
                        </dt>
                        <dd className="font-medium">
                            {formatDateMedium(detail.start_date)}
                        </dd>
                    </div>

                    <div>
                        <dt className="text-sm text-muted-foreground">
                            {__('Original Amount')}
                        </dt>
                        <dd className="font-medium">
                            <AmountDisplay
                                amountInCents={detail.original_amount}
                                currencyCode={account.currency_code}
                            />
                        </dd>
                    </div>

                    {detail.monthly_payment !== null && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Monthly Payment')}
                            </dt>
                            <dd className="font-medium">
                                <AmountDisplay
                                    amountInCents={detail.monthly_payment}
                                    currencyCode={account.currency_code}
                                />
                            </dd>
                        </div>
                    )}

                    {detail.remaining_months !== null && (
                        <div>
                            <dt className="text-sm text-muted-foreground">
                                {__('Remaining')}
                            </dt>
                            <dd className="font-medium">
                                {detail.remaining_months} {__('months')}
                                {detail.remaining_months >= 12 && (
                                    <span className="ml-1 text-sm text-muted-foreground">
                                        (
                                        {Math.floor(
                                            detail.remaining_months / 12,
                                        )}{' '}
                                        {__('years')})
                                    </span>
                                )}
                            </dd>
                        </div>
                    )}
                </dl>
            </CardContent>
        </Card>
    );
}
