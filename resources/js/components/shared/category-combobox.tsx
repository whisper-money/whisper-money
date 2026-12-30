import {
    type PickerDrawer,
    PopoverOrDrawer,
} from '@/components/ui/adaptive-popover';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    CommandInput,
    CommandItem,
    CommandList,
    CommandSeparator,
} from '@/components/ui/command';
import {
    EmptyState,
    EmptyStateDescription,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { TreeSearchCommand } from '@/components/ui/tree-search-command';
import {
    buildCategoryTree,
    type CategoryNode,
    findFirstCategoryMatch,
    flattenCategoryTree,
    getCategoryPath,
    searchCategoryTree,
    type TreeGuide,
    treeGuides,
} from '@/lib/category-tree';
import * as Icons from '@/lib/lucide-icons';
import { cn } from '@/lib/utils';
import {
    type Category,
    getCategoryColorClasses,
    getCategoryTintClasses,
} from '@/types/category';
import { __ } from '@/utils/i18n';
import {
    Check,
    ChevronsUpDown,
    HelpCircle,
    type LucideIcon,
} from 'lucide-react';
import {
    memo,
    type ReactElement,
    type ReactNode,
    useEffect,
    useMemo,
    useRef,
    useState,
} from 'react';

const iconCache = new Map<string, LucideIcon>();

function getIconComponent(iconName?: string): LucideIcon | null {
    if (!iconName) return null;
    if (iconCache.has(iconName)) {
        return iconCache.get(iconName)!;
    }
    const icon = Icons[iconName as keyof typeof Icons] as
        LucideIcon | undefined;
    if (icon) {
        iconCache.set(iconName, icon);
    }
    return icon ?? null;
}

interface CategoryComboboxProps {
    value: string | null;
    onValueChange: (value: string) => void;
    categories: Category[];
    disabled?: boolean;
    placeholder?: string;
    triggerClassName?: string;
    showUncategorized?: boolean;
    withoutChevronIcon?: boolean;
    /** Label for the empty / "no category" option (defaults to Uncategorized). */
    emptyOptionLabel?: string;
    /** Optional content rendered at the very top of the open dropdown. */
    header?: ReactNode;
    /** Replaces the grey question mark the trigger shows when nothing is picked. */
    uncategorizedIcon?: ReactNode;
    /**
     * Replaces the default trigger button. It must forward its ref and props,
     * and handles `disabled` itself: the prop only reaches the default one.
     */
    trigger?: ReactElement;
    /** Opens as a bottom drawer with this header instead of a popover. */
    drawer?: PickerDrawer;
    'data-testid'?: string;
}

export function CategoryCombobox({
    value,
    onValueChange,
    categories,
    disabled = false,
    placeholder = 'Select category',
    triggerClassName,
    showUncategorized = true,
    withoutChevronIcon = false,
    emptyOptionLabel,
    header,
    uncategorizedIcon,
    trigger,
    drawer,
    'data-testid': dataTestId,
}: CategoryComboboxProps) {
    const noneLabel = emptyOptionLabel ?? __('Uncategorized');
    const [open, setOpen] = useState(false);
    const [filterValue, setFilterValue] = useState('');
    const listRef = useRef<HTMLDivElement>(null);
    const searchRef = useRef<HTMLInputElement>(null);

    const selectedCategory =
        value && value !== 'null'
            ? categories.find((c) => c.id === value)
            : null;

    const orderedNodes = useMemo(
        () => flattenCategoryTree(buildCategoryTree(categories)),
        [categories],
    );

    const query = filterValue.trim().toLowerCase();

    const visibleNodes = useMemo(
        () => searchCategoryTree(orderedNodes, query),
        [orderedNodes, query],
    );

    const showNone =
        showUncategorized &&
        (query === '' ||
            noneLabel.toLowerCase().includes(query) ||
            'uncategorized'.includes(query));
    const hasResults = visibleNodes.length > 0 || showNone;

    function pick(picked: string) {
        onValueChange(picked);
        setOpen(false);
    }

    // In the drawer clearing the search also starts the list over from its
    // top, rather than where it was scrolled before the search.
    const isDrawer = drawer !== undefined;
    useEffect(() => {
        if ((filterValue || isDrawer) && listRef.current) {
            listRef.current.scrollTop = 0;
        }
    }, [filterValue, isDrawer]);

    useEffect(() => {
        if (open && listRef.current) {
            listRef.current.scrollTop = 0;
        }
        if (!open) {
            setFilterValue('');
        }
    }, [open]);

    return (
        <PopoverOrDrawer
            asDrawer={drawer !== undefined}
            title={drawer?.title ?? placeholder}
            description={drawer?.description}
            modal
            open={open}
            onOpenChange={setOpen}
            align="start"
            className="w-72"
            drawerLayout="picker"
            initialFocus={searchRef}
            trigger={
                trigger ?? (
                    <Button
                        variant="outline"
                        role="combobox"
                        aria-expanded={open}
                        className={cn(
                            'w-full max-w-full justify-between !pr-2 !pl-1',
                            triggerClassName,
                        )}
                        disabled={disabled}
                        onClick={(e) => e.stopPropagation()}
                        data-testid={dataTestId}
                    >
                        {selectedCategory || value === 'null' ? (
                            <CategoryValue
                                category={selectedCategory ?? null}
                                noneLabel={noneLabel}
                                uncategorizedIcon={uncategorizedIcon}
                            />
                        ) : (
                            <span className="truncate text-muted-foreground">
                                {placeholder}
                            </span>
                        )}
                        {withoutChevronIcon === false && (
                            <ChevronsUpDown className="ml-2 h-4 w-4 shrink-0 opacity-50" />
                        )}
                    </Button>
                )
            }
        >
            {header}
            <TreeSearchCommand
                query={filterValue}
                firstMatch={findFirstCategoryMatch(orderedNodes, query)?.id}
            >
                <CommandInput
                    ref={searchRef}
                    placeholder={__('Search categories...')}
                    value={filterValue}
                    onValueChange={setFilterValue}
                    onClear={drawer ? () => setFilterValue('') : undefined}
                />

                <CommandList ref={listRef}>
                    {drawer ? (
                        <CategoryDrawerOptions
                            nodes={orderedNodes}
                            search={filterValue.trim()}
                            value={value}
                            noneLabel={noneLabel}
                            showNone={showNone}
                            onPick={pick}
                        />
                    ) : (
                        <>
                            {!hasResults && (
                                <EmptyState size="inline">
                                    <EmptyStateDescription>
                                        {__('No category found.')}
                                    </EmptyStateDescription>
                                </EmptyState>
                            )}
                            {showNone && (
                                <CommandItem
                                    value="uncategorized"
                                    onSelect={() => pick('null')}
                                >
                                    <div className="flex items-center gap-2">
                                        <div className="flex h-6 w-6 items-center justify-center rounded-full bg-zinc-100 dark:bg-zinc-800">
                                            <HelpCircle className="h-3 w-3 text-zinc-500" />
                                        </div>
                                        <span>{noneLabel}</span>
                                    </div>
                                    <Check
                                        className={cn(
                                            'ml-auto h-4 w-4',
                                            value === 'null'
                                                ? 'opacity-100'
                                                : 'opacity-0',
                                        )}
                                    />
                                </CommandItem>
                            )}
                            {visibleNodes.map((category) => (
                                <CommandItem
                                    key={category.id}
                                    value={category.id}
                                    onSelect={() => pick(String(category.id))}
                                >
                                    <div
                                        className="flex items-center gap-2"
                                        style={{
                                            paddingLeft: `${category.depth * 1.25}rem`,
                                        }}
                                    >
                                        <CategoryIcon category={category} />
                                        <span className="truncate">
                                            {category.name}
                                        </span>
                                    </div>
                                    <Check
                                        className={cn(
                                            'ml-auto h-4 w-4',
                                            value === String(category.id)
                                                ? 'opacity-100'
                                                : 'opacity-0',
                                        )}
                                    />
                                </CommandItem>
                            ))}
                        </>
                    )}
                </CommandList>
            </TreeSearchCommand>
        </PopoverOrDrawer>
    );
}

/**
 * The drawer rows' geometry in px, which the guide lines are drawn from: rows
 * start 12px in and nest 38px per level; a top-level icon is 32px, a nested
 * one 26px; a guide line is 2px.
 */
const DRAWER_ROW = {
    inset: 12,
    nestStep: 38,
    chip: 32,
    nestedChip: 26,
    guide: 2,
} as const;

const drawerChipSize = (depth: number) =>
    depth > 0 ? DRAWER_ROW.nestedChip : DRAWER_ROW.chip;

/** Where a row's content starts at this depth. */
const drawerRowIndent = (depth: number) =>
    DRAWER_ROW.inset + depth * DRAWER_ROW.nestStep;

/** The x of a guide column: under the middle of the icon of that level. */
const guideLeft = (level: number) =>
    drawerRowIndent(level) + (drawerChipSize(level) - DRAWER_ROW.guide) / 2;

/** A drawer row's round icon, sized for its depth. */
function DrawerChip({
    depth,
    className,
    children,
}: {
    depth: number;
    className: string;
    children: ReactNode;
}) {
    const size = drawerChipSize(depth);

    return (
        <span
            className={cn(
                'flex shrink-0 items-center justify-center rounded-full',
                className,
            )}
            style={{ width: size, height: size }}
        >
            {children}
        </span>
    );
}

/**
 * The phone drawer's category rows: Uncategorized first and set apart, then
 * the tree, each subcategory indented under its parent and joined to it by a
 * guide line. While searching the list goes flat: every match and its
 * subcategories as full rows, a subcategory naming its parent under it.
 */
function CategoryDrawerOptions({
    nodes,
    search,
    value,
    noneLabel,
    showNone,
    onPick,
}: {
    nodes: CategoryNode[];
    search: string;
    value: string | null;
    noneLabel: string;
    showNone: boolean;
    onPick: (value: string) => void;
}) {
    const rows = useMemo(
        () => searchCategoryTree(nodes, search, { withAncestors: false }),
        [nodes, search],
    );
    const guides = useMemo(
        () => (search ? [] : treeGuides(nodes)),
        [nodes, search],
    );

    if (!showNone && rows.length === 0) {
        return (
            <EmptyState size="inline">
                {search ? (
                    <>
                        <EmptyStateTitle>{__('No results')}</EmptyStateTitle>
                        <EmptyStateDescription>
                            {__('No category matches “:query”', {
                                query: search,
                            })}
                        </EmptyStateDescription>
                    </>
                ) : (
                    <EmptyStateDescription>
                        {__('No category found.')}
                    </EmptyStateDescription>
                )}
            </EmptyState>
        );
    }

    return (
        <>
            {showNone && (
                <CategoryDrawerRow
                    value="uncategorized"
                    checked={value === 'null'}
                    onSelect={() => onPick('null')}
                    chip={
                        <DrawerChip
                            depth={0}
                            className="bg-muted text-muted-foreground"
                        >
                            <HelpCircle className="size-[17px]" />
                        </DrawerChip>
                    }
                    nameClassName="font-normal text-muted-foreground"
                >
                    {noneLabel}
                </CategoryDrawerRow>
            )}
            {showNone && !search && rows.length > 0 && (
                <CommandSeparator className="mx-3 my-1" />
            )}
            {rows.map((node, index) => {
                const depth = search ? 0 : node.depth;

                return (
                    <CategoryDrawerRow
                        key={node.id}
                        value={node.id}
                        checked={value === String(node.id)}
                        onSelect={() => onPick(String(node.id))}
                        depth={depth}
                        guides={guides[index]}
                        chip={
                            <DrawerChip
                                depth={depth}
                                className={getCategoryTintClasses(node.color)}
                            >
                                <DynamicIcon
                                    name={node.icon}
                                    className={
                                        depth > 0 ? 'size-3.5' : 'size-[17px]'
                                    }
                                />
                            </DrawerChip>
                        }
                        caption={
                            search && node.parent_id != null
                                ? getCategoryPath(node.parent_id, nodes)
                                : undefined
                        }
                    >
                        {node.name}
                    </CategoryDrawerRow>
                );
            })}
        </>
    );
}

function CategoryDrawerRow({
    value,
    checked,
    onSelect,
    chip,
    depth = 0,
    guides = [],
    caption,
    nameClassName,
    children,
}: {
    value: string;
    checked: boolean;
    onSelect: () => void;
    chip: ReactNode;
    depth?: number;
    guides?: TreeGuide[];
    caption?: string;
    nameClassName?: string;
    children: ReactNode;
}) {
    return (
        <CommandItem
            value={value}
            onSelect={onSelect}
            data-checked={checked}
            className={cn(
                'gap-3 rounded-xl py-1.5 pr-3 text-base',
                depth > 0 ? 'min-h-11' : 'min-h-13!',
                // cmdk highlights its first row on open: on a phone that
                // reads as picked, so only the checked row gets a background.
                'active:bg-muted/70 data-[selected=true]:bg-transparent',
                checked && 'bg-muted data-[selected=true]:bg-muted',
            )}
            style={{ paddingLeft: drawerRowIndent(depth) }}
        >
            {guides.map(
                (guide, level) =>
                    guide && (
                        <span
                            key={level}
                            aria-hidden="true"
                            className={cn(
                                'absolute top-0 bg-border',
                                guide === 'end' ? 'bottom-1/2' : 'bottom-0',
                            )}
                            style={{
                                left: guideLeft(level),
                                width: DRAWER_ROW.guide,
                            }}
                        />
                    ),
            )}
            {chip}
            <span className="flex min-w-0 flex-1 flex-col gap-px">
                <span
                    className={cn(
                        'truncate leading-[1.3] font-medium',
                        depth > 0 && 'text-[15px]',
                        nameClassName,
                    )}
                >
                    {children}
                </span>
                {caption && (
                    <span className="truncate text-[13px] text-muted-foreground">
                        {caption}
                    </span>
                )}
            </span>
            {checked && (
                <>
                    <Check
                        aria-hidden="true"
                        className="size-[22px] text-foreground"
                        strokeWidth={2.25}
                    />
                    <span className="sr-only">{__('Selected')}</span>
                </>
            )}
        </CommandItem>
    );
}

/**
 * A category as a picked value reads: its icon and name, or the
 * uncategorized mark and `noneLabel` when there is none.
 */
export function CategoryValue({
    category,
    noneLabel = __('Uncategorized'),
    uncategorizedIcon,
}: {
    category: Category | null;
    noneLabel?: string;
    uncategorizedIcon?: ReactNode;
}) {
    if (category) {
        return (
            <div className="flex items-center gap-2 overflow-x-hidden">
                <CategoryIcon category={category} />
                <span className="truncate">{category.name}</span>
            </div>
        );
    }

    return (
        <div className="flex items-center gap-2 truncate">
            {uncategorizedIcon ?? (
                <div className="flex h-6 w-6 items-center justify-center rounded-full bg-zinc-100 dark:bg-zinc-800">
                    <HelpCircle className="h-3 w-3 text-zinc-500" />
                </div>
            )}
            <span className="truncate text-zinc-500">{noneLabel}</span>
        </div>
    );
}

export const CategoryIcon = memo(function CategoryIcon({
    category,
    className,
    iconClassName,
}: {
    category: Category;
    className?: string;
    iconClassName?: string;
}) {
    const colorClasses = getCategoryColorClasses(category.color);
    const iconName = category.icon;

    return (
        <div
            className={cn(
                'flex aspect-square items-center justify-center rounded-full p-1',
                colorClasses.bg,
                className,
            )}
        >
            <DynamicIcon
                name={iconName}
                className={cn(
                    `size-4 sm:size-3.5`,
                    colorClasses.text,
                    iconClassName,
                )}
            />
        </div>
    );
});

export function CategoryBadge({ category }: { category: Category }) {
    const colorClasses = getCategoryColorClasses(category.color);

    return (
        <Badge
            className={cn(
                'gap-1 px-2 py-0.5',
                colorClasses.bg,
                colorClasses.text,
            )}
        >
            <DynamicIcon name={category.icon} className="h-3 w-3 opacity-80" />
            {category.name}
        </Badge>
    );
}

const DynamicIcon = memo(function DynamicIcon({
    name,
    className,
}: {
    name?: string;
    className?: string;
}) {
    const Icon = getIconComponent(name);
    if (!Icon) return null;
    return <Icon className={className} />;
});
