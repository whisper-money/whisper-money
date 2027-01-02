import { categorize as categorizeRoute } from '@/actions/App/Http/Controllers/TransactionController';
import { AutomateCategorizationDialog } from '@/components/automation-rules/automate-categorization-dialog';
import { AutomationRulesDialog } from '@/components/automation-rules/automation-rules-dialog';
import { PostSaveApplyRulePrompt } from '@/components/automation-rules/post-save-apply-rule-prompt';
import { OfflineBanner } from '@/components/offline-banner';
import { ShortcutKbd } from '@/components/shortcuts/shortcut-kbd';
import { CategorizerCard } from '@/components/transactions/categorizer-card';
import { CategorizerCommand } from '@/components/transactions/categorizer-command';
import { Button } from '@/components/ui/button';
import {
    EmptyState,
    EmptyStateContent,
    EmptyStateDescription,
    EmptyStateHeader,
    EmptyStateMedia,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { Skeleton } from '@/components/ui/skeleton';
import { useCategorizeTransactions } from '@/hooks/use-categorize-transactions';
import { useShortcut, useShortcutHint } from '@/hooks/use-shortcut';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { type Account, type Bank } from '@/types/account';
import { type Category } from '@/types/category';
import { type Transaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { Head, Link, router } from '@inertiajs/react';
import {
    ArrowLeft,
    CheckCircle2,
    PartyPopper,
    Settings2,
    SkipBack,
    SkipForward,
} from 'lucide-react';
import { useEffect } from 'react';

interface Props {
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    transactions: Transaction[];
}

export default function CategorizeTransactions({
    categories,
    accounts,
    banks,
    transactions,
}: Props) {
    const { trigger } = useWebHaptics();

    const {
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
        handleCategorySelect,
        handleSkip,
        handlePrevious,
        handleRulesDialogClose,
        handleAutomateDialogOpenChange,
        handleAutomateSaved,
        commandInputRef,
    } = useCategorizeTransactions({
        categories,
        accounts,
        banks,
        transactions,
    });

    const backHref = categorizeRoute.url()?.replace('/categorize', '') ?? '';
    const automateDialog = (
        <>
            <AutomateCategorizationDialog
                open={automateDialogOpen}
                candidate={automateCandidate}
                categories={categories}
                onOpenChange={handleAutomateDialogOpenChange}
                onSaved={handleAutomateSaved}
            />
            <PostSaveApplyRulePrompt />
        </>
    );

    const canSkip = animationState === 'idle' && !!currentTransaction;
    const canGoBack = animationState === 'idle' && currentIndex > 0;
    const rulesHint = useShortcutHint('categorizer.rules');
    const previousHint = useShortcutHint('categorizer.previous');
    const skipHint = useShortcutHint('categorizer.skip');

    useShortcut('categorizer.rules', () => setRulesDialogOpen(true));
    useShortcut('categorizer.skip', handleSkip, { enabled: canSkip });
    useShortcut('categorizer.previous', handlePrevious, {
        enabled: canGoBack,
    });

    useEffect(() => {
        const handleKeyDown = (e: KeyboardEvent) => {
            if (e.key === 'Escape' && !rulesDialogOpen && !automateDialogOpen) {
                e.preventDefault();
                if (backHref) {
                    router.visit(backHref);
                }
            }
        };

        document.addEventListener('keydown', handleKeyDown);
        return () => document.removeEventListener('keydown', handleKeyDown);
    }, [rulesDialogOpen, automateDialogOpen, backHref]);

    if (isLoading) {
        return (
            <>
                <Head title={__('Categorize Transactions')} />
                <div className="flex min-h-screen flex-col items-center justify-center bg-white p-4 dark:bg-zinc-950">
                    <div className="w-full max-w-lg space-y-6">
                        <Skeleton className="mx-auto h-6 w-32" />
                        <Skeleton className="h-48 w-full rounded-2xl" />
                        <div className="grid grid-cols-3 gap-3">
                            {Array.from({ length: 9 }).map((_, i) => (
                                <Skeleton key={i} className="h-12 rounded-xl" />
                            ))}
                        </div>
                    </div>
                </div>
            </>
        );
    }

    if (isComplete) {
        return (
            <>
                <Head title={__('All Done!')} />
                <div className="flex min-h-screen flex-col items-center justify-center bg-white p-4 dark:bg-zinc-950">
                    <div className="animate-bounce-in flex flex-col items-center gap-6 text-center">
                        <div className="relative">
                            <div className="absolute inset-0 animate-ping rounded-full bg-success/30" />
                            <div className="relative flex h-24 w-24 items-center justify-center rounded-full bg-success shadow-lg shadow-success/30">
                                <PartyPopper className="h-12 w-12 text-white" />
                            </div>
                        </div>
                        <div className="space-y-2">
                            <h1 className="text-3xl font-bold text-zinc-900 dark:text-zinc-100">
                                {__('All Done!')}
                            </h1>
                            <p className="text-lg text-zinc-600 dark:text-zinc-400">
                                {__(
                                    "You've categorized all your transactions.",
                                )}
                            </p>
                        </div>
                        <Link href={backHref} onClick={() => trigger('light')}>
                            <Button size="lg" className="mt-4">
                                <ArrowLeft className="mr-2 h-4 w-4" />
                                {__('Back to Transactions')}
                            </Button>
                        </Link>
                    </div>
                </div>

                {automateDialog}

                <style>{`
                    @keyframes bounce-in {
                        0% { opacity: 0; transform: scale(0.3); }
                        50% { transform: scale(1.05); }
                        70% { transform: scale(0.9); }
                        100% { opacity: 1; transform: scale(1); }
                    }
                    .animate-bounce-in {
                        animation: bounce-in 0.6s ease-out forwards;
                    }
                `}</style>
            </>
        );
    }

    if (uncategorizedTransactions.length === 0) {
        return (
            <>
                <Head title={__('Categorize Transactions')} />
                <div className="flex min-h-screen flex-col items-center justify-center bg-white p-4 dark:bg-zinc-950">
                    <EmptyState className="w-full max-w-lg">
                        <EmptyStateHeader>
                            <EmptyStateMedia className="text-success">
                                <CheckCircle2 />
                            </EmptyStateMedia>
                            <EmptyStateTitle
                                asChild
                                className="text-2xl font-semibold"
                            >
                                <h1>{__('No Uncategorized Transactions')}</h1>
                            </EmptyStateTitle>
                            <EmptyStateDescription>
                                {__(
                                    'All your transactions are already categorized.',
                                )}
                            </EmptyStateDescription>
                        </EmptyStateHeader>
                        <EmptyStateContent>
                            <Button asChild>
                                <Link
                                    href={backHref}
                                    onClick={() => trigger('light')}
                                >
                                    <ArrowLeft />
                                    {__('Back to Transactions')}
                                </Link>
                            </Button>
                        </EmptyStateContent>
                    </EmptyState>
                </div>
                {automateDialog}
            </>
        );
    }

    return (
        <>
            <Head title={__('Categorize Transactions')} />

            <div className="flex min-h-screen flex-col bg-white dark:bg-zinc-950">
                <OfflineBanner />
                {/* On a phone the confirmation shows under the buttons
                    (`--toast-top`): the header keeps that room, and sticks so
                    that the page never scrolls under it. */}
                <header
                    data-slot="categorize-header"
                    className="flex items-center justify-between gap-6 px-4 py-3 max-md:sticky max-md:top-0 max-md:z-10 max-md:bg-white max-md:pb-[76px] dark:border-zinc-800 max-md:dark:bg-zinc-950"
                >
                    <Link
                        href={backHref}
                        onClick={() => trigger('light')}
                        className="flex w-fit flex-1 items-center gap-2 text-sm text-zinc-600 opacity-50 transition-all duration-200 hover:text-zinc-900 hover:opacity-100 dark:text-zinc-400 dark:hover:text-zinc-100"
                    >
                        <ArrowLeft className="h-4 w-4" />
                        <div className="hidden text-nowrap sm:block">
                            {__('Back to Transactions')}
                        </div>
                    </Link>
                    <div className="flex w-full items-center justify-end gap-6 sm:justify-center">
                        <div className="flex items-center gap-3">
                            <Button
                                variant="outline"
                                size="sm"
                                onClick={() => setRulesDialogOpen(true)}
                                className="gap-2 pr-2"
                                aria-keyshortcuts={rulesHint?.ariaKeyShortcuts}
                            >
                                <Settings2 className="h-4 w-4" />
                                {__('Rules')}
                                <ShortcutKbd id="categorizer.rules" />
                            </Button>
                        </div>
                        <div className="flex items-center gap-3">
                            <Button
                                variant="ghost"
                                size="sm"
                                onClick={handlePrevious}
                                disabled={!canGoBack}
                                className="gap-2 pr-2 text-muted-foreground"
                                aria-keyshortcuts={
                                    previousHint?.ariaKeyShortcuts
                                }
                            >
                                <SkipBack className="h-4 w-4" />
                                <span className="">{__('Prev')}</span>
                                <ShortcutKbd id="categorizer.previous" />
                            </Button>
                            <Button
                                variant="ghost"
                                size="sm"
                                onClick={handleSkip}
                                disabled={!canSkip}
                                className="gap-2 pr-2 text-muted-foreground"
                                aria-keyshortcuts={skipHint?.ariaKeyShortcuts}
                            >
                                <SkipForward className="h-4 w-4" />
                                <span className="">{__('Skip')}</span>
                                <ShortcutKbd id="categorizer.skip" />
                            </Button>
                        </div>
                    </div>
                    <div className="hidden flex-1 items-center gap-2 text-sm text-zinc-600 sm:flex dark:text-zinc-400">
                        <span
                            className="font-medium text-zinc-900 dark:text-zinc-100"
                            data-testid="remaining-count"
                        >
                            {remainingCount}
                        </span>
                        remaining
                    </div>
                </header>

                <main className="flex flex-1 flex-col items-center justify-start p-4 max-md:pt-2 sm:justify-center">
                    <div className="w-full max-w-xl space-y-8">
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
                        />
                    </div>
                </main>
            </div>

            <AutomationRulesDialog
                open={rulesDialogOpen}
                onOpenChange={handleRulesDialogClose}
            />
            {automateDialog}
        </>
    );
}
