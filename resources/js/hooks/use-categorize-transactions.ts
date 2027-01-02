import type { AutomateCategorizationCandidate } from '@/components/automation-rules/automate-categorization-dialog';
import { isMobileViewport } from '@/hooks/use-mobile';
import {
    dismissAutomatizeToast,
    showAutomatizeToast,
} from '@/lib/automatize-toast';
import { announceCategorized } from '@/lib/manual-categorization';
import { transactionSyncService } from '@/services/transaction-sync';
import { type Account, type Bank } from '@/types/account';
import { type Category } from '@/types/category';
import { type ServerTransaction, type Transaction } from '@/types/transaction';
import { parseISO } from 'date-fns';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

export type AnimationState = 'idle' | 'exiting' | 'entering' | 'success';

const CATEGORY_USAGE_KEY = 'category-usage-order';

export function getCategoryUsageOrder(): string[] {
    try {
        const stored = localStorage.getItem(CATEGORY_USAGE_KEY);
        if (stored) {
            return JSON.parse(stored);
        }
    } catch {
        // Ignore errors
    }
    return [];
}

export function updateCategoryUsageOrder(categoryId: string): void {
    try {
        const current = getCategoryUsageOrder();
        const filtered = current.filter((id) => id !== categoryId);
        const updated = [categoryId, ...filtered];
        localStorage.setItem(CATEGORY_USAGE_KEY, JSON.stringify(updated));
    } catch {
        // Ignore errors
    }
}

function sortCategoriesByUsage(
    categories: Category[],
    usageOrder: string[],
): Category[] {
    const orderMap = new Map(usageOrder.map((id, index) => [id, index]));

    return [...categories].sort((a, b) => {
        const aIndex = orderMap.get(a.id) ?? Infinity;
        const bIndex = orderMap.get(b.id) ?? Infinity;

        if (aIndex === bIndex) {
            return a.name.localeCompare(b.name);
        }

        return aIndex - bIndex;
    });
}

/**
 * The queue after the server sent its list again, which it does midway whenever
 * a rule is saved or applied. The first `passed` rows stay, so the index and
 * the counts built on them still hold. Of the ones ahead, those a rule filed
 * are gone, and the rest keep their order, skipped ones included.
 */
function refreshQueue(
    queue: ServerTransaction[],
    passed: number,
    fresh: ServerTransaction[],
): ServerTransaction[] {
    const freshById = new Map(fresh.map((row) => [row.id, row]));
    const queuedIds = new Set(queue.map((row) => row.id));

    return [
        ...queue.slice(0, passed),
        ...queue.slice(passed).flatMap((row) => freshById.get(row.id) ?? []),
        ...fresh.filter((row) => !queuedIds.has(row.id)),
    ];
}

interface UseCategorizeTransactionsOptions {
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    transactions: Transaction[];
    /**
     * Which screen is running the flow. The hook is shared between the
     * onboarding step and the transactions page, and without this every event
     * it captures reads as the same surface.
     */
    source?: 'categorize_flow' | 'onboarding';
    /**
     * Send a skipped movement to the back of the queue rather than past the end
     * of it. The onboarding step gates on a real count of categorized
     * movements, so a queue that empties by skipping would leave the user
     * looking at nothing with the gate still shut.
     */
    recycleSkipped?: boolean;
}

export function useCategorizeTransactions({
    categories,
    accounts,
    banks,
    transactions: initialTransactions,
    source = 'categorize_flow',
    recycleSkipped = false,
}: UseCategorizeTransactionsOptions) {
    const [uncategorizedTransactions, setUncategorizedTransactions] = useState<
        ServerTransaction[]
    >([]);
    const [currentIndex, setCurrentIndex] = useState(0);
    const [isLoading, setIsLoading] = useState(true);
    const [animationState, setAnimationState] =
        useState<AnimationState>('idle');
    const [categoryUsageOrder, setCategoryUsageOrder] = useState<string[]>([]);
    const [lastSelectedCategory, setLastSelectedCategory] =
        useState<Category | null>(null);
    const [searchValue, setSearchValue] = useState('');
    const [rulesDialogOpen, setRulesDialogOpen] = useState(false);
    const [automateDialogOpen, setAutomateDialogOpen] = useState(false);
    const [automateCandidate, setAutomateCandidate] =
        useState<AutomateCategorizationCandidate | null>(null);
    const [categorizedCount, setCategorizedCount] = useState(0);
    const commandInputRef = useRef<HTMLInputElement>(null);
    const mountedRef = useRef(true);
    const animationTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
            clearTimeout(animationTimerRef.current);
        };
    }, []);

    /** One step of an animation: they run one at a time, and never once unmounted. */
    const animateAfter = useCallback((ms: number, step: () => void) => {
        if (mountedRef.current) {
            animationTimerRef.current = setTimeout(step, ms);
        }
    }, []);

    useEffect(() => {
        setCategoryUsageOrder(getCategoryUsageOrder());
    }, []);

    // The confirmation belongs to the screen that showed it: one from the
    // transactions list would cover the categories here, and one from here
    // would follow the user to the next screen.
    useEffect(() => {
        dismissAutomatizeToast();

        return dismissAutomatizeToast;
    }, []);

    useEffect(() => {
        if (!isLoading && animationState === 'idle') {
            commandInputRef.current?.focus();
        }
    }, [isLoading, animationState, currentIndex]);

    // A row on its way out counts as passed already: the index moves past it
    // when the animation ends.
    const isLeaving =
        animationState === 'exiting' || animationState === 'success';
    const passedRef = useRef(0);
    useEffect(() => {
        passedRef.current = isLeaving ? currentIndex + 1 : currentIndex;
    }, [isLeaving, currentIndex]);

    useEffect(() => {
        setIsLoading(true);
        try {
            const accountsMap = new Map(
                accounts.map((account) => [account.id, account]),
            );
            const banksMap = new Map(banks.map((bank) => [bank.id, bank]));

            const processed = initialTransactions.map((transaction) => {
                const account = accountsMap.get(transaction.account_id);
                const bank = account?.bank?.id
                    ? banksMap.get(account.bank.id)
                    : undefined;

                return {
                    ...transaction,
                    description: transaction.description,
                    notes: transaction.notes || null,
                    account,
                    category: null,
                    bank,
                } as ServerTransaction;
            });

            processed.sort((a, b) => {
                const dateA = parseISO(a.transaction_date).getTime();
                const dateB = parseISO(b.transaction_date).getTime();
                return dateB - dateA;
            });

            const passed = passedRef.current;
            setUncategorizedTransactions((queue) =>
                refreshQueue(queue, passed, processed),
            );
        } catch (error) {
            console.error('Failed to load uncategorized transactions:', error);
        } finally {
            setIsLoading(false);
        }
    }, [initialTransactions, accounts, banks]);

    const currentTransaction = uncategorizedTransactions[currentIndex];
    const remainingCount = uncategorizedTransactions.length - currentIndex;
    const isComplete = currentIndex >= uncategorizedTransactions.length;

    const sortedCategories = useMemo(() => {
        return sortCategoriesByUsage(categories, categoryUsageOrder);
    }, [categories, categoryUsageOrder]);

    const handleRulesDialogClose = useCallback((open: boolean) => {
        setRulesDialogOpen(open);

        if (!open) {
            commandInputRef.current?.focus();
        }
    }, []);

    const handleCategorySelect = useCallback(
        async (category: Category) => {
            if (!currentTransaction || animationState !== 'idle') {
                return;
            }

            const nextAutomateCandidate = {
                transaction: currentTransaction,
                category,
            };

            setLastSelectedCategory(category);
            setAnimationState('exiting');

            try {
                await transactionSyncService.update(currentTransaction.id, {
                    category_id: category.id,
                });

                announceCategorized();
                updateCategoryUsageOrder(category.id);
                setCategoryUsageOrder(getCategoryUsageOrder());
                setCategorizedCount((prev) => prev + 1);
                setAutomateCandidate(nextAutomateCandidate);

                // The user may have left while it was saving.
                if (mountedRef.current) {
                    showAutomatizeToast({
                        source,
                        // The categories fill the bottom of a phone; the page's
                        // header leaves room for it. Onboarding has its own place.
                        position:
                            source === 'categorize_flow' && isMobileViewport()
                                ? 'top-center'
                                : undefined,
                        onAutomatize: () => {
                            setAutomateCandidate(nextAutomateCandidate);
                            setAutomateDialogOpen(true);
                        },
                    });
                }
            } catch (error) {
                console.error('Failed to update transaction:', error);
                setAnimationState('idle');
                return;
            }

            animateAfter(300, () => {
                setAnimationState('success');

                animateAfter(400, () => {
                    setCurrentIndex((prev) => prev + 1);
                    setAnimationState('entering');
                    setSearchValue('');

                    animateAfter(300, () => {
                        setAnimationState('idle');
                        setLastSelectedCategory(null);
                        commandInputRef.current?.focus();
                    });
                });
            });
        },
        [currentTransaction, animationState, source, animateAfter],
    );

    const handleSkip = useCallback(() => {
        if (animationState !== 'idle') {
            return;
        }

        setAnimationState('exiting');

        animateAfter(300, () => {
            if (recycleSkipped) {
                setUncategorizedTransactions((prev) => {
                    const next = [...prev];
                    const [skipped] = next.splice(currentIndex, 1);
                    if (skipped) {
                        next.push(skipped);
                    }
                    return next;
                });
            } else {
                setCurrentIndex((prev) => prev + 1);
            }
            setAnimationState('entering');

            animateAfter(300, () => {
                setAnimationState('idle');
            });
        });
    }, [animationState, currentIndex, recycleSkipped, animateAfter]);

    const handleAutomateDialogOpenChange = useCallback((open: boolean) => {
        setAutomateDialogOpen(open);

        if (!open) {
            commandInputRef.current?.focus();
        }
    }, []);

    const handleAutomateSaved = useCallback(() => {
        setAutomateDialogOpen(false);
        commandInputRef.current?.focus();
    }, []);

    const handlePrevious = useCallback(() => {
        if (animationState !== 'idle' || currentIndex === 0) {
            return;
        }

        setAnimationState('exiting');

        animateAfter(300, () => {
            setCurrentIndex((prev) => prev - 1);
            setAnimationState('entering');

            animateAfter(300, () => {
                setAnimationState('idle');
            });
        });
    }, [animationState, currentIndex, animateAfter]);

    return {
        isLoading,
        isComplete,
        uncategorizedTransactions,
        currentTransaction,
        currentIndex,
        remainingCount,
        animationState,
        lastSelectedCategory,
        sortedCategories,
        searchValue,
        setSearchValue,
        rulesDialogOpen,
        setRulesDialogOpen,
        automateDialogOpen,
        automateCandidate,
        categorizedCount,
        handleCategorySelect,
        handleSkip,
        handlePrevious,
        handleRulesDialogClose,
        handleAutomateDialogOpenChange,
        handleAutomateSaved,
        commandInputRef,
    };
}
