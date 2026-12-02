import { ApplyAutomationRuleFlow } from '@/components/automation-rules/apply-automation-rule-flow';
import type { AutomationRule } from '@/types/automation-rule';
import type { ServerTransaction } from '@/types/transaction';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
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
