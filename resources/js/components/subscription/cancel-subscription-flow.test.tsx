import { act, fireEvent, render, screen } from '@testing-library/react';
import type React from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
    CancelSubscriptionFlow,
    type CancellationFlowAnswer,
    type CancellationOffer,
    type CancellationReason,
} from './cancel-subscription-flow';

const mocks = vi.hoisted(() => ({
    post: vi.fn(),
    routerPost: vi.fn(),
    captureEvent: vi.fn(),
    errors: {} as Record<string, string>,
}));

vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }));
vi.mock('@/lib/posthog', () => ({ captureEvent: mocks.captureEvent }));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock('@/components/support-dialog', () => ({
    SupportDialog: ({ open }: { open: boolean }) =>
        open ? <div data-testid="support-dialog" /> : null,
}));

vi.mock('@inertiajs/react', async () => {
    const { fakeUseHttp } = await import('@/lib/use-http.fixture');

    return {
        useHttp: fakeUseHttp(mocks.post),
        router: { post: mocks.routerPost },
        usePage: () => ({
            props: { auth: { user: { id: 'user-1' } }, errors: mocks.errors },
        }),
        Link: ({
            children,
            href,
            ...props
        }: React.AnchorHTMLAttributes<HTMLAnchorElement>) => (
            <a href={href} {...props}>
                {children}
            </a>
        ),
    };
});

const COUPON: CancellationOffer = {
    offer: 'retention_coupon',
    percentOff: 30,
    months: 3,
    savedAmount: 8.09,
};
const YEARLY: CancellationOffer = {
    offer: 'switch_to_yearly',
    price: 53.94,
    savings: 53.94,
};
const PAUSE: CancellationOffer = {
    offer: 'pause',
    startsAt: new Date(2026, 10, 25, 12).toISOString(),
    price: 8.99,
    options: [
        { months: 1, resumesAt: new Date(2026, 11, 25, 12).toISOString() },
        { months: 2, resumesAt: new Date(2027, 0, 25, 12).toISOString() },
        { months: 3, resumesAt: new Date(2027, 1, 25, 12).toISOString() },
    ],
};
const SWITCH_TO_MONTHLY: CancellationOffer = {
    offer: 'switch_to_monthly',
    switchesAt: new Date(2027, 1, 14, 12).toISOString(),
    price: 8.99,
    yearlyPrice: 53.94,
};
const EXTEND_TRIAL: CancellationOffer = {
    offer: 'extend_trial',
    days: 14,
    // Noon on the machine's own clock: the page shows the reader's day, and a
    // UTC instant near midnight is already another day east or west of it.
    trialEndsAt: new Date(2026, 11, 9, 12).toISOString(),
};

function answerWith(
    offers: CancellationOffer[],
    overrides: Partial<CancellationFlowAnswer> = {},
): CancellationFlowAnswer {
    return {
        id: 'answer-1',
        offers,
        endsAt: new Date(2026, 10, 25, 12).toISOString(),
        onTrial: false,
        paused: false,
        ...overrides,
    };
}

function renderFlow(onOpenChange = vi.fn()) {
    render(
        <CancelSubscriptionFlow
            open
            onOpenChange={onOpenChange}
            onTrial={false}
            currency="EUR"
            locale="en"
        />,
    );

    return onOpenChange;
}

async function answer(reason: CancellationReason, details?: string) {
    fireEvent.click(screen.getByTestId(`cancel-flow-reason-${reason}`));

    if (details !== undefined) {
        fireEvent.change(screen.getByTestId('cancel-flow-details'), {
            target: { value: details },
        });
    }

    await act(async () => {
        fireEvent.click(screen.getByTestId('cancel-flow-continue'));
    });
}

function eventsNamed(name: string): unknown[] {
    return mocks.captureEvent.mock.calls
        .filter(([event]) => event === name)
        .map(([, properties]) => properties);
}

describe('CancelSubscriptionFlow', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.errors = {};
        mocks.routerPost.mockImplementation(
            (
                _url: string,
                _data: unknown,
                options: { onSuccess?: (page: unknown) => void },
            ) => options.onSuccess?.({ props: { flash: {} } }),
        );
    });

    it('asks one question, with every reason as a choice', () => {
        renderFlow();

        expect(screen.getByText('Help us improve')).toBeInTheDocument();
        expect(screen.getAllByRole('radio')).toHaveLength(9);
        expect(screen.getByTestId('cancel-flow-continue')).toBeDisabled();
    });

    it('sends the reason and the words, and reports only the reason', async () => {
        mocks.post.mockResolvedValue(answerWith([]));
        renderFlow();

        await answer('other', 'I only track cash');

        expect(mocks.post).toHaveBeenCalledWith(
            '/settings/billing/cancellation',
            {
                reason: 'other',
                details: 'I only track cash',
            },
        );
        expect(eventsNamed('cancel_flow_reason_selected')).toEqual([
            { on_trial: false, reason: 'other', has_details: true },
        ]);
    });

    it('reports an answer without words, even when only spaces were typed', async () => {
        mocks.post.mockResolvedValue(answerWith([]));
        renderFlow();

        await answer('not_using_enough', '   ');

        expect(eventsNamed('cancel_flow_reason_selected')).toEqual([
            { on_trial: false, reason: 'not_using_enough', has_details: false },
        ]);
    });

    it('asks nothing more until a reason is chosen', () => {
        renderFlow();

        expect(screen.queryByTestId('cancel-flow-details')).toBeNull();
    });

    it.each<[CancellationReason, string]>([
        ['switching_app', 'Which app are you moving to?'],
        ['too_complex', 'What was hard to use?'],
        ['missing_feature', "What's missing?"],
        ['other', 'Tell us what happened'],
    ])(
        'asks a question of its own for %s, as a visible label',
        (reason, question) => {
            renderFlow();

            fireEvent.click(screen.getByTestId(`cancel-flow-reason-${reason}`));

            expect(screen.getByLabelText(question)).toBe(
                screen.getByTestId('cancel-flow-details'),
            );
            expect(screen.getByText(question)).toBeVisible();
        },
    );

    it('puts the question right under the chosen reason', () => {
        renderFlow();

        fireEvent.click(screen.getByTestId('cancel-flow-reason-switching_app'));

        const chosen = screen
            .getByTestId('cancel-flow-reason-switching_app')
            .closest('label');

        expect(chosen?.nextElementSibling).toContainElement(
            screen.getByTestId('cancel-flow-details'),
        );
    });

    it('keeps the words optional, and nudges harder for something else', () => {
        renderFlow();

        fireEvent.click(screen.getByTestId('cancel-flow-reason-too_complex'));
        expect(screen.getByText('Optional answer')).toBeInTheDocument();
        expect(screen.getByTestId('cancel-flow-continue')).toBeEnabled();

        fireEvent.click(screen.getByTestId('cancel-flow-reason-other'));
        expect(
            screen.getByText('Optional, but even one line helps us improve.'),
        ).toBeInTheDocument();
        expect(screen.getByTestId('cancel-flow-continue')).toBeEnabled();
    });

    it('keeps what was typed when another reason is chosen', () => {
        renderFlow();

        fireEvent.click(screen.getByTestId('cancel-flow-reason-other'));
        fireEvent.change(screen.getByTestId('cancel-flow-details'), {
            target: { value: 'Moving to a spreadsheet' },
        });
        fireEvent.click(screen.getByTestId('cancel-flow-reason-switching_app'));

        expect(screen.getByTestId('cancel-flow-details')).toHaveValue(
            'Moving to a spreadsheet',
        );
    });

    it.each<[CancellationReason, CancellationOffer, RegExp]>([
        ['too_expensive', COUPON, /30% off for the next 3 months/],
        ['missing_feature', { offer: 'support' }, /help you sort it out/],
        [
            'bank_connection_problems',
            { offer: 'support' },
            /help you sort it out/,
        ],
        ['too_complex', { offer: 'support' }, /help you sort it out/],
    ])(
        'shows the offer the server matched to %s, with a way past it',
        async (reason, offer, title) => {
            mocks.post.mockResolvedValue(answerWith([offer]));
            renderFlow();

            await answer(reason);

            expect(screen.getByText(title)).toBeInTheDocument();
            expect(
                screen.getByText('No thanks, continue cancelling'),
            ).toBeInTheDocument();
            expect(eventsNamed('cancel_flow_offer_shown')).toEqual([
                { on_trial: false, offer: offer.offer },
            ]);
        },
    );

    it.each<CancellationReason>([
        'not_using_enough',
        'just_trying',
        'switching_app',
        'dont_trust_bank',
        'other',
    ])('goes straight to the confirmation for %s', async (reason) => {
        mocks.post.mockResolvedValue(answerWith([]));
        renderFlow();

        await answer(reason);

        expect(
            screen.getByText('Your plan stays on until Nov 25, 2026'),
        ).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_shown')).toEqual([]);
    });

    it('quotes the saving of the discount in the currency', async () => {
        mocks.post.mockResolvedValue(answerWith([COUPON]));
        renderFlow();

        await answer('too_expensive');

        expect(screen.getByText(/Stay and save €8\.09/)).toBeInTheDocument();
    });

    it('shows the yearly fallback after the discount is declined, then the confirmation', async () => {
        mocks.post.mockResolvedValue(answerWith([COUPON, YEARLY]));
        renderFlow();

        await answer('too_expensive');
        fireEvent.click(screen.getByTestId('cancel-flow-decline'));

        expect(
            screen.getByText('Pay yearly and save €53.94'),
        ).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('cancel-flow-decline'));

        expect(screen.getByTestId('cancel-flow-confirm')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_declined')).toEqual([
            { on_trial: false, offer: 'retention_coupon' },
            { on_trial: false, offer: 'switch_to_yearly' },
        ]);
    });

    it.each<[CancellationOffer, string]>([
        [COUPON, '/settings/billing/cancellation/answer-1/retention-coupon'],
        [YEARLY, '/settings/billing/cancellation/answer-1/switch-to-yearly'],
        [EXTEND_TRIAL, '/settings/billing/cancellation/answer-1/extend-trial'],
    ])('takes a saving offer and closes', async (offer, url) => {
        mocks.post.mockResolvedValue(answerWith([offer]));
        const onOpenChange = renderFlow();

        await answer('too_expensive');
        fireEvent.click(screen.getByTestId('cancel-flow-accept'));

        expect(mocks.routerPost).toHaveBeenCalledWith(
            url,
            {},
            expect.anything(),
        );
        expect(eventsNamed('cancel_flow_offer_accepted')).toEqual([
            { on_trial: false, offer: offer.offer },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
        expect(eventsNamed('cancel_flow_abandoned')).toEqual([]);
    });

    it('offers a trial two more weeks, with the day it would end', async () => {
        mocks.post.mockResolvedValue(answerWith([EXTEND_TRIAL]));
        renderFlow();

        await answer('not_using_enough');

        expect(
            screen.getByText('14 more days of free trial'),
        ).toBeInTheDocument();
        expect(
            screen.getByText(/Your trial would end on Dec 9, 2026 instead/),
        ).toBeInTheDocument();
        expect(screen.getByTestId('cancel-flow-accept')).toHaveTextContent(
            'Extend my trial',
        );
        expect(eventsNamed('cancel_flow_offer_shown')).toEqual([
            { on_trial: false, offer: 'extend_trial' },
        ]);

        fireEvent.click(screen.getByTestId('cancel-flow-decline'));

        expect(screen.getByTestId('cancel-flow-confirm')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_declined')).toEqual([
            { on_trial: false, offer: 'extend_trial' },
        ]);
    });

    it('offers a month of pause by default, with the day it resumes and the price', async () => {
        mocks.post.mockResolvedValue(answerWith([PAUSE]));
        renderFlow();

        await answer('not_using_enough');

        expect(screen.getByText('Pause your plan instead')).toBeInTheDocument();
        expect(
            screen.getByText(/Standard stays on until Nov 25, 2026/),
        ).toBeInTheDocument();
        expect(
            screen.getByTestId('cancel-flow-pause-resumes'),
        ).toHaveTextContent(
            'Resumes on its own on Dec 25, 2026 at €8.99 a month',
        );
        expect(screen.getByTestId('cancel-flow-accept')).toHaveTextContent(
            'Pause for 1 month',
        );
        expect(screen.getByTestId('cancel-flow-decline')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_shown')).toEqual([
            { on_trial: false, offer: 'pause' },
        ]);
    });

    it('pauses for the length picked, and reports it once applied', async () => {
        mocks.post.mockResolvedValue(answerWith([PAUSE]));
        const onOpenChange = renderFlow();

        await answer('not_using_enough');
        fireEvent.click(screen.getByTestId('cancel-flow-pause-3'));

        expect(
            screen.getByTestId('cancel-flow-pause-resumes'),
        ).toHaveTextContent('Feb 25, 2027');

        fireEvent.click(screen.getByTestId('cancel-flow-accept'));

        expect(mocks.routerPost).toHaveBeenCalledWith(
            '/settings/billing/cancellation/answer-1/pause',
            { months: 3 },
            expect.anything(),
        );
        expect(eventsNamed('cancel_flow_offer_accepted')).toEqual([
            { on_trial: false, offer: 'pause', months: 3 },
        ]);
        expect(eventsNamed('subscription_paused')).toEqual([
            { months: 3, source: 'cancel_flow' },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('goes on to the confirmation when the pause is declined', async () => {
        mocks.post.mockResolvedValue(answerWith([PAUSE]));
        renderFlow();

        await answer('not_using_enough');
        fireEvent.click(screen.getByTestId('cancel-flow-decline'));

        expect(screen.getByTestId('cancel-flow-confirm')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_declined')).toEqual([
            { on_trial: false, offer: 'pause' },
        ]);
    });

    it('offers a yearly plan the monthly price from its renewal, with both prices', async () => {
        mocks.post.mockResolvedValue(answerWith([SWITCH_TO_MONTHLY]));
        renderFlow();

        await answer('not_using_enough');

        expect(
            screen.getByText('Skip another year, pay month by month'),
        ).toBeInTheDocument();
        expect(
            screen.getByText(
                'Your paid year runs until Feb 14, 2027, unchanged. Then, instead of renewing for €53.94, you pay €8.99 a month from that day, and you can cancel any month.',
            ),
        ).toBeInTheDocument();
        expect(screen.getByTestId('cancel-flow-accept')).toHaveTextContent(
            'Switch to monthly',
        );
        expect(eventsNamed('cancel_flow_offer_shown')).toEqual([
            { on_trial: false, offer: 'switch_to_monthly' },
        ]);
    });

    it('switches to monthly, and reports it once applied', async () => {
        mocks.post.mockResolvedValue(answerWith([SWITCH_TO_MONTHLY]));
        const onOpenChange = renderFlow();

        await answer('not_using_enough');
        fireEvent.click(screen.getByTestId('cancel-flow-accept'));

        expect(mocks.routerPost).toHaveBeenCalledWith(
            '/settings/billing/cancellation/answer-1/switch-to-monthly',
            {},
            expect.anything(),
        );
        expect(eventsNamed('cancel_flow_offer_accepted')).toEqual([
            { on_trial: false, offer: 'switch_to_monthly' },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('goes on to the confirmation when the switch to monthly is declined', async () => {
        mocks.post.mockResolvedValue(answerWith([SWITCH_TO_MONTHLY]));
        renderFlow();

        await answer('not_using_enough');
        fireEvent.click(screen.getByTestId('cancel-flow-decline'));

        expect(screen.getByTestId('cancel-flow-confirm')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_declined')).toEqual([
            { on_trial: false, offer: 'switch_to_monthly' },
        ]);
    });

    it('tells a paused plan it ends today', async () => {
        mocks.post.mockResolvedValue(answerWith([], { paused: true }));
        renderFlow();

        await answer('other');

        expect(screen.getByText('Your plan ends today')).toBeInTheDocument();
        expect(
            screen.queryByText(/Your plan stays on until/),
        ).not.toBeInTheDocument();
    });

    it('counts a discount as accepted only once the server applied it', async () => {
        mocks.routerPost.mockImplementation(
            (
                _url: string,
                _data: unknown,
                options: { onHttpException?: () => boolean },
            ) => options.onHttpException?.(),
        );
        mocks.post.mockResolvedValue(answerWith([COUPON]));
        const onOpenChange = renderFlow();

        await answer('too_expensive');
        fireEvent.click(screen.getByTestId('cancel-flow-accept'));

        expect(eventsNamed('cancel_flow_offer_accepted')).toEqual([]);
        expect(onOpenChange).not.toHaveBeenCalledWith(false);
    });

    it('reports the reason only once the answer is stored', async () => {
        mocks.post.mockRejectedValue(new Error('429'));
        renderFlow();

        await answer('too_expensive');

        expect(eventsNamed('cancel_flow_reason_selected')).toEqual([]);
        expect(screen.getByTestId('cancel-flow-continue')).toBeInTheDocument();
    });

    it('opens the support dialog for a help offer', async () => {
        mocks.post.mockResolvedValue(answerWith([{ offer: 'support' }]));
        renderFlow();

        await answer('bank_connection_problems');
        fireEvent.click(screen.getByTestId('cancel-flow-accept'));

        expect(screen.getByTestId('support-dialog')).toBeInTheDocument();
        expect(eventsNamed('cancel_flow_offer_accepted')).toEqual([
            { on_trial: false, offer: 'support', action: 'contact' },
        ]);
    });

    it('explains what stops and what stays, then cancels', async () => {
        mocks.post.mockResolvedValue(answerWith([]));
        const onOpenChange = renderFlow();

        await answer('just_trying');

        expect(
            screen.getByText(/bank sync and AI categorization stop/),
        ).toBeInTheDocument();
        expect(
            screen.getByText(/stay yours, on the free plan/),
        ).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('cancel-flow-confirm'));

        expect(mocks.routerPost).toHaveBeenCalledWith(
            '/settings/billing/cancellation/answer-1/cancel',
            {},
            expect.anything(),
        );
        expect(eventsNamed('subscription_canceled_in_app')).toEqual([
            { on_trial: false, reason: 'just_trying' },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('tells a trial it will not be charged at all', async () => {
        mocks.post.mockResolvedValue(answerWith([], { onTrial: true }));
        renderFlow();

        await answer('just_trying');

        expect(
            screen.getByText(/^You won't be charged\. Nothing stops/),
        ).toBeInTheDocument();
    });

    it('counts closing before the end as abandoning, at the step it happened', async () => {
        mocks.post.mockResolvedValue(answerWith([COUPON]));
        const onOpenChange = renderFlow();

        await answer('too_expensive');
        fireEvent.keyDown(document.activeElement ?? document.body, {
            key: 'Escape',
        });

        expect(eventsNamed('cancel_flow_abandoned')).toEqual([
            { on_trial: false, step: 'offer' },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('keeps the plan from the first step', () => {
        const onOpenChange = renderFlow();

        fireEvent.click(screen.getByText('Keep my plan'));

        expect(eventsNamed('cancel_flow_abandoned')).toEqual([
            { on_trial: false, step: 'reason' },
        ]);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('shows an error the server sent back', () => {
        mocks.errors = {
            cancellation: 'This offer is no longer available on your plan.',
        };
        renderFlow();

        expect(
            screen.getByText('This offer is no longer available on your plan.'),
        ).toBeInTheDocument();
    });
});
