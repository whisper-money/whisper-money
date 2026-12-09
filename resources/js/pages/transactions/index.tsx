import { PageHeader } from '@/components/page-header';
import { SecondOfferRow } from '@/components/subscription/second-offer-row';
import { AiConsentBanner } from '@/components/transactions/ai-consent-banner';
import { RecurringChargesPanel } from '@/components/transactions/recurring-charges-panel';
import { TransactionTable } from '@/components/transactions/transaction-table';
import { useAiCategorizationConsent } from '@/hooks/use-ai-categorization-consent';
import { useLocale } from '@/hooks/use-locale';
import { useIsMobile } from '@/hooks/use-mobile';
import { useSecondOffer } from '@/hooks/use-second-offer';
import {
    useServerTransactionSource,
    type AppliedFilters,
} from '@/hooks/use-server-transaction-source';
import { __ } from '@/utils/i18n';
import { Head, usePage } from '@inertiajs/react';
import { useCallback, useMemo, useState } from 'react';

import { index as transactionsIndex } from '@/actions/App/Http/Controllers/TransactionController';
import { TransactionFilterSummary } from '@/components/transactions/transaction-filter-summary';
import { TransactionsHeaderActions } from '@/components/transactions/transactions-header-actions';
import { useRecurringChargesPanel } from '@/hooks/use-recurring-charges-panel';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import { type CursorPaginatedResponse } from '@/lib/cursor-pagination';
import { isNewSince } from '@/lib/new-transactions';
import { type ServerDayTotal } from '@/lib/transaction-day-groups';
import { describeActiveFilters } from '@/lib/transaction-filter-chips';
import { facetChips } from '@/lib/transaction-filter-facets';
import { hasActiveFilters } from '@/lib/transaction-filter-serialization';
import { type BreadcrumbItem, type SharedData } from '@/types';
import {
    filterTransactionalAccounts,
    type Account,
    type Bank,
} from '@/types/account';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';
import { type ForecastRecurringCharges } from '@/types/forecast';
import { type Label } from '@/types/label';
import {
    type TransactionFilterSummary as FilterSummary,
    type TransactionFilters as Filters,
    type ServerTransaction,
} from '@/types/transaction';

/**
 * The filters in a few words under the phone's summary: the search and each
 * facet as its chip reads. The dates go without saying beside the list they
 * head, and the side ("expenses") is already in the count before them.
 */
function summaryCaption(
    filters: Filters,
    sources: Parameters<typeof facetChips>[1],
): string[] {
    return [
        ...(filters.searchText ? [`“${filters.searchText}”`] : []),
        ...facetChips(filters, sources)
            .filter((chip) => chip.facet !== 'type')
            .map((chip) => chip.value),
    ];
}

const breadcrumbs: BreadcrumbItem[] = [
    {
        title: 'Transactions',
        href: transactionsIndex.url(),
    },
];

interface Props {
    transactions: CursorPaginatedResponse<ServerTransaction>;
    dayTotals: Record<string, ServerDayTotal>;
    /** Deferred, and only sent while a filter is applied. */
    filterSummary?: FilterSummary | null;
    appliedFilters: AppliedFilters;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    automationRules: AutomationRule[];
    hasAiConsent: boolean;
    aiConsentPromptDismissed: boolean;
    lastVisitAt: string | null;
    /**
     * Deferred, and only sent with `features.recurringInTransactions` on:
     * the charges the "Recurring charges" panel lists and the rows it marks.
     */
    recurringCharges?: ForecastRecurringCharges;
}

export default function Transactions({
    transactions: serverTransactions,
    dayTotals: initialDayTotals,
    filterSummary,
    appliedFilters,
    categories,
    accounts,
    banks,
    labels: initialLabels,
    automationRules,
    hasAiConsent,
    aiConsentPromptDismissed,
    lastVisitAt,
    recurringCharges,
}: Props) {
    const locale = useLocale();
    const isMobile = useIsMobile();
    const { features } = usePage<SharedData>().props;
    const showsRecurring = features.recurringInTransactions === true;
    const recurring = useRecurringChargesPanel(
        recurringCharges,
        showsRecurring,
    );
    const source = useServerTransactionSource({
        transactions: serverTransactions,
        dayTotals: initialDayTotals,
        appliedFilters,
    });
    const { rows: allTransactions, filters } = source;
    const refreshTransactions = source.reload;
    const ai = useAiCategorizationConsent({
        rows: allTransactions,
        refreshRows: refreshTransactions,
        hasAiConsent,
        aiConsentPromptDismissed,
    });
    const secondOffer = useSecondOffer();
    const { backlog: secondOfferBacklog } = secondOffer;

    // Frozen at mount so per-row "new" marks stay stable for the whole visit.
    // The marker is server-side (per user), so it's shared across devices; the
    // controller advances it on load using the newest created_at it served.
    const [lastVisitAtMount] = useState<string | null>(() => lastVisitAt);
    const isNewRow = useCallback(
        (transaction: ServerTransaction) =>
            isNewSince(transaction, lastVisitAtMount),
        [lastVisitAtMount],
    );

    const hasTransactionalAccounts = useMemo(
        () => filterTransactionalAccounts(accounts).length > 0,
        [accounts],
    );

    // The labels come from the table, which knows the ones a dialog created
    // since the page loaded.
    const exportOptionsWith = (labels: Label[]) => ({
        params: source.queryParams,
        loadedIds: allTransactions.map((transaction) => transaction.id),
        hasMore: source.pagination.hasMore,
        filterChips: describeActiveFilters(filters, {
            categories,
            accounts,
            labels,
            locale,
        }),
    });

    return (
        <AppSidebarLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Transactions')} />

            <div className="space-y-6 p-6">
                {/* One child, so the dialogs and the bulk bar it mounts after
                    the table never take part in the spacing above. */}
                <div>
                    <TransactionTable
                        source={source}
                        categories={categories}
                        accounts={accounts}
                        banks={banks}
                        labels={initialLabels}
                        automationRules={automationRules}
                        enableSavedFilters
                        categorizingIds={ai.categorizingIds}
                        isNewRow={isNewRow}
                        markOf={recurring.markOf}
                        rowCellClassName="pt-2.5 pb-2"
                        confirmBulkByTyping
                        announceBulkOutcome
                        renderToolbar={({ labels, clearSelection }) => (
                            // The page's title heads the filters, its actions
                            // beside it: icon buttons on a phone.
                            <PageHeader
                                className="items-center"
                                title={__('Transactions')}
                                actions={
                                    <TransactionsHeaderActions
                                        transactions={allTransactions}
                                        hasTransactionalAccounts={
                                            hasTransactionalAccounts
                                        }
                                        onReEvaluateComplete={() => {
                                            clearSelection();
                                            refreshTransactions();
                                        }}
                                        exportOptions={exportOptionsWith(
                                            labels,
                                        )}
                                        compact={isMobile}
                                        recurring={recurring.headerButton}
                                    />
                                }
                            />
                        )}
                        aboveRows={
                            // Null is the server saying there is no filter
                            // to sum up; while a query is on its way the
                            // card waits for that query's own summary.
                            hasActiveFilters(filters) &&
                            (source.isLoading || filterSummary !== null) ? (
                                <TransactionFilterSummary
                                    summary={
                                        source.isLoading
                                            ? undefined
                                            : (filterSummary ?? undefined)
                                    }
                                    filters={filters}
                                    filterDescription={summaryCaption(filters, {
                                        categories,
                                        accounts,
                                        labels: initialLabels,
                                        locale,
                                    })}
                                />
                            ) : null
                        }
                        topRow={
                            ai.showBanner || secondOfferBacklog ? (
                                <div className="divide-y">
                                    {ai.showBanner && (
                                        <AiConsentBanner
                                            isSaving={ai.isSaving}
                                            onEnable={ai.enable}
                                            onDismiss={ai.dismiss}
                                        />
                                    )}
                                    {secondOfferBacklog && (
                                        <SecondOfferRow
                                            offer={secondOffer}
                                            backlog={secondOfferBacklog}
                                        />
                                    )}
                                </div>
                            ) : null
                        }
                    />
                </div>
            </div>

            {showsRecurring && (
                <RecurringChargesPanel
                    open={recurring.open}
                    onOpenChange={recurring.onOpenChange}
                    recurringCharges={recurringCharges}
                    highlightedKey={recurring.highlightedKey}
                    newKeys={recurring.newKeys}
                />
            )}
        </AppSidebarLayout>
    );
}
