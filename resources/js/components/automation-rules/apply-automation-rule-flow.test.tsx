import { ApplyAutomationRuleFlow } from '@/components/automation-rules/apply-automation-rule-flow';
import type { AutomationRule } from '@/types/automation-rule';
import type { ServerTransaction } from '@/types/transaction';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
} from '@testing-library/react';
import { toast } from 'sonner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/components/ui/amount-display', () => ({
    AmountDisplay: () => null,
}));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const RULE = {
    id: 'rule-1',
    title: 'Uber',
    rules_json: {},
    action_category_id: 'transport',
    category: { id: 'transport', name: 'Transport' },
    labels: [],
} as unknown as AutomationRule;

function match(id: string, description: string): ServerTransaction {
    return {
        id,
        user_id: 'user-id',
        account_id: 'account-id',
        category_id: 'food',
        category: { id: 'food', name: 'Food' },
        description,
        transaction_date: '2026-05-22',
        amount: -1000,
        currency_code: 'USD',
        notes: null,
        source: 'imported',
    } as unknown as ServerTransaction;
}

const UBER_RIDE = match('tx-ride', 'Uber ride');
const UBER_EATS = match('tx-eats', 'Uber Eats');

function jsonResponse(body: unknown): Response {
    return {
        ok: true,
        status: 200,
        json: () => Promise.resolve(body),
    } as Response;
}

function mockFetch() {
    const fetchMock = vi.fn((url: string, init?: RequestInit) => {
        if (init?.method === 'POST') {
            return Promise.resolve(
                jsonResponse({ status: 'done', applied: 1, total: 1 }),
            );
        }

        // The only-uncategorized preview finds nothing: every Uber transaction
        // already sits in another category.
        return Promise.resolve(
            jsonResponse(
                url.includes('only_uncategorized=1')
                    ? {
                          data: [],
                          total: 0,
                          next_offset: null,
                          other_category_count: 2,
                      }
                    : {
                          data: [UBER_RIDE, UBER_EATS],
                          total: 2,
                          next_offset: null,
                          other_category_count: 0,
                      },
            ),
        );
    });

    vi.stubGlobal('fetch', fetchMock);

    return fetchMock;
}

function renderPreview() {
    return render(
        <ApplyAutomationRuleFlow
            rule={RULE}
            initialStep="preview"
            onClose={vi.fn()}
        />,
    );
}

describe('ApplyAutomationRuleFlow', () => {
    beforeEach(() => {
        vi.stubGlobal(
            'IntersectionObserver',
            vi.fn(function () {
                return { observe: vi.fn(), disconnect: vi.fn() };
            }),
        );
    });

    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('says how many matches already have another category instead of a silent zero', async () => {
        mockFetch();
        renderPreview();

        expect(
            await screen.findByText(
                '2 more matching transaction(s) already have another category.',
            ),
        ).toBeInTheDocument();
        expect(
            screen.getByText('No uncategorized transactions match this rule.'),
        ).toBeInTheDocument();
    });

    it('includes the other-category matches with one click', async () => {
        const fetchMock = mockFetch();
        renderPreview();

        fireEvent.click(await screen.findByText('Include them'));

        expect(await screen.findByText('Uber Eats')).toBeInTheDocument();
        expect(fetchMock).toHaveBeenLastCalledWith(
            expect.stringContaining('only_uncategorized=0'),
            expect.anything(),
        );
        expect(
            screen.queryByText(/already have another category/),
        ).not.toBeInTheDocument();
        expect(
            screen.getByText('Apply to 2 transaction(s)'),
        ).toBeInTheDocument();
        expect(
            screen.getByText(
                'Checked transactions that already have a category will be moved to Transport.',
            ),
        ).toBeInTheDocument();
    });

    it('sends the unticked transactions as exclusions', async () => {
        const fetchMock = mockFetch();
        renderPreview();

        fireEvent.click(await screen.findByText('Include them'));
        fireEvent.click(
            await screen.findByRole('checkbox', { name: 'Include Uber Eats' }),
        );
        fireEvent.click(screen.getByText('Apply to 1 transaction(s)'));

        await waitFor(() =>
            expect(fetchMock).toHaveBeenCalledWith(
                expect.any(String),
                expect.objectContaining({ method: 'POST' }),
            ),
        );
        const post = fetchMock.mock.calls.find(
            ([, init]) => init?.method === 'POST',
        );
        expect(JSON.parse(String(post?.[1]?.body))).toEqual({
            only_uncategorized: false,
            excluded_ids: ['tx-eats'],
        });
    });

    it('disables apply once every match is unticked', async () => {
        mockFetch();
        renderPreview();

        fireEvent.click(await screen.findByText('Include them'));
        fireEvent.click(
            await screen.findByRole('checkbox', { name: 'Include Uber Eats' }),
        );
        fireEvent.click(
            screen.getByRole('checkbox', { name: 'Include Uber ride' }),
        );

        expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();
    });
});

type Poll = { status: string; processed?: number; applied?: number };

const FAILED_TOAST = 'Failed to apply rule to transactions.';

/** A queued apply whose polls answer in turn, the last one for ever. */
function mockQueuedApply(...polls: (Poll | Error | Promise<Response>)[]) {
    let polled = 0;
    const fetchMock = vi.fn((url: string, init?: RequestInit) => {
        if (init?.method === 'POST') {
            return Promise.resolve(jsonResponse({ job_id: 'job-1', total: 2 }));
        }
        if (url.includes('/status/')) {
            const poll = polls[Math.min(polled++, polls.length - 1)];
            if (poll instanceof Error) {
                return Promise.reject(poll);
            }
            return poll instanceof Promise
                ? poll
                : Promise.resolve(
                      jsonResponse({
                          processed: 0,
                          total: 2,
                          applied: 0,
                          updated: 0,
                          ...poll,
                      }),
                  );
        }
        return Promise.resolve(
            jsonResponse({
                data: [UBER_RIDE, UBER_EATS],
                total: 2,
                next_offset: null,
            }),
        );
    });
    vi.stubGlobal('fetch', fetchMock);

    return {
        polls: () =>
            fetchMock.mock.calls.filter(([url]) => url.includes('/status/'))
                .length,
    };
}

const advance = (ms: number) =>
    act(() => vi.advanceTimersByTimeAsync(ms).then(() => undefined));

/** Unticks Uber Eats and applies the rule to the rest. */
async function applyWithoutUberEats() {
    const onClose = vi.fn();
    const onApplied = vi.fn();
    const view = render(
        <ApplyAutomationRuleFlow
            rule={RULE}
            initialStep="preview"
            onClose={onClose}
            onApplied={onApplied}
        />,
    );
    await advance(0);
    fireEvent.click(
        screen.getByRole('checkbox', { name: 'Include Uber Eats' }),
    );
    fireEvent.click(screen.getByText('Apply to 1 transaction(s)'));
    await advance(0);

    return { ...view, onClose, onApplied };
}

function expectBackOnPreview() {
    expect(toast.error).toHaveBeenCalledExactlyOnceWith(FAILED_TOAST);
    expect(screen.getByText('Apply to 1 transaction(s)')).toBeEnabled();
    expect(
        screen.getByRole('checkbox', { name: 'Include Uber Eats' }),
    ).not.toBeChecked();
}

describe('ApplyAutomationRuleFlow with a queued apply', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.clearAllMocks();
        vi.spyOn(console, 'error').mockImplementation(() => {});
        vi.stubGlobal(
            'IntersectionObserver',
            vi.fn(function () {
                return { observe: vi.fn(), disconnect: vi.fn() };
            }),
        );
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
    });

    it('polls every second until done, then reports it and closes', async () => {
        const { polls } = mockQueuedApply(
            { status: 'pending' },
            { status: 'processing', processed: 1 },
            { status: 'done', processed: 2, applied: 2 },
        );
        const { onApplied, onClose } = await applyWithoutUberEats();

        expect(polls()).toBe(1);
        await advance(999);
        expect(polls()).toBe(1);
        await advance(1);
        expect(
            screen.getByText('Applying rule… 1 of 2 processed'),
        ).toBeInTheDocument();
        expect(onClose).not.toHaveBeenCalled();

        await advance(1000);
        expect(toast.success).toHaveBeenCalledExactlyOnceWith(
            'Rule applied to 2 transaction(s).',
        );
        expect(onApplied).toHaveBeenCalledOnce();
        expect(onClose).toHaveBeenCalledOnce();

        await advance(5000);
        expect(polls()).toBe(3);
        expect(toast.error).not.toHaveBeenCalled();
    });

    it('returns to the preview, choices kept, when the job fails', async () => {
        mockQueuedApply({ status: 'processing' }, { status: 'failed' });
        await applyWithoutUberEats();
        await advance(1000);

        expectBackOnPreview();
    });

    it('returns to the preview when the job never starts', async () => {
        const { polls } = mockQueuedApply({ status: 'pending' });
        await applyWithoutUberEats();

        await advance(29_000);
        expect(toast.error).not.toHaveBeenCalled();
        await advance(1000);
        expectBackOnPreview();

        await advance(5000);
        expect(polls()).toBe(31);
    });

    it('returns to the preview when a later poll throws', async () => {
        mockQueuedApply({ status: 'processing' }, new Error('offline'));
        await applyWithoutUberEats();
        await advance(1000);

        expectBackOnPreview();
    });

    it('keeps the rows on screen when the matches cannot be reloaded either', async () => {
        mockQueuedApply({ status: 'processing' });
        await applyWithoutUberEats();
        vi.stubGlobal(
            'fetch',
            vi.fn(() => Promise.reject(new Error('offline'))),
        );
        await advance(1000);

        expect(screen.getByText('Apply to 1 transaction(s)')).toBeEnabled();
        expect(
            screen.getByRole('checkbox', { name: 'Include Uber Eats' }),
        ).not.toBeChecked();
    });

    it('ticks everything again when the filter changes after a failure', async () => {
        mockQueuedApply({ status: 'failed' });
        await applyWithoutUberEats();
        expectBackOnPreview();

        fireEvent.click(
            screen.getByRole('checkbox', {
                name: 'Only apply to uncategorized',
            }),
        );
        await advance(0);

        expect(
            screen.getByRole('checkbox', { name: 'Include Uber Eats' }),
        ).toBeChecked();
    });

    it('stops polling once unmounted', async () => {
        const { polls } = mockQueuedApply({ status: 'processing' });
        const { unmount } = await applyWithoutUberEats();

        unmount();
        await advance(5000);

        expect(polls()).toBe(1);
    });

    it.each(['done', 'failed'])(
        'ignores a %s answer that lands after unmounting',
        async (status) => {
            let answer: (response: Response) => void = () => {};
            mockQueuedApply(
                new Promise<Response>((resolve) => {
                    answer = resolve;
                }),
            );
            const { unmount, onApplied, onClose } =
                await applyWithoutUberEats();

            unmount();
            answer(jsonResponse({ status, applied: 2 }));
            await advance(0);

            expect(onApplied).not.toHaveBeenCalled();
            expect(onClose).not.toHaveBeenCalled();
            expect(toast.success).not.toHaveBeenCalled();
            expect(toast.error).not.toHaveBeenCalled();
        },
    );
});
