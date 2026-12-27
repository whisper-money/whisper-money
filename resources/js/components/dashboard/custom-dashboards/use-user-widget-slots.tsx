import { TransactionListSkeleton } from '@/components/transactions/transaction-list-skeleton';
import { usePageRefreshed } from '@/lib/page-refresh';
import { type DashboardProps, type SelectedDashboard } from '@/types/dashboard';
import {
    useUserWidgetsGate,
    type UserWidgetsGate,
} from '@/widgets/runtime/use-user-widgets-gate';
import { type OpenWidgetDialog } from '@/widgets/sdk/gesture';
import { type RenderWidgetTransactionTable } from '@/widgets/sdk/transaction-table-host';
import {
    lazy,
    Suspense,
    useCallback,
    useMemo,
    useState,
    type ReactNode,
} from 'react';
import { dashboardActions } from './dashboard-actions';
import { type UserWidgetSlots } from './dashboard-grid';
import { userWidgetSizeRules, type PlacedWidget } from './grid-layout';
import { useLazyWidgetDataStore } from './use-lazy-widget-data-store';
import { useUserWidgetData } from './use-user-widget-data';
import { useWidgetErrorReporter } from './use-widget-error-reporter';
import { useWidgetStateStore } from './use-widget-state-store';
import { UserWidgetCell } from './user-widget-cell';
import { type WidgetDialogAsk } from './widget-dialogs';

// Its own chunk: the table, its dialogs and bulk actions load with the first
// widget that lists transactions.
const WidgetTransactionTable = lazy(() => import('./widget-transaction-table'));
// Its own chunk too: the dialogs load the first time a widget opens one.
const WidgetDialogs = lazy(() => import('./widget-dialogs'));

/**
 * Everything the grid needs to draw the user widgets of the dashboard on
 * screen: whether they may run (safe mode), their data in one request, their
 * runtime errors stored with them, a cell for each, the transactions table
 * a widget's `<TransactionList>` becomes, the lazy data a widget loads on
 * demand, and the app's dialogs a widget's
 * `wm.open()` opens over the dashboard (`dialogs`, drawn once for the page).
 */
export function useUserWidgetSlots({
    dashboard,
    placed,
    data,
    canEdit,
    isEditing,
}: {
    dashboard: SelectedDashboard;
    placed: PlacedWidget[];
    data: DashboardProps;
    canEdit: boolean;
    isEditing: boolean;
}): {
    gate: UserWidgetsGate;
    slots: UserWidgetSlots;
    dialogs: ReactNode;
} {
    const placementIds = useMemo(
        () => placed.flatMap((item) => (item.kind === 'user' ? [item.id] : [])),
        [placed],
    );
    const gate = useUserWidgetsGate(placementIds);
    const definitions = useMemo(
        () =>
            data.userWidgets === undefined
                ? undefined
                : Object.values(data.userWidgets),
        [data.userWidgets],
    );
    const [refreshToken, setRefreshToken] = useState(0);
    // The lazy data is read for the same range and refreshed with the rest.
    const dataOptions = useMemo(() => ({ refreshToken }), [refreshToken]);
    const widgetData = useUserWidgetData(
        dashboard.id,
        definitions,
        gate.mode === 'run',
        dataOptions,
    );
    const refresh = useCallback(
        () => setRefreshToken((count) => count + 1),
        [],
    );
    usePageRefreshed(refresh);
    // One bulk actions bar on the page: ticking rows in one widget unticks
    // those of another.
    const [selectionOwner, setSelectionOwner] = useState<string | null>(null);
    const handleSelectionChange = useCallback(
        (widgetId: string, hasSelection: boolean) =>
            setSelectionOwner((owner) =>
                hasSelection ? widgetId : owner === widgetId ? null : owner,
            ),
        [],
    );
    // While the dashboard is arranged a widget's rows are only read.
    const transactionTableFor = (
        widgetId: string,
    ): RenderWidgetTransactionTable | undefined =>
        isEditing
            ? undefined
            : (props) => (
                  <Suspense
                      fallback={<TransactionListSkeleton framedOnPhone />}
                  >
                      <WidgetTransactionTable
                          {...props}
                          widgetId={widgetId}
                          selectionOwner={selectionOwner}
                          onSelectionChange={handleSelectionChange}
                          onChanged={refresh}
                      />
                  </Suspense>
              );
    const [dialogAsk, setDialogAsk] = useState<WidgetDialogAsk | null>(null);
    const openDialog = useCallback<OpenWidgetDialog>(
        (request) =>
            setDialogAsk((previous) => ({
                id: (previous?.id ?? 0) + 1,
                request,
            })),
        [],
    );
    const { errors, report } = useWidgetErrorReporter(
        !data.auth.isSharedAccount,
    );
    // Arranging the dashboard writes nothing, and a shared account never does.
    const stateFor = useWidgetStateStore(
        data.userWidgets,
        !isEditing && !data.auth.isSharedAccount,
    );
    // Lazy data is a read like the rest: loaded while arranging the dashboard too.
    const lazyDataFor = useLazyWidgetDataStore(data.userWidgets, dataOptions);

    const slots: UserWidgetSlots = {
        label: (item) => data.userWidgets?.[item.definitionId]?.name ?? '',
        sizes: (item) => {
            const definition = data.userWidgets?.[item.definitionId];

            return definition
                ? userWidgetSizeRules(definition.manifest.size)
                : null;
        },
        render: (item) => (
            <UserWidgetCell
                placement={item}
                definition={data.userWidgets?.[item.definitionId]}
                gate={gate}
                data={widgetData}
                state={stateFor(item.definitionId)}
                lazyData={lazyDataFor(item.definitionId)}
                caughtError={errors[item.definitionId]}
                onError={report}
                canRevert={canEdit}
                isEditing={isEditing}
                renderTransactionTable={transactionTableFor(item.id)}
                // Arranging the dashboard opens nothing.
                openDialog={isEditing ? undefined : openDialog}
                onRemove={
                    canEdit
                        ? () =>
                              dashboardActions.removeWidget(
                                  dashboard.id,
                                  item.id,
                              )
                        : undefined
                }
            />
        ),
    };

    const dialogs = dialogAsk && (
        <Suspense fallback={null}>
            <WidgetDialogs ask={dialogAsk} />
        </Suspense>
    );

    return { gate, slots, dialogs };
}
