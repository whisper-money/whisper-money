import { type PaywallSource } from '@/components/subscription/subscription-offer';
import { pricingFixture as pricing } from '@/lib/pricing-fixture';
import { act, fireEvent, render, screen } from '@testing-library/react';
import type React from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import Paywall from './paywall';

const emptyStats = {
    accountsCount: 3,
    transactionsCount: 1284,
    categoriesCount: 12,
    rulesCount: 5,
    connectionsCount: 3,
    uncategorizedCount: 214,
    manualAccountsCount: 3,
    // Noon on the machine's own clock: the page shows the reader's day, and a
    // UTC instant near midnight is already another day east or west of it.
    endedAt: new Date(2025, 7, 12, 12).toISOString(),
};

const latamPricing = {
    ...pricing,
    latam: {
        plans: {
            monthly: { ...pricing.plans.monthly, price: 3.99 },
            yearly: { ...pricing.plans.yearly, price: 23.88 },
        },
        timezones: null,
    },
    offeredTier: 'latam',
};

const noTrialPricing = {
    ...pricing,
    plans: {
        monthly: { ...pricing.plans.monthly, trial_days: 0 },
        yearly: { ...pricing.plans.yearly, trial_days: 0 },
    },
};

const mocks = vi.hoisted(() => ({
    latam: { current: false },
    noTrial: { current: false },
    visit: vi.fn(),
    post: vi.fn(),
    httpPost: vi.fn(),
    captureEvent: vi.fn(),
    props: {
        canUseFreePlan: false,
        canEscapeToFreePlan: false,
        canManageConnectionsForFreePlan: false,
        source: 'paywall' as PaywallSource,
        stats: {
            accountsCount: 3,
            transactionsCount: 1284,
            categoriesCount: 12,
            rulesCount: 5,
            connectionsCount: 3,
            uncategorizedCount: 214,
            manualAccountsCount: 3,
            endedAt: new Date(2025, 7, 12, 12).toISOString(),
        },
    },
}));

vi.mock('@/lib/posthog', () => ({ captureEvent: mocks.captureEvent }));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

// The paywall shell renders the app logo, which reads the privacy-mode
// context the real app provides app-wide from app.tsx.
vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({
        isPrivacyModeEnabled: false,
        togglePrivacyMode: vi.fn(),
    }),
}));

vi.mock('@inertiajs/react', async () => ({
    Head: ({ title }: { title: string }) => <title>{title}</title>,
    Link: ({
        href,
        children,
    }: {
        href: string | { url: string };
        children: React.ReactNode;
    }) => <a href={typeof href === 'string' ? href : href.url}>{children}</a>,
    router: { visit: mocks.visit, post: mocks.post, flushAll: vi.fn() },
    useHttp: (await import('@/lib/use-http.fixture')).fakeUseHttp(
        mocks.httpPost,
    ),
    usePage: () => ({
        props: {
            auth: { user: { id: '1', name: 'Ada', email: 'ada@example.test' } },
            locale: 'en',
            pricing: mocks.latam.current
                ? latamPricing
                : mocks.noTrial.current
                  ? noTrialPricing
                  : pricing,
            ...mocks.props,
        },
    }),
}));

describe('Paywall', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.latam.current = false;
        mocks.noTrial.current = false;
        mocks.httpPost.mockResolvedValue(undefined);
        mocks.props.canUseFreePlan = false;
        mocks.props.canEscapeToFreePlan = false;
        mocks.props.canManageConnectionsForFreePlan = false;
        mocks.props.source = 'paywall';
        mocks.props.stats = { ...emptyStats };
    });

    it('always offers a way out to billing, account deletion and log out', () => {
        render(<Paywall />);

        expect(
            screen.getByRole('link', { name: 'Manage billing' }),
        ).toHaveAttribute('href', '/settings/billing');
        expect(
            screen.getByRole('link', { name: 'Delete account' }),
        ).toHaveAttribute('href', '/settings/delete-account');
        expect(screen.getByRole('link', { name: 'Log out' })).toHaveAttribute(
            'href',
            '/logout',
        );
    });

    it('starts on the configured default plan and carries it into checkout', () => {
        render(<Paywall />);

        expect(screen.getByTestId('start-plan')).toHaveAttribute(
            'href',
            expect.stringContaining('plan=yearly'),
        );
    });

    it('attributes the checkout to the paywall', () => {
        render(<Paywall />);

        expect(screen.getByTestId('start-plan')).toHaveAttribute(
            'href',
            expect.stringMatching(/[?&]source=paywall(&|$)/),
        );
    });

    it('credits the checkout to the prompt that sent the user here', () => {
        mocks.props.source = 'custom_dashboard';

        render(<Paywall />);

        expect(mocks.captureEvent).toHaveBeenCalledWith('paywall_viewed', {
            gate: 'hard',
            source: 'custom_dashboard',
            price_tier: 'standard',
        });

        fireEvent.click(screen.getByTestId('start-plan'));

        expect(screen.getByTestId('start-plan')).toHaveAttribute(
            'href',
            expect.stringMatching(/[?&]source=custom_dashboard(&|$)/),
        );
        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'paywall_checkout_started',
            {
                gate: 'hard',
                source: 'custom_dashboard',
                plan: 'yearly',
                preselected_plan: 'yearly',
                price_tier: 'standard',
            },
        );
    });

    it('carries the plan the user picks into checkout', () => {
        render(<Paywall />);

        fireEvent.click(screen.getByText('Monthly'));

        expect(screen.getByTestId('start-plan')).toHaveAttribute(
            'href',
            expect.stringContaining('plan=monthly'),
        );
    });

    it('reports the checkout with the plan preselected on screen', () => {
        render(<Paywall />);

        fireEvent.click(screen.getByText('Monthly'));
        fireEvent.click(screen.getByTestId('start-plan'));

        expect(screen.getByTestId('start-plan')).toHaveAttribute(
            'href',
            expect.stringContaining('preselected_plan=yearly'),
        );
        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'paywall_checkout_started',
            {
                gate: 'hard',
                source: 'paywall',
                plan: 'monthly',
                preselected_plan: 'yearly',
                price_tier: 'standard',
            },
        );
    });

    it('promises the reminder before the first charge', () => {
        render(<Paywall />);

        expect(
            screen.getByText(
                'We’ll email you 3 days before the first charge. Cancel anytime from Settings.',
            ),
        ).toBeInTheDocument();
    });

    it('renders the price the server hands over', () => {
        render(<Paywall />);

        // The page states the monthly equivalent and the real yearly charge
        // rather than a price of its own.
        expect(
            screen.getByText('€4.50/month, billed as €53.94 a year'),
        ).toBeInTheDocument();
        expect(screen.getByText('€8.99 a month')).toBeInTheDocument();
    });

    // The trial is on the button, so it is readable with the plan rows
    // scrolled off or hidden behind the sticky footer.
    it('names the trial on the button that starts it', () => {
        render(<Paywall />);

        expect(screen.getByTestId('start-plan')).toHaveTextContent(
            'Start Standard — free for 14 days',
        );

        fireEvent.click(screen.getByText('Monthly'));

        expect(screen.getByTestId('start-plan')).toHaveTextContent(
            'Start Standard — free for 7 days',
        );
    });

    /**
     * The soft gate is the only one a signup can reach now: a bank and the AI
     * both need a plan before they can be switched on, so nobody arrives here
     * with something to be cut off from.
     */
    describe('soft gate', () => {
        beforeEach(() => {
            mocks.props.canUseFreePlan = true;
        });

        it('offers the trial of the preselected plan, and counts what is in', () => {
            render(<Paywall />);

            expect(
                screen.getByText('Try Standard free for 14 days'),
            ).toBeInTheDocument();
            expect(
                screen.getByText(
                    '1,284 transactions are in. Standard sorts them for you and brings the new ones in on their own.',
                ),
            ).toBeInTheDocument();

            // Comparing plans does not rewrite the headline.
            fireEvent.click(screen.getByText('Monthly'));

            expect(
                screen.getByText('Try Standard free for 14 days'),
            ).toBeInTheDocument();
        });

        it('says a single movement in the singular', () => {
            mocks.props.stats = { ...emptyStats, transactionsCount: 1 };

            render(<Paywall />);

            expect(
                screen.getByText(
                    '1 transaction is in. Standard sorts it for you and brings the new ones in on their own.',
                ),
            ).toBeInTheDocument();
        });

        it('names no count when nothing is in yet', () => {
            mocks.props.stats = { ...emptyStats, transactionsCount: 0 };

            render(<Paywall />);

            expect(
                screen.getByText(
                    'Standard sorts your transactions for you and brings the new ones in on their own.',
                ),
            ).toBeInTheDocument();
        });

        it('argues with the user’s own data', () => {
            render(<Paywall />);

            expect(screen.getByText('With your data')).toBeInTheDocument();
            expect(
                screen.getByText('214 transactions without a category'),
            ).toBeInTheDocument();
            expect(
                screen.getByText('3 accounts you update by hand'),
            ).toBeInTheDocument();
            expect(
                screen.getByText(
                    'Connect the bank and new transactions arrive every day',
                ),
            ).toBeInTheDocument();
            expect(
                screen.queryByText('Free keeps working'),
            ).not.toBeInTheDocument();
        });

        it('shows each row only when there is something to count', () => {
            mocks.props.stats = {
                ...emptyStats,
                uncategorizedCount: 0,
                manualAccountsCount: 1,
            };

            render(<Paywall />);

            expect(
                screen.queryByText(/without a category/),
            ).not.toBeInTheDocument();
            expect(
                screen.getByText('1 account you update by hand'),
            ).toBeInTheDocument();
        });

        it('sells a broker or an exchange on the latam price, not a bank', () => {
            mocks.latam.current = true;

            render(<Paywall />);

            expect(
                screen.getByText(
                    'Connect your broker or exchange and new transactions arrive on their own',
                ),
            ).toBeInTheDocument();
        });

        it('says that the data is never sold, and gives no user counts', () => {
            render(<Paywall />);

            expect(
                screen.getByText('Your data is never sold or shared.'),
            ).toBeInTheDocument();
            expect(screen.queryByText(/people/)).not.toBeInTheDocument();
        });

        it('names the trial on the button, which goes to the paywall checkout', () => {
            render(<Paywall />);

            const cta = screen.getByTestId('start-plan');

            expect(cta).toHaveTextContent('Start my 14-day free trial');
            expect(cta).toHaveAttribute(
                'href',
                expect.stringMatching(/[?&]source=paywall(&|$)/),
            );

            fireEvent.click(screen.getByText('Monthly'));

            expect(screen.getByTestId('start-plan')).toHaveTextContent(
                'Start my 7-day free trial',
            );
        });

        it('keeps the way out on screen from the first paint', () => {
            render(<Paywall />);

            expect(screen.getByTestId('carry-on-free')).toHaveTextContent(
                'Carry on free',
            );
        });

        it('says what happens before the first charge', () => {
            render(<Paywall />);

            expect(
                screen.getByText(
                    'Free for 14 days, then €53.94 a year. Cancel before then and you are not charged.',
                ),
            ).toBeInTheDocument();
            expect(
                screen.getAllByText(
                    'We’ll email you 3 days before the first charge. Cancel anytime from Settings.',
                ),
            ).toHaveLength(1);
        });

        it('promises no trial when the plan has none', () => {
            mocks.noTrial.current = true;

            render(<Paywall />);

            expect(screen.getByText('Try Standard')).toBeInTheDocument();
            expect(screen.getByTestId('start-plan')).toHaveTextContent(
                'Start Standard',
            );
            expect(
                screen.queryByText(/We’ll email you 3 days before/),
            ).not.toBeInTheDocument();
        });

        it('marks its events as the personalized screen', () => {
            render(<Paywall />);

            fireEvent.click(screen.getByTestId('start-plan'));

            expect(mocks.captureEvent).toHaveBeenCalledWith(
                'paywall_checkout_started',
                {
                    gate: 'soft',
                    source: 'paywall',
                    plan: 'yearly',
                    preselected_plan: 'yearly',
                    price_tier: 'standard',
                    variant: 'personalized',
                },
            );
        });

        it('asks why before walking out, with nothing to confirm', () => {
            mocks.props.canEscapeToFreePlan = true;

            render(<Paywall />);

            fireEvent.click(screen.getByTestId('carry-on-free'));

            // Nothing to disconnect, so nothing to confirm: only the survey.
            expect(screen.getByTestId('free-plan-survey')).toBeInTheDocument();
            expect(mocks.visit).not.toHaveBeenCalled();
            expect(mocks.post).not.toHaveBeenCalled();
        });

        it('walks out to the dashboard when the survey is skipped', () => {
            render(<Paywall />);

            fireEvent.click(screen.getByTestId('carry-on-free'));
            fireEvent.click(screen.getByTestId('free-plan-survey-skip'));

            expect(mocks.visit).toHaveBeenCalledWith('/dashboard');
            expect(mocks.httpPost).not.toHaveBeenCalled();
        });

        it('does not ask twice when walking out has to be retried', () => {
            render(<Paywall />);

            fireEvent.click(screen.getByTestId('carry-on-free'));
            fireEvent.click(screen.getByTestId('free-plan-survey-skip'));
            fireEvent.click(screen.getByTestId('carry-on-free'));

            expect(mocks.visit).toHaveBeenCalledTimes(2);
            expect(
                screen.queryByTestId('free-plan-survey'),
            ).not.toBeInTheDocument();
        });

        it('stores the answer from the soft gate, without a gate, then walks out', async () => {
            render(<Paywall />);

            fireEvent.click(screen.getByTestId('carry-on-free'));
            fireEvent.click(
                screen.getByTestId('free-plan-survey-reason-too_expensive'),
            );

            await act(async () => {
                fireEvent.click(screen.getByTestId('free-plan-survey-send'));
            });

            expect(mocks.httpPost).toHaveBeenCalledWith(
                '/subscribe/free-plan/survey',
                { reason: 'too_expensive', details: '' },
            );
            expect(mocks.visit).toHaveBeenCalledWith('/dashboard');
        });

        it('names what free keeps and what the plan adds when there is nothing to count', () => {
            mocks.props.stats = {
                ...emptyStats,
                uncategorizedCount: 0,
                manualAccountsCount: 0,
            };

            render(<Paywall />);

            expect(
                screen.queryByText('With your data'),
            ).not.toBeInTheDocument();

            expect(screen.getByText('Free keeps working')).toBeInTheDocument();
            expect(
                screen.getByText('Standard adds the tedious part'),
            ).toBeInTheDocument();
        });

        it('reports the gate it rendered so the free door can be measured', () => {
            render(<Paywall />);

            expect(mocks.captureEvent).toHaveBeenCalledWith('paywall_viewed', {
                gate: 'soft',
                source: 'paywall',
                price_tier: 'standard',
                variant: 'personalized',
            });

            fireEvent.click(screen.getByTestId('carry-on-free'));

            expect(mocks.captureEvent).toHaveBeenCalledWith(
                'paywall_free_plan_chosen',
            );
        });
    });

    /**
     * Someone who paid and stopped. Unreachable for a new signup, kept for the
     * users who are already in it.
     */
    describe('former subscriber', () => {
        beforeEach(() => {
            mocks.props.canManageConnectionsForFreePlan = true;
        });

        it('says what stopped, when, and what is still theirs', () => {
            render(<Paywall />);

            expect(screen.getByText('Your plan ended')).toBeInTheDocument();
            expect(
                screen.getByText(
                    /Your 3 accounts stopped syncing on August 12/,
                ),
            ).toBeInTheDocument();
            expect(screen.getByText('1,284 transactions')).toBeInTheDocument();
            expect(
                screen.getByText('Still here, still categorised'),
            ).toBeInTheDocument();
            expect(screen.getByText('5 rules')).toBeInTheDocument();
        });

        it('keeps its own screen, without the soft gate’s argument', () => {
            render(<Paywall />);

            expect(screen.getByTestId('start-plan')).toHaveTextContent(
                'Start Standard — free for 14 days',
            );
            expect(
                screen.queryByText('With your data'),
            ).not.toBeInTheDocument();
            expect(
                screen.queryByText('Your data is never sold or shared.'),
            ).not.toBeInTheDocument();
            // One reminder, under the button, as #1285 placed it.
            expect(
                screen.getAllByText(/We’ll email you 3 days before/),
            ).toHaveLength(1);
            expect(mocks.captureEvent).toHaveBeenCalledWith('paywall_viewed', {
                gate: 'former-subscriber',
                source: 'paywall',
                price_tier: 'standard',
            });
        });

        // Losing the date should cost the sentence the date, not the sentence.
        it('still reads when the end date is missing', () => {
            mocks.props.stats = { ...emptyStats, endedAt: null };

            render(<Paywall />);

            expect(
                screen.getByText(
                    /Your 3 accounts stopped syncing\. Everything you imported/,
                ),
            ).toBeInTheDocument();
        });

        it('keeps support reachable and holds the free door shut', () => {
            render(<Paywall />);

            expect(
                screen.getByRole('button', { name: /Need help\?/ }),
            ).toBeInTheDocument();
            expect(
                screen.queryByTestId('carry-on-free'),
            ).not.toBeInTheDocument();
        });

        it('sends the free door through the confirmation, never straight out', () => {
            mocks.props.canEscapeToFreePlan = true;

            render(<Paywall />);

            fireEvent.click(screen.getByTestId('carry-on-free'));

            expect(mocks.post).not.toHaveBeenCalled();
            expect(mocks.visit).toHaveBeenCalledWith('/subscribe/free-plan');
            expect(mocks.captureEvent).toHaveBeenCalledWith(
                'paywall_free_plan_confirm_opened',
                { gate: 'former-subscriber' },
            );
        });
    });
});
