import { CategoryIcon } from '@/components/shared/category-combobox';
import {
    Command,
    CommandGroup,
    CommandInput,
    CommandItem,
    CommandList,
} from '@/components/ui/command';
import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import { Kbd } from '@/components/ui/kbd';
import { type AnimationState } from '@/hooks/use-categorize-transactions';
import {
    NAVIGATION_KEYS,
    useFirstMatchHighlight,
} from '@/hooks/use-first-match-highlight';
import {
    buildCategoryTree,
    type CategoryNode,
    findFirstCategoryMatch,
    flattenCategoryTree,
    groupCategoryTree,
    searchCategoryTree,
} from '@/lib/category-tree';
import { cn } from '@/lib/utils';
import { type Category, getCategoryColorClasses } from '@/types/category';
import { type ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { ArrowDown, ArrowUp } from 'lucide-react';
import {
    type KeyboardEvent,
    type PointerEvent,
    type RefObject,
    useMemo,
    useState,
} from 'react';

interface CategorizerCommandProps {
    sortedCategories: Category[];
    animationState: AnimationState;
    currentTransaction: ServerTransaction | undefined;
    searchValue: string;
    onSearchChange: (value: string) => void;
    onCategorySelect: (category: Category) => void;
    commandInputRef: RefObject<HTMLInputElement | null>;
    disabled?: boolean;
}

export function CategorizerCommand({
    sortedCategories,
    animationState,
    currentTransaction,
    searchValue,
    onSearchChange,
    onCategorySelect,
    commandInputRef,
    disabled = false,
}: CategorizerCommandProps) {
    const treeCategories = useMemo(
        () => flattenCategoryTree(buildCategoryTree(sortedCategories)),
        [sortedCategories],
    );

    const visibleCategories = useMemo(
        () => searchCategoryTree(treeCategories, searchValue),
        [treeCategories, searchValue],
    );

    const groups = useMemo(
        () => groupCategoryTree(visibleCategories),
        [visibleCategories],
    );

    // The groups list the loose categories last, so the first match on screen
    // is not always the first one in the tree.
    const highlight = useFirstMatchHighlight(
        searchValue,
        findFirstCategoryMatch(
            groups.flatMap((group) => group.categories),
            searchValue,
        )?.id,
    );

    // cmdk highlights the first row on its own, so Enter would file the
    // transaction under whatever sorts first. Nothing is highlighted until the
    // user types, moves with the arrows or points at a row, and that starts
    // over with every transaction.
    const [navigatedFor, setNavigatedFor] = useState<string | null>(null);
    const hasChosenRow =
        searchValue.trim() !== '' ||
        (currentTransaction != null && navigatedFor === currentTransaction.id);
    const markNavigated = () => setNavigatedFor(currentTransaction?.id ?? null);
    const handleKeyDown = (event: KeyboardEvent) => {
        highlight.onKeyDown(event);
        if (NAVIGATION_KEYS.has(event.key) && !hasChosenRow) {
            // Runs before cmdk moves: drop the row it picked on its own, so
            // the first ArrowDown lands on the first row, not the second.
            highlight.onValueChange('');
            markNavigated();
        }
    };
    // The list moves under a resting cursor as it animates in, which fires
    // pointermove too: only a pointer that really moved points at a row.
    const handlePointerMove = (event: PointerEvent) => {
        highlight.onPointerMove(event);
        if (event.movementX !== 0 || event.movementY !== 0) {
            markNavigated();
        }
    };

    if (animationState === 'success' || !currentTransaction) {
        return null;
    }

    return (
        <div
            className={cn(
                'flex flex-col gap-4 px-6 pt-2 transition-all duration-300',
                animationState === 'exiting' && 'translate-y-[-10px] opacity-0',
                animationState === 'entering' &&
                    'animate-categorizer-command-enter',
                animationState === 'idle' && 'translate-y-0 opacity-100',
                disabled && 'pointer-events-none opacity-40',
            )}
        >
            <div className="flex flex-col gap-1">
                <h3 className="font-medium">{__('Assign a new category')}</h3>
                <p className="flex items-center gap-1 text-sm text-muted-foreground">
                    {__('Search, move')}{' '}
                    <Kbd>
                        <ArrowUp className="size-3" />
                    </Kbd>
                    <Kbd>
                        <ArrowDown className="size-3" />
                    </Kbd>
                    {__(', and press')}
                    <Kbd>⏎</Kbd>
                </p>
            </div>
            <Command
                className="rounded-xl border border-zinc-200 bg-white shadow-lg dark:border-zinc-800 dark:bg-zinc-900"
                shouldFilter={false}
                value={hasChosenRow ? highlight.value : ''}
                onValueChange={highlight.onValueChange}
                onKeyDown={handleKeyDown}
            >
                <CommandInput
                    ref={commandInputRef}
                    placeholder={__('Search categories...')}
                    value={searchValue}
                    onValueChange={onSearchChange}
                    disabled={animationState !== 'idle' || disabled}
                />

                <CommandList
                    className="max-h-64"
                    onPointerMove={handlePointerMove}
                >
                    {visibleCategories.length === 0 && (
                        <EmptyState size="inline">
                            <EmptyStateDescription>
                                {__('No categories found.')}
                            </EmptyStateDescription>
                        </EmptyState>
                    )}
                    {groups.map((group) => (
                        <CommandGroup
                            key={group.parent?.id ?? 'other'}
                            heading={
                                group.parent?.name ?? __('Other categories')
                            }
                        >
                            {group.categories.map((category) => (
                                <CategorizerCommandItem
                                    key={category.id}
                                    category={category}
                                    indent={group.parent ? category.depth : 0}
                                    value={category.id}
                                    onSelect={() => onCategorySelect(category)}
                                    disabled={
                                        animationState !== 'idle' || disabled
                                    }
                                />
                            ))}
                        </CommandGroup>
                    ))}
                </CommandList>
            </Command>

            <style>{`
                @keyframes categorizer-command-enter {
                    from {
                        opacity: 0;
                        transform: translateY(10px);
                    }
                    to {
                        opacity: 1;
                        transform: translateY(0);
                    }
                }

                .animate-categorizer-command-enter {
                    animation: categorizer-command-enter 0.3s ease-out 0.1s forwards;
                    opacity: 0;
                }
            `}</style>
        </div>
    );
}

function CategorizerCommandItem({
    category,
    indent,
    value,
    onSelect,
    disabled,
}: {
    category: CategoryNode;
    /** Levels below the group's heading: the parent row itself sits at 0. */
    indent: number;
    value: string;
    onSelect: () => void;
    disabled: boolean;
}) {
    const colorClasses = getCategoryColorClasses(category.color);

    return (
        <CommandItem
            value={value}
            onSelect={onSelect}
            disabled={disabled}
            className="group cursor-pointer gap-3 p-2"
            style={{ paddingLeft: `${0.5 + indent * 1.25}rem` }}
        >
            <div
                className={cn(
                    'flex size-5 shrink-0 items-center justify-center rounded-full transition-transform duration-200 group-data-[selected=true]:scale-110',
                    colorClasses.bg,
                )}
            >
                <CategoryIcon category={category} />
            </div>
            <span className="flex-1 truncate font-medium">{category.name}</span>
        </CommandItem>
    );
}
