import { type BulkActionsBarProps } from '@/components/transactions/bulk-actions-bar';
import { BulkCategorySelect } from '@/components/transactions/bulk-category-select';
import { BulkLabelSelect } from '@/components/transactions/bulk-label-select';
import { BulkNoteSelect } from '@/components/transactions/bulk-note-select';
import { BulkShareSelect } from '@/components/transactions/bulk-share-select';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { type MobileSelectionMode } from '@/hooks/use-mobile-selection-mode';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import {
    CheckCheck,
    Filter,
    LayoutGrid,
    ListChecks,
    MoreHorizontal,
    StickyNote,
    Tag,
    Trash2,
    Users,
    WandSparkles,
    X,
} from 'lucide-react';
import { useState } from 'react';

interface MobileBulkActionsBarProps extends Omit<
    BulkActionsBarProps,
    'selectionMode'
> {
    selectionMode: MobileSelectionMode;
}

/** A 44px square on the inverted bar, the smallest target a thumb gets. */
const ICON_BUTTON_CLASS =
    'size-11 rounded-xl bg-primary-foreground/10 text-primary-foreground shadow-none hover:bg-primary-foreground/20 focus-visible:ring-primary-foreground/30 aria-expanded:bg-primary-foreground/20';

/**
 * The delete action's red, shifted toward the bar's ink: the bar is inverted
 * (`bg-primary`), so plain `text-destructive` would be too dark on it in light
 * mode and too light on it in dark mode.
 */
export const BAR_DESTRUCTIVE_CLASS =
    'text-[color-mix(in_oklch,var(--destructive),var(--primary-foreground)_35%)]';

const MENU_ITEM_CLASS =
    'h-12 gap-3 rounded-[10px] px-3 text-[15px] focus:bg-primary-foreground/10 focus:text-primary-foreground [&_svg:not([class*=text-])]:text-primary-foreground/70';

/** "1 transaction selected" / ":count transactions selected": the drawers' subtitle. */
function selectedTransactionsLabel(count: number): string {
    return count === 1
        ? __('1 transaction selected')
        : __(':count transactions selected', { count });
}

/**
 * "1 transaction" / ":count transactions": short enough for the bar beside its
 * buttons, where being in selection mode already says they are selected.
 */
function selectedCountLabel(count: number): string {
    return count === 1
        ? __('1 transaction')
        : __(':count transactions', { count });
}

/**
 * The phone's bulk-actions bar: one compact row pinned to the bottom while
 * rows are ticked, with Category and Labels opening their pickers as
 * bottom drawers and the rest behind a ⋯ menu. No keyboard shortcuts here.
 */
export function MobileBulkActionsBar({
    selectionMode,
    selectedCount,
    isSelectingAll = false,
    categories,
    labels = [],
    onCategoryChange,
    onLabelsChange,
    onLabelCreated,
    onShareChange,
    onNotesChange,
    onDelete,
    onReEvaluateRules,
    onSelectAll,
    onSelectOnlyVisible,
    isUpdating = false,
}: MobileBulkActionsBarProps) {
    const [isNoteOpen, setIsNoteOpen] = useState(false);

    if (!selectionMode.isActive) {
        return null;
    }

    const countLabel = isSelectingAll
        ? __('All matching filters')
        : selectedCountLabel(selectedCount);
    const drawerDescription = isSelectingAll
        ? countLabel
        : selectedTransactionsLabel(selectedCount);

    function selectAllMatching() {
        if (!selectionMode.allVisibleSelected) {
            selectionMode.toggleAllVisible();
        }
        onSelectAll?.();
    }

    return (
        <div
            role="toolbar"
            aria-label={__('Selection actions')}
            className="fixed inset-x-3 bottom-[calc(20px+env(safe-area-inset-bottom))] z-50 flex h-[60px] animate-in items-center gap-1 rounded-[18px] bg-primary py-1.5 pr-1.5 pl-4 text-primary-foreground shadow-[0_12px_32px_rgba(0,0,0,0.22)] slide-in-from-bottom-5 fade-in"
            data-test="mobile-bulk-actions-bar"
        >
            <span
                role="status"
                className="min-w-0 flex-1 truncate text-[15px] font-semibold"
                data-testid="bulk-selected-count"
            >
                {countLabel}
            </span>

            <BulkCategorySelect
                categories={categories}
                onCategoryChange={onCategoryChange}
                drawer={{
                    title: __('Change category'),
                    description: drawerDescription,
                }}
                trigger={
                    <Button
                        type="button"
                        disabled={isUpdating}
                        // With "My share" in the bar too, a labelled Category
                        // would squeeze the count to "3 movimie…" at 390px.
                        aria-label={__('Category')}
                        className="h-11 w-11 gap-2 rounded-xl bg-primary-foreground px-0 font-semibold text-primary shadow-none hover:bg-primary-foreground/90 focus-visible:ring-primary-foreground/30"
                        data-testid="bulk-category-trigger"
                    >
                        <LayoutGrid />
                    </Button>
                }
            />

            <BulkLabelSelect
                labels={labels}
                onLabelsChange={onLabelsChange}
                onLabelCreated={onLabelCreated}
                drawer={{
                    title: __('Add labels'),
                    description: drawerDescription,
                }}
                trigger={
                    <Button
                        type="button"
                        size="icon"
                        disabled={isUpdating}
                        aria-label={__('Labels')}
                        className={ICON_BUTTON_CLASS}
                        data-testid="bulk-labels-trigger"
                    >
                        <Tag />
                    </Button>
                }
            />

            <BulkShareSelect
                onShareChange={onShareChange}
                selectedCount={selectedCount}
                isSelectingAll={isSelectingAll}
                drawer={{
                    title: __('My share'),
                    description: drawerDescription,
                }}
                trigger={
                    <Button
                        type="button"
                        size="icon"
                        disabled={isUpdating}
                        aria-label={__('My share')}
                        className={ICON_BUTTON_CLASS}
                        data-testid="bulk-share-trigger"
                    >
                        <Users />
                    </Button>
                }
            />

            <DropdownMenu modal={false}>
                <DropdownMenuTrigger asChild>
                    <Button
                        type="button"
                        size="icon"
                        disabled={isUpdating}
                        aria-label={__('More actions')}
                        className={ICON_BUTTON_CLASS}
                        data-testid="bulk-more-actions"
                    >
                        <MoreHorizontal />
                    </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent
                    side="top"
                    align="end"
                    sideOffset={10}
                    className="w-[264px] rounded-2xl border-0 bg-primary p-1.5 text-primary-foreground shadow-[0_12px_32px_rgba(0,0,0,0.24)]"
                >
                    <DropdownMenuItem
                        className={MENU_ITEM_CLASS}
                        // With every matching row selected, unticking the
                        // loaded ones alone would leave the filter selected.
                        onSelect={() =>
                            isSelectingAll
                                ? selectionMode.clear()
                                : selectionMode.toggleAllVisible()
                        }
                    >
                        <ListChecks />
                        {isSelectingAll || selectionMode.allVisibleSelected
                            ? __('Deselect all')
                            : __('Select all visible')}
                    </DropdownMenuItem>
                    {onSelectAll &&
                        (isSelectingAll ? (
                            <DropdownMenuItem
                                className={MENU_ITEM_CLASS}
                                onSelect={() => onSelectOnlyVisible?.()}
                            >
                                <CheckCheck />
                                {__('Only visible')}
                            </DropdownMenuItem>
                        ) : (
                            <DropdownMenuItem
                                className={MENU_ITEM_CLASS}
                                onSelect={selectAllMatching}
                                data-testid="bulk-select-all"
                            >
                                <Filter />
                                {__('Select all matching filters')}
                            </DropdownMenuItem>
                        ))}
                    <DropdownMenuSeparator className="mx-2 bg-primary-foreground/15" />
                    <DropdownMenuItem
                        className={MENU_ITEM_CLASS}
                        disabled={isUpdating}
                        onSelect={() => setIsNoteOpen(true)}
                        data-testid="bulk-note-trigger"
                    >
                        <StickyNote />
                        {__('Note')}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                        className={MENU_ITEM_CLASS}
                        disabled={isUpdating}
                        onSelect={() => onReEvaluateRules()}
                    >
                        <WandSparkles />
                        {__('Apply rules')}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                        className={cn(
                            MENU_ITEM_CLASS,
                            BAR_DESTRUCTIVE_CLASS,
                            'focus:text-current [&_svg]:!text-current',
                        )}
                        disabled={isUpdating || isSelectingAll}
                        onSelect={() => onDelete()}
                    >
                        <Trash2 />
                        {selectedCount > 0 && !isSelectingAll
                            ? __('Delete :count', { count: selectedCount })
                            : __('Delete')}
                    </DropdownMenuItem>
                    <DropdownMenuSeparator className="mx-2 bg-primary-foreground/15" />
                    <DropdownMenuItem
                        className={MENU_ITEM_CLASS}
                        onSelect={() => selectionMode.clear()}
                    >
                        <X />
                        {__('Clear selection')}
                    </DropdownMenuItem>
                </DropdownMenuContent>
            </DropdownMenu>

            {/* Opened from the ⋯ menu, which unmounts its items as it closes. */}
            <BulkNoteSelect
                onNotesChange={onNotesChange}
                selectedCount={selectedCount}
                isSelectingAll={isSelectingAll}
                isUpdating={isUpdating}
                open={isNoteOpen}
                onOpenChange={setIsNoteOpen}
                drawer={{
                    title: __('Note'),
                    description: drawerDescription,
                }}
            />
        </div>
    );
}
