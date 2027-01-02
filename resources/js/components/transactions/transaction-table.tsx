import { BulkActionsBar } from '@/components/transactions/bulk-actions-bar';
import { ResponsiveTransactionTable } from '@/components/transactions/responsive-transaction-table';
import { type DisplayRow } from '@/components/transactions/transaction-base-columns';
import { createTransactionColumns } from '@/components/transactions/transaction-columns';
import { TransactionDeleteDialogs } from '@/components/transactions/transaction-delete-dialogs';
import { TransactionFilters as TransactionFiltersComponent } from '@/components/transactions/transaction-filters';
import { TransactionListSkeleton } from '@/components/transactions/transaction-list-skeleton';
import { TransactionRowDialogs } from '@/components/transactions/transaction-row-dialogs';
import { TransactionTableRow } from '@/components/transactions/transaction-table-row';
import { Button } from '@/components/ui/button';
import { DataTablePagination } from '@/components/ui/data-table-pagination';
import { DataTableViewOptions } from '@/components/ui/data-table-view-options';
import { Spinner } from '@/components/ui/spinner';
import { useIsMobile } from '@/hooks/use-mobile';
import { useMobileSelectionMode } from '@/hooks/use-mobile-selection-mode';
import { useReadOnly } from '@/hooks/use-read-only';
import { useStoredColumnVisibility } from '@/hooks/use-stored-column-visibility';
import { useTransactionBulkActions } from '@/hooks/use-transaction-bulk-actions';
import { useTransactionRowEditing } from '@/hooks/use-transaction-row-editing';
import { PHONE_INSET } from '@/lib/compact-list-style';
import { type AppRow, appTableOptions } from '@/lib/table-features';
import { type RecurringPanel } from '@/lib/transaction-row-actions';
import {
    type Account,
    type Bank,
    type CreditCardPayment,
} from '@/types/account';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import {
    type TransactionTablePagination,
    type TransactionTableSource,
} from '@/types/transaction-table-source';
import { type UUID } from '@/types/uuid';
import { __ } from '@/utils/i18n';
import {
    type ColumnFiltersState,
    type RowSelectionState,
    useTable,
} from '@tanstack/react-table';
import { type VirtualItem, type Virtualizer } from '@tanstack/react-virtual';
import {
    type ReactNode,
    type SetStateAction,
    useCallback,
    useEffect,
    useMemo,
    useRef,
    useState,
} from 'react';
import { createPortal } from 'react-dom';

const NO_HIDDEN_COLUMNS: string[] = [];

/** What the toolbar beside the filters can reach of the table. */
export interface TransactionTableToolbar {
    /**
     * The picker for the table's columns, for the page to place on a phone.
     * Null on desktop, where it closes the filters' toolbar.
     */
    columnPicker: ReactNode;
    /** The labels, including any a dialog created since the page loaded. */
    labels: Label[];
    clearSelection: () => void;
}

interface TransactionTableProps {
    source: TransactionTableSource;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    automationRules: AutomationRule[];
    /**
     * The page's row over the filters: menus, export, the column picker on a
     * phone. /transactions puts its title and actions there on desktop.
     */
    renderToolbar?: (toolbar: TransactionTableToolbar) => ReactNode;
    /**
     * Leave the filters row out, its column picker with it, for a list that
     * shows a fixed set of rows (a dashboard widget's).
     */
    hideFilters?: boolean;
    /** How each row reads, apart from what it holds (and every action gets). */
    displayRow?: DisplayRow;
    /** A short tag after a row's description, or nothing. */
    badgeOf?: (transaction: ServerTransaction) => string | null | undefined;
    /**
     * Something to click right after a row's description (an icon button),
     * or nothing.
     */
    markOf?: (transaction: ServerTransaction) => ReactNode;
    /** The page's recurring charges panel, for the row menus to open it. */
    recurringPanel?: RecurringPanel;
    /** False leaves every day header without its total. Default true. */
    showDayTotals?: boolean;
    /** See `useTransactionRowEditing`: the row a dialog opens on. */
    resolveRow?: (transaction: ServerTransaction) => Promise<ServerTransaction>;
    /** Told how many rows are ticked whenever they are (not when a new query drops them). */
    onSelectionChange?: (selectedCount: number) => void;
    /**
     * Draw the bulk actions bar in the page's layout rather than in place,
     * for a table inside an element that contains fixed descendants (a
     * dashboard widget's `contain: paint`).
     */
    portalBulkActionsBar?: boolean;
    /** Draw no frame of its own: the card it sits in is the frame. */
    frameless?: boolean;
    /** Keep the column picker's text on narrow screens. */
    showColumnPickerTextOnMobile?: boolean;
    hideAccountFilter?: boolean;
    enableSavedFilters?: boolean;
    /** Columns this page never shows, whatever the saved choice. */
    hideColumns?: string[];
    /** A label every listed transaction already carries; hidden from the rows. */
    hiddenLabelId?: UUID;
    /** Credit card repayments by transaction id, with the statement each pays. */
    statementPayments?: Map<string, CreditCardPayment>;
    /** Rows AI is categorizing right now, drawn with a spinner. */
    categorizingIds?: Set<string>;
    /** Marks a row that arrived since the last visit. */
    isNewRow?: (transaction: ServerTransaction) => boolean;
    /** Added to every cell of the desktop rows. */
    rowCellClassName?: string;
    /** Scrolls inside a box this tall instead of with the window. */
    maxHeight?: number;
    /**
     * The table sits inside a card rather than straight in the page's padded
     * content, so on a phone its compact list keeps its plain frame instead of
     * being pulled 16px from the screen's edges.
     */
    framedOnPhone?: boolean;
    /**
     * Between the filters and the rows, outside the list's frame, such as a
     * summary of what the filters match.
     */
    aboveRows?: ReactNode;
    /** Drawn above the first row, such as a banner. */
    topRow?: ReactNode;
    /** Beside "Load more" below the rows. */
    footerActions?: ReactNode;
    /** Make the user type the count before deleting several rows. */
    confirmBulkByTyping?: boolean;
    /** Toast how many rows a bulk edit changed, or that it failed. */
    announceBulkOutcome?: boolean;
    onBalanceUpdated?: () => void;
    /**
     * Called after a transaction is edited or deleted, for pages whose figures
     * are computed from the ledger on the server.
     */
    onTransactionsChanged?: () => void;
}

/**
 * The one transactions table: rows with their menus and dialogs, selection
 * and bulk actions, day headers, the table or the compact list, and the
 * footer, around a source that says where the rows come from.
 */
export function TransactionTable({
    source,
    categories,
    accounts,
    banks,
    labels: initialLabels,
    automationRules,
    renderToolbar,
    hideFilters = false,
    displayRow,
    badgeOf,
    markOf,
    recurringPanel,
    showDayTotals = true,
    resolveRow,
    onSelectionChange,
    portalBulkActionsBar = false,
    frameless = false,
    showColumnPickerTextOnMobile = false,
    hideAccountFilter = false,
    enableSavedFilters = false,
    hideColumns = NO_HIDDEN_COLUMNS,
    hiddenLabelId,
    statementPayments,
    categorizingIds,
    isNewRow,
    rowCellClassName,
    maxHeight,
    framedOnPhone = false,
    aboveRows,
    topRow,
    footerActions,
    confirmBulkByTyping = false,
    announceBulkOutcome = false,
    onBalanceUpdated,
    onTransactionsChanged,
}: TransactionTableProps) {
    const isMobile = useIsMobile();
    const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([]);
    const [columnVisibility, setColumnVisibility] = useStoredColumnVisibility();
    const [tickedRows, setRowSelectionState] = useState<RowSelectionState>({});
    // Fresh rows may come without one that was ticked, and no action may reach
    // a row nobody can see.
    const rowSelection = useMemo(() => {
        const ticked = Object.entries(tickedRows);

        if (ticked.length === 0) {
            return tickedRows;
        }

        const held = new Set(source.heldRows.map(({ id }) => String(id)));

        return Object.fromEntries(ticked.filter(([id]) => held.has(id)));
    }, [tickedRows, source.heldRows]);
    // Told at once, in the same event, so a page that keeps one selection
    // across tables (a dashboard's widgets) drops the other one in the same
    // render rather than drawing two bulk bars for a frame.
    const setRowSelection = useCallback(
        (update: SetStateAction<RowSelectionState>) => {
            const next =
                typeof update === 'function' ? update(rowSelection) : update;

            setRowSelectionState(next);
            onSelectionChange?.(Object.keys(next).length);
        },
        [rowSelection, onSelectionChange],
    );

    const editing = useTransactionRowEditing({
        initialLabels,
        setRows: source.setRows,
        onRowUpdated: onTransactionsChanged,
        resolveRow,
        recurringPanel,
    });
    const {
        labels,
        handleLabelCreated,
        rowActions,
        updateTransaction,
        handleCategorized,
    } = editing;

    const bulk = useTransactionBulkActions({
        rows: source.heldRows,
        setRows: source.setRows,
        rowSelection,
        setRowSelection,
        categories,
        labels,
        accounts,
        editing,
        matchingFilters: source.matchingFilters,
        onServerChanged: source.refreshRows,
        announceOutcome: announceBulkOutcome,
        onBalanceUpdated,
        onTransactionsChanged,
    });
    const { selectOnlyVisible } = bulk;

    // A new query replaces the rows, so nothing stays ticked across it.
    const [seenQueryKey, setSeenQueryKey] = useState(source.queryKey);

    if (source.queryKey !== seenQueryKey) {
        setSeenQueryKey(source.queryKey);
        setRowSelectionState({});
        selectOnlyVisible();
    }

    const selectionMode = useMobileSelectionMode({
        rowSelection,
        setRowSelection,
        rows: source.rows,
        onClear: selectOnlyVisible,
    });

    const columns = useMemo(() => {
        const allColumns = createTransactionColumns({
            categories,
            accounts,
            banks,
            labels,
            ...rowActions,
            onUpdate: updateTransaction,
            onCategorized: handleCategorized,
            hiddenLabelId,
            statementPayments,
            categorizingIds,
            displayRow,
            badgeOf,
            markOf,
        });

        if (hideColumns.length === 0) {
            return allColumns;
        }

        return allColumns.filter((column) => {
            const columnId =
                'accessorKey' in column ? column.accessorKey : column.id;
            return !hideColumns.includes(columnId as string);
        });
    }, [
        accounts,
        banks,
        categories,
        labels,
        rowActions,
        updateTransaction,
        handleCategorized,
        hideColumns,
        hiddenLabelId,
        statementPayments,
        categorizingIds,
        displayRow,
        badgeOf,
        markOf,
    ]);

    const table = useTable({
        ...appTableOptions,
        data: source.rows,
        columns,
        onColumnFiltersChange: setColumnFilters,
        getRowId: (row) => row.id.toString(),
        onColumnVisibilityChange: setColumnVisibility,
        onRowSelectionChange: setRowSelection,
        enableRowSelection: true,
        state: {
            columnFilters,
            columnVisibility,
            rowSelection,
        },
    });

    const renderTransactionRow = useCallback(
        (
            row: AppRow<ServerTransaction>,
            virtualRow: VirtualItem,
            rowVirtualizer: Virtualizer<HTMLDivElement, Element>,
        ) => (
            <TransactionTableRow
                key={row.id}
                row={row}
                virtualRow={virtualRow}
                rowVirtualizer={rowVirtualizer}
                isNew={isNewRow?.(row.original) ?? false}
                cellClassName={rowCellClassName}
                {...rowActions}
            />
        ),
        [rowActions, isNewRow, rowCellClassName],
    );

    const clearSelection = useCallback(
        () => setRowSelection({}),
        [setRowSelection],
    );

    const bulkActionsBar = (
        <BulkActionsBar
            {...bulk.barProps}
            categories={categories}
            labels={labels}
            onLabelCreated={handleLabelCreated}
            onClear={selectionMode.clear}
            selectionMode={selectionMode}
        />
    );

    return (
        <>
            <div className="space-y-4">
                {/* On a phone the filters line up with the inset list. */}
                {!hideFilters && (
                    <div className={framedOnPhone ? undefined : PHONE_INSET}>
                        <TransactionFiltersComponent
                            filters={source.filters}
                            onFiltersChange={source.onFiltersChange}
                            categories={categories}
                            labels={labels}
                            accounts={accounts}
                            hideAccountFilter={hideAccountFilter}
                            enableSavedFilters={enableSavedFilters}
                            countMatching={source.countMatching}
                            actions={renderToolbar?.({
                                columnPicker: isMobile ? (
                                    <DataTableViewOptions
                                        table={table}
                                        hideColumnTextOnMobile={
                                            !showColumnPickerTextOnMobile
                                        }
                                    />
                                ) : null,
                                labels,
                                clearSelection,
                            })}
                            trailing={
                                isMobile ? null : (
                                    <DataTableViewOptions
                                        table={table}
                                        iconOnly
                                    />
                                )
                            }
                        />
                    </div>
                )}

                {aboveRows}

                {source.isLoading ? (
                    <TransactionListSkeleton framedOnPhone={framedOnPhone} />
                ) : (
                    <>
                        <ResponsiveTransactionTable
                            table={table}
                            columns={columns}
                            emptyMessage={__('No transactions found.')}
                            renderRow={renderTransactionRow}
                            maxHeight={maxHeight}
                            rowSelection={rowSelection}
                            daySummaryOf={source.daySummaryOf}
                            selectionMode={selectionMode.forRows}
                            listRow={{
                                categories,
                                labels,
                                categorizingIds,
                                hiddenLabelId,
                                statementPayments,
                                displayRow,
                                badgeOf,
                                markOf,
                            }}
                            rowActions={rowActions}
                            topRow={topRow}
                            framedOnPhone={framedOnPhone}
                            showDayTotals={showDayTotals}
                            frameless={frameless}
                        />

                        <div className={frameless ? 'px-4 pb-3' : undefined}>
                            <TransactionTableFooter
                                pagination={source.pagination}
                                actions={footerActions}
                            />
                        </div>
                    </>
                )}
            </div>

            <TransactionRowDialogs
                editing={editing}
                categories={categories}
                accounts={accounts}
                banks={banks}
                automationRules={automationRules}
                onDuplicated={source.reload}
                onSplitChanged={source.refreshRows}
                onRuleApplied={source.refreshRows ?? source.reload}
            />

            <TransactionDeleteDialogs
                dialog={bulk.deleteDialog}
                confirmBulkByTyping={confirmBulkByTyping}
            />

            {portalBulkActionsBar ? (
                <PageLayoutPortal>{bulkActionsBar}</PageLayoutPortal>
            ) : (
                bulkActionsBar
            )}
        </>
    );
}

/**
 * Renders into the app's sidebar layout (or the body without one), where a
 * fixed element sits on the viewport and still reads the sidebar's state.
 */
function PageLayoutPortal({ children }: { children: ReactNode }) {
    const [target] = useState(() =>
        typeof document === 'undefined'
            ? null
            : (document.querySelector('[data-slot="sidebar-wrapper"]') ??
              document.body),
    );

    return target ? createPortal(children, target) : null;
}

/**
 * How many rows the table shows and the button for more, which loads by
 * itself once scrolled near when the source pages that way.
 */
function TransactionTableFooter({
    pagination,
    actions,
}: {
    pagination: TransactionTablePagination;
    actions?: ReactNode;
}) {
    const { hasMore, loadMore, loadsOnScroll } = pagination;
    const isOutOfReach = useReadOnly() && loadsOnScroll;
    const loadMoreRef = useRef<HTMLDivElement | null>(null);

    useEffect(() => {
        const element = loadMoreRef.current;
        if (!element || !hasMore || !loadsOnScroll) {
            return;
        }

        const observer = new IntersectionObserver(
            (entries) => {
                if (entries[0]?.isIntersecting) {
                    loadMore();
                }
            },
            { rootMargin: '200px' },
        );

        observer.observe(element);
        return () => observer.disconnect();
    }, [hasMore, loadMore, loadsOnScroll]);

    return (
        <DataTablePagination
            displayedCount={pagination.displayedCount}
            rowCountLabel={pagination.rowCountLabel}
        >
            {hasMore && (
                <div ref={loadMoreRef}>
                    <Button
                        onClick={loadMore}
                        disabled={pagination.isLoadingMore || isOutOfReach}
                        variant="outline"
                    >
                        {pagination.isLoadingMore ? (
                            <>
                                <Spinner />
                                {__('Loading')}
                            </>
                        ) : (
                            <>{__('Load more')}</>
                        )}
                    </Button>
                </div>
            )}
            {actions}
        </DataTablePagination>
    );
}
