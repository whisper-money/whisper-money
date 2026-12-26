import { AiConnectorNotice } from '@/components/dashboard/ai-connector-notice/ai-connector-notice';
import { firstDashboardDescription } from '@/components/dashboard/first-dashboard/first-dashboard-copy';
import { firstDashboardReplacements } from '@/components/dashboard/first-dashboard/first-dashboard-replacements';
import { EstimatesSwapCard } from '@/components/dashboard/first-dashboard/lazy-cards';
import { SetupChecklistCard } from '@/components/dashboard/setup-checklist-card';
import { DashboardLayoutView } from '@/components/dashboard/widgets/dashboard-layout-view';
import {
    SYSTEM_DASHBOARD_LAYOUT,
    type SystemWidgetId,
} from '@/components/dashboard/widgets/registry';
import { PageHeader } from '@/components/page-header';
import { Button } from '@/components/ui/button';
import {
    EmptyState,
    EmptyStateContent,
    EmptyStateDescription,
    EmptyStateHeader,
    EmptyStateMedia,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { useLocale } from '@/hooks/use-locale';
import { useReadOnly } from '@/hooks/use-read-only';
import {
    useSetupCardCompletedEvent,
    useSetupCardViewedEvent,
} from '@/hooks/use-setup-checklist-telemetry';
import {
    type DashboardProps,
    type SelectedDashboard,
    type WidgetDefinitionSummary,
} from '@/types/dashboard';
import { __ } from '@/utils/i18n';
import { SafeModeNotice } from '@/widgets/runtime/safe-mode-notice';
import { Link } from '@inertiajs/react';
import { Check, LayoutGrid, Pencil } from 'lucide-react';
import { type ReactNode, useMemo, useState } from 'react';
import { AddWidgetMenu } from './add-widget-menu';
import { AiDashboardGuideDialog } from './ai-dashboard-guide-dialog';
import { dashboardActions } from './dashboard-actions';
import { DashboardGrid, EditableDashboardGrid } from './dashboard-grid';
import { DashboardNameDialog } from './dashboard-name-dialog';
import { DashboardPicker } from './dashboard-picker';
import {
    missingSystemWidgets,
    missingUserWidgets,
    type PlacedWidget,
    placedWidgets,
} from './grid-layout';
import { systemDashboardName } from './labels';
import { LockedDashboard } from './locked-dashboard';
import { ManageDashboardsDialog } from './manage-dashboards-dialog';
import {
    customDashboardPlansUrl,
    StandardPlanDialog,
} from './standard-plan-notice';
import { useUserWidgetSlots } from './use-user-widget-slots';

interface Props {
    data: DashboardProps;
    /** The page's title and description, drawn as its PageHeader. */
    title: string;
    description: string;
    /** Drawn between the header and the widgets, as on the system dashboard. */
    notice: ReactNode;
}

/**
 * The dashboard page with the user's own dashboards: a picker in the page
 * header's actions, and the selected dashboard drawn on the 12-column grid.
 * The system dashboard keeps its fixed, read-only layout.
 */
export function CustomDashboardsView({
    data,
    title,
    description,
    notice,
}: Props) {
    const { auth } = data;
    const selected = data.selectedDashboard;
    const locale = useLocale();
    // Only the system dashboard knows the estimate-only and balance-only
    // states: a dashboard of the user's own draws what they put on it.
    const firstState =
        selected === null ? (data.firstDashboardState ?? null) : null;
    const canManage = !auth.isSharedAccount;
    const canEdit = canManage && auth.hasProPlan;
    useSetupCardViewedEvent(
        selected === null ? data.setupChecklist : null,
        auth.user.id,
    );
    // With only estimates the server sends no checklist because the estimates
    // card has taken its place, not because its steps are done: undefined
    // keeps that absence from being reported as completed.
    useSetupCardCompletedEvent(
        firstState?.state === 'estimates' ? undefined : data.setupChecklist,
        auth.user,
    );

    const isReadOnly = useReadOnly();

    // Edit mode belongs to one dashboard: opening another one reads it.
    const [editingId, setEditingId] = useState<string | null>(null);
    const [creating, setCreating] = useState(false);
    const [upselling, setUpselling] = useState(false);
    const [managing, setManaging] = useState(false);
    const [aiGuideOpen, setAiGuideOpen] = useState(false);

    // The list is deferred; until it lands, the one on screen is all we know.
    const dashboards =
        data.dashboards ??
        (selected
            ? [{ id: selected.id, name: selected.name, position: 0 }]
            : []);

    const isEditing = canEdit && selected !== null && editingId === selected.id;
    const placed = useMemo(
        () => placedWidgets(selected?.widgets ?? [], data.userWidgets),
        [selected?.widgets, data.userWidgets],
    );

    return (
        <>
            <PageHeader
                title={title}
                description={
                    firstState
                        ? firstDashboardDescription(firstState, locale)
                        : description
                }
                actions={
                    <>
                        {/* An empty dashboard offers its own Add widget button. */}
                        {isEditing && placed.length > 0 && (
                            <AddWidgetMenu
                                available={missingSystemWidgets(placed)}
                                onAdd={(widget) =>
                                    dashboardActions.addWidget(
                                        selected.id,
                                        widget,
                                    )
                                }
                                userWidgets={missingUserWidgets(
                                    placed,
                                    data.widgetDefinitions ?? [],
                                )}
                                onAddUserWidget={(definitionId) =>
                                    dashboardActions.addUserWidget(
                                        selected.id,
                                        definitionId,
                                    )
                                }
                            />
                        )}
                        {canEdit && selected !== null && (
                            <Button
                                variant={isEditing ? 'default' : 'outline'}
                                size="sm"
                                disabled={isReadOnly && !isEditing}
                                onClick={() =>
                                    setEditingId(isEditing ? null : selected.id)
                                }
                            >
                                {isEditing ? (
                                    <Check className="size-4" />
                                ) : (
                                    <Pencil className="size-4" />
                                )}
                                {isEditing ? __('Done') : __('Edit')}
                            </Button>
                        )}
                        <DashboardPicker
                            dashboards={dashboards}
                            selectedId={selected?.id ?? null}
                            selectedName={
                                selected?.name ?? systemDashboardName()
                            }
                            defaultId={data.defaultDashboardId}
                            canCreate={canEdit}
                            canManage={canManage}
                            isLoading={data.dashboards === undefined}
                            onCreate={() =>
                                canEdit ? setCreating(true) : setUpselling(true)
                            }
                            onCreateWithAi={() => setAiGuideOpen(true)}
                            onManage={() => setManaging(true)}
                        />
                    </>
                }
            />

            {notice}

            {selected === null ? (
                <>
                    {/* Nothing while it loads: most users have no card, and a
                        placeholder would flash for them on every visit. One
                        nudge at a time: with only estimates, theirs takes the
                        setup card's place (the server sends no checklist). */}
                    {firstState?.state === 'estimates' ? (
                        <EstimatesSwapCard estimates={firstState.estimates} />
                    ) : (
                        data.setupChecklist && (
                            <SetupChecklistCard
                                checklist={data.setupChecklist}
                                canDismiss={!auth.isSharedAccount}
                            />
                        )
                    )}
                    {!firstState &&
                        !data.setupChecklist &&
                        data.aiConnectorNotice && (
                            <AiConnectorNotice
                                notice={data.aiConnectorNotice}
                            />
                        )}
                    <DashboardLayoutView
                        layout={SYSTEM_DASHBOARD_LAYOUT}
                        data={data}
                        replacements={
                            firstState
                                ? firstDashboardReplacements(
                                      firstState,
                                      data.features.cashflow,
                                  )
                                : undefined
                        }
                    />
                </>
            ) : isLocked(data, selected) ? (
                <LockedDashboard dashboard={selected} />
            ) : (
                <UserDashboard
                    dashboard={selected}
                    widgets={placed}
                    data={data}
                    isEditing={isEditing}
                    canEdit={canEdit}
                    onStartEditing={() => setEditingId(selected.id)}
                />
            )}

            <DashboardNameDialog open={creating} onOpenChange={setCreating} />
            <StandardPlanDialog open={upselling} onOpenChange={setUpselling} />
            <AiDashboardGuideDialog
                open={aiGuideOpen}
                onOpenChange={setAiGuideOpen}
                hasPlan={auth.hasProPlan}
            />
            <ManageDashboardsDialog
                open={managing}
                onOpenChange={setManaging}
                dashboards={dashboards}
                defaultId={data.defaultDashboardId}
                canEdit={canEdit}
            />
        </>
    );
}

/**
 * One of the user's dashboards, opened off the paid plan: drawn as
 * placeholders. An empty one has nothing to hide, and says why it cannot be
 * filled.
 */
function isLocked(data: DashboardProps, dashboard: SelectedDashboard): boolean {
    return !data.auth.hasProPlan && dashboard.widgets.length > 0;
}

function UserDashboard({
    dashboard,
    widgets,
    data,
    isEditing,
    canEdit,
    onStartEditing,
}: {
    dashboard: SelectedDashboard;
    widgets: PlacedWidget[];
    data: DashboardProps;
    isEditing: boolean;
    canEdit: boolean;
    onStartEditing: () => void;
}) {
    const { gate, slots, dialogs } = useUserWidgetSlots({
        dashboard,
        placed: widgets,
        data,
        canEdit,
        isEditing,
    });

    if (widgets.length === 0) {
        return (
            <EmptyDashboard
                canEdit={canEdit}
                isSharedAccount={data.auth.isSharedAccount}
                userWidgets={data.widgetDefinitions ?? []}
                onAdd={(widget) => {
                    onStartEditing();
                    dashboardActions.addWidget(dashboard.id, widget);
                }}
                onAddUserWidget={(definitionId) => {
                    onStartEditing();
                    dashboardActions.addUserWidget(dashboard.id, definitionId);
                }}
            />
        );
    }

    return (
        <>
            {gate.mode === 'safe' && (
                <SafeModeNotice reason={gate.reason} onExit={gate.exit} />
            )}
            {dialogs}
            {isEditing ? (
                <EditableDashboardGrid
                    widgets={widgets}
                    data={data}
                    userWidgets={slots}
                    onReorder={(ids) =>
                        dashboardActions.reorderWidgets(
                            dashboard.id,
                            withUndrawnPlacements(ids, dashboard),
                        )
                    }
                    onResize={(id, size) =>
                        dashboardActions.resizeWidget(dashboard.id, id, size)
                    }
                    onRemove={(id) =>
                        dashboardActions.removeWidget(dashboard.id, id)
                    }
                />
            ) : (
                <DashboardGrid
                    widgets={widgets}
                    data={data}
                    userWidgets={slots}
                />
            )}
        </>
    );
}

/**
 * The new order with the placements the page does not draw (a widget that
 * is gone) kept after it, so every placement gets a position of its own.
 */
function withUndrawnPlacements(
    ids: string[],
    dashboard: SelectedDashboard,
): string[] {
    const drawn = new Set(ids);

    return [
        ...ids,
        ...[...dashboard.widgets]
            .sort((a, b) => a.position - b.position)
            .map(({ id }) => id)
            .filter((id) => !drawn.has(id)),
    ];
}

function EmptyDashboard({
    canEdit,
    isSharedAccount,
    userWidgets,
    onAdd,
    onAddUserWidget,
}: {
    canEdit: boolean;
    isSharedAccount: boolean;
    userWidgets: WidgetDefinitionSummary[];
    onAdd: (widget: SystemWidgetId) => void;
    onAddUserWidget: (definitionId: string) => void;
}) {
    return (
        <EmptyState>
            <EmptyStateHeader>
                <EmptyStateMedia>
                    <LayoutGrid />
                </EmptyStateMedia>
                <EmptyStateTitle>
                    {__('This dashboard is empty')}
                </EmptyStateTitle>
                {canEdit && (
                    <EmptyStateDescription>
                        {__(
                            'Add the widgets you want to see here, then drag them into place.',
                        )}
                    </EmptyStateDescription>
                )}
                {!canEdit && !isSharedAccount && (
                    <EmptyStateDescription>
                        {__('Custom dashboards are part of the Standard plan.')}{' '}
                        <Link href={customDashboardPlansUrl()}>
                            {__('See plans')}
                        </Link>
                    </EmptyStateDescription>
                )}
            </EmptyStateHeader>
            {canEdit && (
                <EmptyStateContent>
                    <AddWidgetMenu
                        variant="default"
                        available={missingSystemWidgets([])}
                        onAdd={onAdd}
                        userWidgets={userWidgets}
                        onAddUserWidget={onAddUserWidget}
                    />
                </EmptyStateContent>
            )}
        </EmptyState>
    );
}
