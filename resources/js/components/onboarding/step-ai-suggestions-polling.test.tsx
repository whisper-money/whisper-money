import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { StepAiSuggestions } from './step-ai-suggestions';

const { get, post } = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));

vi.mock('axios', () => ({
    default: { get, post, isAxiosError: () => false },
}));

vi.mock('@inertiajs/react', () => ({
    router: { reload: vi.fn() },
    usePage: () => ({
        props: { subscriptionsEnabled: true, auth: { hasProPlan: true } },
    }),
}));

const MAX_POLL_MS = 3 * 60_000;

function stateWithRun(status: string) {
    return {
        available: true,
        consented: true,
        previously_consented: true,
        requires_upgrade: false,
        eligible: true,
        transaction_count: 4000,
        estimate_count: 0,
        min_transactions: 50,
        auto_select_confidence: 0.8,
        throttled: false,
        throttled_until: null,
        run: {
            id: 'run-1',
            status,
            merchants_considered: 147,
            suggestions_count: 0,
        },
        suggestions: [],
    };
}

async function advance(ms: number) {
    await act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
    });
}

function renderStep() {
    return render(
        <StepAiSuggestions
            categories={[]}
            hasConnectedAccount={false}
            onAddAccount={vi.fn()}
            onComplete={vi.fn()}
        />,
    );
}

describe('StepAiSuggestions polling', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        get.mockResolvedValue({ data: stateWithRun('processing') });
    });

    afterEach(() => {
        vi.useRealTimers();
        get.mockReset();
        post.mockReset();
    });

    it('checks at once, then every three seconds, until the run ends', async () => {
        renderStep();

        // The load itself, and the first check right behind it.
        await advance(0);
        expect(get).toHaveBeenCalledTimes(2);

        await advance(2999);
        expect(get).toHaveBeenCalledTimes(2);
        await advance(1);
        expect(get).toHaveBeenCalledTimes(3);

        get.mockResolvedValue({ data: stateWithRun('empty') });
        await advance(3000);
        expect(screen.getByText('Nothing worth a rule')).toBeInTheDocument();
        expect(get).toHaveBeenCalledTimes(4);

        await advance(30_000);
        expect(get).toHaveBeenCalledTimes(4);
    });

    it('keeps checking through failed requests', async () => {
        renderStep();
        await advance(0);

        get.mockRejectedValue(new Error('offline'));
        await advance(60_000);
        expect(screen.getByText('Reading your merchants')).toBeInTheDocument();

        get.mockResolvedValue({ data: stateWithRun('empty') });
        await advance(3000);
        expect(screen.getByText('Nothing worth a rule')).toBeInTheDocument();
    });

    it('gives up at the deadline when every check fails, and a retry gets a new one', async () => {
        renderStep();
        await advance(0);

        get.mockRejectedValue(new Error('offline'));
        await advance(MAX_POLL_MS - 1);
        expect(screen.getByText('Reading your merchants')).toBeInTheDocument();
        await advance(3000);
        expect(screen.getByText('That didn’t finish')).toBeInTheDocument();

        const checks = get.mock.calls.length;
        await advance(30_000);
        expect(get).toHaveBeenCalledTimes(checks);

        post.mockResolvedValue({ data: stateWithRun('processing') });
        fireEvent.click(screen.getByText('Try again'));
        await advance(0);
        expect(get).toHaveBeenCalledTimes(checks + 1);
        await advance(MAX_POLL_MS - 1);
        expect(screen.getByText('Reading your merchants')).toBeInTheDocument();
    });

    it('stops checking once the user has left the step', async () => {
        const { unmount } = renderStep();
        await advance(0);
        const checks = get.mock.calls.length;

        unmount();
        await advance(30_000);
        expect(get).toHaveBeenCalledTimes(checks);
    });
});
