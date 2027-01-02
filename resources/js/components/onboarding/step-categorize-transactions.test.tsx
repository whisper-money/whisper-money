import { type Category } from '@/types/category';
import { type Transaction } from '@/types/transaction';
import {
    act,
    cleanup,
    fireEvent,
    render,
    screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { StepCategorizeTransactions } from './step-categorize-transactions';

const { update } = vi.hoisted(() => ({ update: vi.fn() }));

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { update },
}));

vi.mock('@/lib/posthog', () => ({ captureEvent: vi.fn() }));

const { toast } = vi.hoisted(() => ({
    toast: { success: vi.fn(), error: vi.fn(), dismiss: vi.fn() },
}));

vi.mock('sonner', () => ({ toast }));

// The dialogs and the categorizer itself belong to the transactions page and
// are tested there; this suite is about the step's own gate.
vi.mock('@/components/automation-rules/automation-rules-dialog', () => ({
    AutomationRulesDialog: () => null,
}));

vi.mock('@/components/automation-rules/automate-categorization-dialog', () => ({
    AutomateCategorizationDialog: ({
        open,
        candidate,
    }: {
        open: boolean;
        candidate: {
            transaction: { description: string };
            category: { name: string };
        } | null;
    }) =>
        open && candidate ? (
            <div role="dialog">
                {candidate.transaction.description} → {candidate.category.name}
            </div>
        ) : null,
}));

vi.mock('@/components/automation-rules/post-save-apply-rule-prompt', () => ({
    PostSaveApplyRulePrompt: () => null,
}));

vi.mock('@/components/transactions/categorizer-card', () => ({
    CategorizerCard: ({
        transaction,
    }: {
        transaction: { description?: string } | undefined;
    }) => <div data-testid="card">{transaction?.description}</div>,
}));

vi.mock('@/components/transactions/categorizer-command', () => ({
    CategorizerCommand: ({
        onCategorySelect,
    }: {
        onCategorySelect: (category: { id: string; name: string }) => void;
    }) => (
        <button
            type="button"
            onClick={() => onCategorySelect({ id: 'category-1', name: 'Food' })}
        >
            Food
        </button>
    ),
}));

const transactions = Array.from({ length: 5 }, (_, index) => ({
    id: `transaction-${index}`,
    user_id: 'user-1',
    account_id: 'account-1',
    category_id: null,
    description: `MOVEMENT ${index}`,
    transaction_date: `2026-03-0${index + 1}`,
    amount: -1000 - index,
    currency_code: 'EUR',
    notes: null,
    source: 'imported',
    created_at: '2026-03-01T00:00:00Z',
    updated_at: '2026-03-01T00:00:00Z',
})) as unknown as Transaction[];

const categories = [
    { id: 'category-1', name: 'Food' },
] as unknown as Category[];

function renderStep(
    onComplete = vi.fn(),
    queue = transactions,
    {
        hasRealTransactions = true,
        rulesFiledTransactions = false,
    }: { hasRealTransactions?: boolean; rulesFiledTransactions?: boolean } = {},
) {
    render(
        <StepCategorizeTransactions
            categories={categories}
            accounts={[]}
            banks={[]}
            transactions={queue}
            hasRealTransactions={hasRealTransactions}
            rulesFiledTransactions={rulesFiledTransactions}
            onComplete={onComplete}
        />,
    );

    return onComplete;
}

/** One trip through the animation, which is what gates the next click. */
async function settle() {
    await act(async () => {
        await vi.advanceTimersByTimeAsync(1200);
    });
}

async function file() {
    fireEvent.click(screen.getByRole('button', { name: 'Food' }));
    await settle();
}

async function skip() {
    fireEvent.click(screen.getByRole('button', { name: /Skip/ }));
    await settle();
}

const continueButton = () => screen.getByRole('button', { name: 'Continue' });

describe('StepCategorizeTransactions gate', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        update.mockResolvedValue(undefined);
        toast.success.mockReset();
        toast.dismiss.mockReset();
    });

    afterEach(() => {
        vi.useRealTimers();
        update.mockReset();
    });

    // The minimum is min(5, what is left), so one is an ordinary case — the
    // AI step often leaves exactly one behind — and it read "File 1 transactions".
    it('asks for a single movement in the singular', async () => {
        renderStep(vi.fn(), transactions.slice(0, 1));
        await act(async () => {});

        expect(screen.queryByText(/File 1 transactions/)).toBeNull();
        expect(
            screen.getByText('File one transaction to carry on'),
        ).toBeTruthy();
    });

    it('opens only once the minimum has really been categorized', async () => {
        renderStep();
        await act(async () => {});

        expect(continueButton()).toBeDisabled();

        for (let filed = 0; filed < 4; filed++) {
            await file();
            expect(continueButton()).toBeDisabled();
        }

        await file();
        expect(continueButton()).toBeEnabled();
    });

    // The hole this PR closes: skipping advanced the index, so running the
    // queue out used to count as finishing the step with nothing categorized.
    it('stays shut when every movement is skipped instead', async () => {
        renderStep();
        await act(async () => {});

        for (let skipped = 0; skipped < 6; skipped++) {
            await skip();
        }

        expect(continueButton()).toBeDisabled();
    });

    // ...and the promise the footer makes: a skip brings another one round
    // rather than leaving the step with an empty screen.
    it('brings another movement round when one is skipped', async () => {
        renderStep();
        await act(async () => {});

        const first = screen.getByTestId('card').textContent;

        await skip();

        const second = screen.getByTestId('card').textContent;
        expect(second).not.toBe('');
        expect(second).not.toBe(first);
    });

    // Filing five in a row used to stack five twelve-second toasts, and three
    // of them were still on screen two steps later, over the close screen and
    // then the paywall. One at a time, a short life, and gone with the step.
    it('keeps its confirmations to one, short-lived and no longer than the step', async () => {
        toast.success.mockReturnValueOnce('first').mockReturnValueOnce('last');
        renderStep();
        await act(async () => {});

        await file();
        await file();

        expect(toast.dismiss.mock.calls).toEqual([['first']]);
        expect(toast.success.mock.calls[0][1].duration).toBeLessThan(5000);

        cleanup();

        expect(toast.dismiss.mock.calls).toEqual([['first'], ['last']]);
    });

    // The button did nothing here: the step never rendered the dialog.
    it('opens the rule dialog from the confirmation, in place of the rules hint', async () => {
        renderStep();
        await act(async () => {});
        const filed = screen.getByTestId('card').textContent;

        await file();
        expect(screen.getByText('Got it')).toBeTruthy();
        act(() => toast.success.mock.calls[0][1].action.onClick());

        expect(screen.getByRole('dialog').textContent).toBe(`${filed} → Food`);
        expect(screen.queryByText('Got it')).toBeNull();
    });
});

describe('StepCategorizeTransactions copy', () => {
    afterEach(() => {
        cleanup();
    });

    it('does not credit the rules when none ran', async () => {
        renderStep();
        await act(async () => {});

        expect(screen.queryByText(/The rules couldn’t place/)).toBeNull();
        expect(
            screen.getByText(
                'These still need a category. File 5 of them and we carry on — when one repeats, we offer to turn it into a rule.',
            ),
        ).toBeTruthy();
    });

    it('says the rules could not place these when rules did run', async () => {
        renderStep(vi.fn(), transactions, { rulesFiledTransactions: true });
        await act(async () => {});

        expect(
            screen.getByText(
                'The rules couldn’t place these on their own. File 5 of them and we carry on — when one repeats, we offer to turn it into a rule.',
            ),
        ).toBeTruthy();
    });

    it('never promises a filed movement is never asked about again', async () => {
        renderStep();
        await act(async () => {});

        expect(screen.queryByText(/never ask about again/)).toBeNull();
    });

    it('moves on by itself when nothing real came in', async () => {
        const onComplete = renderStep(vi.fn(), [], {
            hasRealTransactions: false,
        });
        await act(async () => {});

        expect(onComplete).toHaveBeenCalledOnce();
        expect(screen.queryByText('Nothing left to teach us')).toBeNull();
    });

    it('does not credit the rules when everything arrived with a category', async () => {
        const onComplete = renderStep(vi.fn(), []);
        await act(async () => {});

        expect(onComplete).not.toHaveBeenCalled();
        expect(
            screen.getByText(
                'Every transaction you brought already has a category.',
            ),
        ).toBeTruthy();
    });

    it('credits the rules when they filed everything', async () => {
        renderStep(vi.fn(), [], { rulesFiledTransactions: true });
        await act(async () => {});

        expect(
            screen.getByText(
                'Every transaction you brought already has a category. The rules did their job.',
            ),
        ).toBeTruthy();
    });
});

describe('StepCategorizeTransactions shortcuts', () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
        cleanup();
    });

    it('skips with Alt+N and leaves Ctrl+R to the browser', async () => {
        renderStep();
        await act(async () => {});

        const first = screen.getByTestId('card').textContent;

        const reload = new KeyboardEvent('keydown', {
            key: 'r',
            code: 'KeyR',
            ctrlKey: true,
            bubbles: true,
            cancelable: true,
        });
        window.dispatchEvent(reload);
        expect(reload.defaultPrevented).toBe(false);

        fireEvent.keyDown(document.body, {
            key: 'n',
            code: 'KeyN',
            altKey: true,
        });
        await settle();

        expect(screen.getByTestId('card').textContent).not.toBe(first);
    });
});
