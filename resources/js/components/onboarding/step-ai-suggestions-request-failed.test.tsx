import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { StepAiSuggestions } from './step-ai-suggestions';

const { get, post, isRecovering } = vi.hoisted(() => ({
    get: vi.fn(),
    post: vi.fn(),
    isRecovering: vi.fn(),
}));

vi.mock('axios', () => ({
    default: {
        get,
        post,
        isAxiosError: (error: unknown) =>
            typeof error === 'object' && error !== null && 'response' in error,
    },
}));

vi.mock('@inertiajs/react', () => ({
    router: { reload: vi.fn() },
    usePage: () => ({
        props: { subscriptionsEnabled: true, auth: { hasProPlan: true } },
    }),
}));

vi.mock('@/lib/session-expiry-recovery', () => ({
    isRecoveringFromExpiredSession: isRecovering,
}));

const MAX_POLL_MS = 3 * 60_000;
const GENERATE_URL = '/ai/rule-suggestions/generate';

function stateWith(
    status: string | null,
    overrides: Record<string, unknown> = {},
) {
    return {
        available: true,
        consented: true,
        previously_consented: true,
        requires_upgrade: false,
        eligible: true,
        transaction_count: 903,
        estimate_count: 0,
        min_transactions: 50,
        auto_select_confidence: 0.8,
        throttled: false,
        throttled_until: null,
        run: status && {
            id: 'run-1',
            status,
            merchants_considered: 147,
            suggestions_count: 0,
        },
        suggestions: [],
        ...overrides,
    };
}

async function advance(ms: number) {
    await act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
    });
}

async function renderStep(state: ReturnType<typeof stateWith>) {
    get.mockResolvedValue({ data: state });

    render(
        <StepAiSuggestions
            categories={[]}
            hasConnectedAccount={false}
            onAddAccount={vi.fn()}
            onComplete={vi.fn()}
        />,
    );

    await advance(0);
}

async function click(name: string) {
    fireEvent.click(screen.getByRole('button', { name }));
    await advance(0);
}

function expectFailedScreen() {
    expect(screen.getByText('The AI couldn’t run')).toBeInTheDocument();
    expect(
        screen.getByRole('button', { name: 'Skip for now' }),
    ).toBeInTheDocument();
}

/** The retry is accepted, and the run it started is polled to its end. */
async function expectRetryToWork() {
    post.mockResolvedValue({ data: stateWith('processing') });
    get.mockResolvedValue({ data: stateWith('processing') });
    await click('Try again');
    expect(screen.getByText('Reading your merchants')).toBeInTheDocument();

    get.mockResolvedValue({ data: stateWith('empty') });
    await advance(3000);
    expect(screen.getByText('Nothing worth a rule')).toBeInTheDocument();
}

describe('StepAiSuggestions when the generate request fails', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        isRecovering.mockReturnValue(false);
    });

    afterEach(() => {
        vi.useRealTimers();
        get.mockReset();
        post.mockReset();
        isRecovering.mockReset();
    });

    it.each([
        ['a server error', { response: { status: 500 } }],
        ['a lost connection', new Error('Network Error')],
    ])('offers a way out after %s on the first run', async (_name, error) => {
        post.mockRejectedValue(error);
        await renderStep(stateWith(null));

        expect(post).toHaveBeenCalledWith(GENERATE_URL);
        expectFailedScreen();

        await expectRetryToWork();
    });

    it('offers a way out when the retry after a timeout fails', async () => {
        await renderStep(stateWith('processing'));
        await advance(MAX_POLL_MS + 3000);
        expect(screen.getByText('That didn’t finish')).toBeInTheDocument();

        post.mockRejectedValue(new Error('Network Error'));
        await click('Try again');
        expectFailedScreen();

        await expectRetryToWork();
    });

    it('does not ask again for a consent that was stored before the request failed', async () => {
        await renderStep(stateWith(null, { consented: false }));

        post.mockImplementation((url: string) =>
            url === GENERATE_URL
                ? Promise.reject(new Error('Network Error'))
                : Promise.resolve({ data: {} }),
        );
        await click('Turn it on');

        expectFailedScreen();
    });

    it('shows what the server answered when it refuses for too few movements', async () => {
        post.mockRejectedValue({
            response: {
                status: 422,
                data: stateWith(null, { eligible: false }),
            },
        });
        await renderStep(stateWith(null));

        expect(
            screen.getByText('Not enough to learn from yet'),
        ).toBeInTheDocument();
    });

    it('does not blame the AI while an expired session reloads the page', async () => {
        await renderStep(stateWith('processing'));
        await advance(MAX_POLL_MS + 3000);

        isRecovering.mockReturnValue(true);
        post.mockRejectedValue({ response: { status: 401 } });
        await click('Try again');

        expect(post).toHaveBeenCalledWith(GENERATE_URL);
        expect(screen.getByText('Reading your merchants')).toBeInTheDocument();
        expect(
            screen.queryByText('The AI couldn’t run'),
        ).not.toBeInTheDocument();
    });
});
