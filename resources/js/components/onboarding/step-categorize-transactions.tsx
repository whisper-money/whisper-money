import { AutomateCategorizationDialog } from '@/components/automation-rules/automate-categorization-dialog';
import { AutomationRulesDialog } from '@/components/automation-rules/automation-rules-dialog';
import { PostSaveApplyRulePrompt } from '@/components/automation-rules/post-save-apply-rule-prompt';
import { StepButton } from '@/components/onboarding/step-button';
import { StepNote, StepScreen } from '@/components/onboarding/step-screen';
import { ShortcutKbd } from '@/components/shortcuts/shortcut-kbd';
import { CategorizerCard } from '@/components/transactions/categorizer-card';
import { CategorizerCommand } from '@/components/transactions/categorizer-command';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
    Popover,
    PopoverContent,
    PopoverTrigger,
} from '@/components/ui/popover';
import { Skeleton } from '@/components/ui/skeleton';
import { useCategorizeTransactions } from '@/hooks/use-categorize-transactions';
import { useShortcut, useShortcutHint } from '@/hooks/use-shortcut';
import { type Account, type Bank } from '@/types/account';
import { type Category } from '@/types/category';
import { type Transaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { Check, Settings2, SkipForward } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';

interface StepCategorizeTransactionsProps {
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    transactions: Transaction[];
    /**
     * Anything came in besides the onboarding estimates, which arrive already
     * sorted. Without it there is nothing to file and the step moves on.
     */
    hasRealTransactions?: boolean;
    /** A rule filed something, so the rules may take the credit for it. */
    rulesFiledTransactions?: boolean;
    onComplete: () => void;
}

export function StepCategorizeTransactions({
    categories,
    accounts,
    banks,
    transactions,
    hasRealTransactions = true,
    rulesFiledTransactions = false,
    onComplete,
}: StepCategorizeTransactionsProps) {
    const [showRulesHint, setShowRulesHint] = useState(false);
    const [hasSeenHint, setHasSeenHint] = useState(false);

    const {
        isLoading,
        uncategorizedTransactions,
        currentTransaction,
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
        handleRulesDialogClose,
        handleAutomateDialogOpenChange,
        handleAutomateSaved,
        commandInputRef,
    } = useCategorizeTransactions({
        categories,
        accounts,
        banks,
        transactions,
        source: 'onboarding',
        // Skipping brings another movement round instead of running the queue
        // out: the gate below counts categorized movements, so a queue that
        // empties by skipping would leave the step with nothing on screen and
        // no way forward.
        recycleSkipped: true,
    });

    const totalAvailable = uncategorizedTransactions.length;
    const minimumRequired = Math.min(5, totalAvailable);
    // Reaching the end of the queue is not a way through: skipping every
    // movement used to count as finishing the step, which let a user leave with
    // nothing categorized at all. The minimum is min(5, total), so it lowers
    // itself when there is little to do and traps nobody.
    const canContinue =
        categorizedCount >= minimumRequired ||
        totalAvailable === 0 ||
        // Nothing to file them under is not the user's fault, and the gate
        // could never be met.
        categories.length === 0;

    // A balances-only user, or one who only typed estimates, has nothing to
    // file: the step moves on the way the target does when it has nothing to
    // say, rather than congratulating them on sorting nothing.
    const nothingToFile = totalAvailable === 0 && !hasRealTransactions;
    const onCompleteRef = useRef(onComplete);
    onCompleteRef.current = onComplete;

    useEffect(() => {
        if (!isLoading && nothingToFile) {
            onCompleteRef.current();
        }
    }, [isLoading, nothingToFile]);

    // Show rules hint after first categorization, only once
    useEffect(() => {
        if (categorizedCount === 1 && !hasSeenHint) {
            setShowRulesHint(true);
        }
    }, [categorizedCount, hasSeenHint]);

    const dismissRulesHint = useCallback(() => {
        setShowRulesHint(false);
        setHasSeenHint(true);
    }, []);

    // "Create rule" on the toast gets there before the hint has been answered,
    // and makes its point: it would only be in the way of the next one.
    useEffect(() => {
        if (automateDialogOpen) {
            dismissRulesHint();
        }
    }, [automateDialogOpen, dismissRulesHint]);

    const handleRulesButtonClick = useCallback(() => {
        dismissRulesHint();
        setRulesDialogOpen(true);
    }, [dismissRulesHint, setRulesDialogOpen]);

    const handleRulesDialogCloseWithHint = useCallback(
        async (open: boolean) => {
            await handleRulesDialogClose(open);
        },
        [handleRulesDialogClose],
    );

    const canSkip =
        animationState === 'idle' && !!currentTransaction && !showRulesHint;
    const rulesHint = useShortcutHint('categorizer.rules');
    const skipHint = useShortcutHint('categorizer.skip');

    useShortcut('categorizer.rules', handleRulesButtonClick);
    useShortcut('categorizer.skip', handleSkip, { enabled: canSkip });

    if (isLoading || nothingToFile) {
        return (
            <StepScreen width="xl">
                <div className="flex flex-col gap-5">
                    <Skeleton className="h-6 w-40" />
                    <Skeleton className="h-40 w-full rounded-lg" />
                    <Skeleton className="h-13 w-full rounded-lg" />
                    <div className="flex flex-col gap-3">
                        {Array.from({ length: 5 }).map((_, i) => (
                            <Skeleton key={i} className="h-10 rounded-md" />
                        ))}
                    </div>
                </div>
            </StepScreen>
        );
    }

    if (totalAvailable === 0) {
        return (
            <StepScreen
                align="center"
                title={__('Nothing left to teach us')}
                description={
                    rulesFiledTransactions
                        ? __(
                              'Every transaction you brought already has a category. The rules did their job.',
                          )
                        : __(
                              'Every transaction you brought already has a category.',
                          )
                }
                footer={
                    <StepButton text={__('Continue')} onClick={onComplete} />
                }
            />
        );
    }

    return (
        <StepScreen
            width="xl"
            title={__('Teach us your habits')}
            description={
                rulesFiledTransactions
                    ? __(
                          'The rules couldn’t place these on their own. File :count of them and we carry on — when one repeats, we offer to turn it into a rule.',
                          { count: minimumRequired },
                      )
                    : __(
                          'These still need a category. File :count of them and we carry on — when one repeats, we offer to turn it into a rule.',
                          { count: minimumRequired },
                      )
            }
            footer={
                <>
                    <div className="grid grid-cols-2 gap-2.5">
                        <StepButton
                            text={__('Skip')}
                            variant="outline"
                            icon={SkipForward}
                            trailing={<ShortcutKbd id="categorizer.skip" />}
                            aria-keyshortcuts={skipHint?.ariaKeyShortcuts}
                            onClick={handleSkip}
                            disabled={!canSkip}
                        />
                        <StepButton
                            text={__('Continue')}
                            onClick={onComplete}
                            disabled={!canContinue}
                        />
                    </div>
                    <StepNote>
                        {__(
                            'Not sure about one? Skip it and we’ll bring you another.',
                        )}
                    </StepNote>
                </>
            }
        >
            <div className="flex flex-col gap-5">
                <div className="flex justify-end">
                    <Popover open={showRulesHint} onOpenChange={() => {}}>
                        <PopoverTrigger asChild>
                            <Button
                                variant="ghost"
                                size="sm"
                                onClick={handleRulesButtonClick}
                                className="gap-2 pr-2"
                                aria-keyshortcuts={rulesHint?.ariaKeyShortcuts}
                            >
                                <Settings2 className="size-4" />
                                {__('Rules')}
                                <ShortcutKbd id="categorizer.rules" />
                            </Button>
                        </PopoverTrigger>
                        <PopoverContent
                            side="bottom"
                            align="end"
                            className="w-80"
                            onInteractOutside={(e) => e.preventDefault()}
                        >
                            <div className="flex flex-col gap-3">
                                <p className="text-sm">
                                    {__(
                                        'If a transaction repeats with a certain frequency or is recurring, you can create an automatic rule for it by clicking this button.',
                                    )}
                                </p>
                                <Button
                                    size="sm"
                                    variant="secondary"
                                    onClick={dismissRulesHint}
                                    className="self-end"
                                >
                                    {__('Got it')}
                                </Button>
                            </div>
                        </PopoverContent>
                    </Popover>
                </div>

                {/* Progress: makes the "categorize at least N" goal obvious */}
                <Card size="sm">
                    <CardContent className="flex flex-col gap-2.5">
                        {canContinue ? (
                            <div className="flex items-center gap-3">
                                <Check className="size-5 shrink-0" />
                                <p className="text-[15px] font-medium">
                                    {__(
                                        'That’s enough to continue. Keep going if you’re enjoying it.',
                                    )}
                                </p>
                            </div>
                        ) : (
                            <>
                                <div className="flex items-baseline justify-between gap-3">
                                    <p className="text-[15px] font-medium">
                                        {/* The minimum is min(5, what is left), so
                                        one is an ordinary case and needs a
                                        sentence that reads in the singular. */}
                                        {minimumRequired === 1
                                            ? __(
                                                  'File one transaction to carry on',
                                              )
                                            : __(
                                                  'File :count transactions to carry on',
                                                  { count: minimumRequired },
                                              )}
                                    </p>
                                    <span className="shrink-0 text-sm font-semibold tabular-nums">
                                        {categorizedCount}/{minimumRequired}
                                    </span>
                                </div>
                                <div className="flex gap-1.5">
                                    {Array.from({
                                        length: minimumRequired,
                                    }).map((_, i) => (
                                        <div
                                            key={i}
                                            className={`h-1 flex-1 rounded-full transition-colors ${
                                                i < categorizedCount
                                                    ? 'bg-foreground'
                                                    : 'bg-border'
                                            }`}
                                        />
                                    ))}
                                </div>
                                <p className="text-[13px] text-muted-foreground">
                                    {__(
                                        'The rest can wait — they’ll be on your transactions screen.',
                                    )}
                                </p>
                            </>
                        )}
                    </CardContent>
                </Card>

                <CategorizerCard
                    transaction={currentTransaction}
                    animationState={animationState}
                    lastSelectedCategory={lastSelectedCategory}
                />

                <CategorizerCommand
                    sortedCategories={sortedCategories}
                    animationState={animationState}
                    currentTransaction={currentTransaction}
                    searchValue={searchValue}
                    onSearchChange={setSearchValue}
                    onCategorySelect={handleCategorySelect}
                    commandInputRef={commandInputRef}
                    disabled={showRulesHint}
                />
            </div>

            <AutomationRulesDialog
                open={rulesDialogOpen}
                onOpenChange={handleRulesDialogCloseWithHint}
            />
            <AutomateCategorizationDialog
                open={automateDialogOpen}
                candidate={automateCandidate}
                categories={categories}
                onOpenChange={handleAutomateDialogOpenChange}
                onSaved={handleAutomateSaved}
            />
            <PostSaveApplyRulePrompt
                onApplied={() =>
                    router.reload({
                        only: ['transactions', 'rulesFiledTransactions'],
                    })
                }
            />
        </StepScreen>
    );
}
