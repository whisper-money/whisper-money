import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { pricingFixture } from '@/lib/pricing-fixture';
import { type SpendingRise } from '@/types/dashboard';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AiConnectorNotice } from './ai-connector-notice';

const { post, get, replaceProp, captureEvent, toast, props } = vi.hoisted(
    () => ({
        replaceProp: vi.fn(),
        post: vi.fn(),
        get: vi.fn(),
        captureEvent: vi.fn(),
        toast: vi.fn(),
        props: {
            auth: { hasProPlan: true, user: { id: 'user-1' } },
            pricing: null as unknown,
            locale: 'en',
        },
    }),
);

vi.mock('sonner', () => ({ toast }));
vi.mock('@/lib/posthog', () => ({ captureEvent }));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/routes/dashboard/ai-connector', () => ({
    dismiss: { url: () => '/dismiss' },
    status: { url: () => '/status' },
}));
vi.mock('@inertiajs/react', () => ({
    router: { visit: vi.fn(), on: vi.fn(), replaceProp },
    useHttp: () => ({ post, get }),
    usePage: () => ({ props }),
}));

const finding: SpendingRise = {
    category: { name: 'Restaurants', color: 'amber' },
    currency_code: 'EUR',
    rise: 6400,
    months: [15800, 17100, 14900, 18000, 17300, 23700].map((amount, index) => ({
        month: `2026-${String(index + 7).padStart(2, '0')}`,
        amount,
    })),
    highest_since: '2026-07',
};

function renderNotice(shown: SpendingRise | null = finding) {
    return render(
        <PrivacyModeProvider>
            <AiConnectorNotice
                notice={{
                    oauth_url: 'https://whisper.money/mcp/oauth',
                    finding: shown,
                }}
            />
        </PrivacyModeProvider>,
    );
}

const click = (name: string | RegExp, role = 'button') =>
    fireEvent.click(screen.getByRole(role, { name }));

const CHATGPT_LISTING =
    'https://chatgpt.com/plugins/plugin_asdk_app_6a797ad042008191aacd29609fc539f2';
const events = () => captureEvent.mock.calls.map(([event]) => event);

const passSeconds = (seconds: number) =>
    act(() => vi.advanceTimersByTimeAsync(seconds * 1000));

describe('AiConnectorNotice', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.useRealTimers();
        localStorage.clear();
        props.auth.hasProPlan = true;
        props.pricing = pricingFixture;
        post.mockResolvedValue(undefined);
        get.mockResolvedValue({ connected: false, app: null });
    });

    it('opens with the finding, and only names the months it beats', () => {
        const { unmount } = renderNotice();

        screen.getByText("You've spent €64 more on Restaurants this month");
        screen.getByText(/against the same days of November/);
        screen.getByText(
            "You've already spent €237 in December, more than in any month from August to November.",
        );
        unmount();

        // October left out, only November is beaten: not worth a range.
        for (const highest_since of ['2026-10', null]) {
            const view = renderNotice({ ...finding, highest_since });
            screen.getByText("You've spent €237 so far in December.");
            view.unmount();
        }
    });

    it('asks a sample question, with no figures, without a finding', () => {
        const { container } = renderNotice(null);

        screen.getByText('Ask your AI about your money');
        expect(container.textContent).not.toMatch(/\d/);
    });

    it('is put away for good from the card and from the guide', async () => {
        const { unmount } = renderNotice();
        click('Not interested');

        expect(post).toHaveBeenCalledWith('/dismiss');
        expect(screen.queryByRole('region')).toBeNull();
        await vi.waitFor(() => expect(toast).toHaveBeenCalledOnce());
        // Or the browser's Back would restore it with the page's props.
        expect(replaceProp).toHaveBeenCalledWith('aiConnectorNotice', null);
        unmount();

        renderNotice();
        click('See how to connect');
        click("Don't show again");

        expect(post).toHaveBeenCalledTimes(2);
        expect(
            captureEvent.mock.calls
                .filter(([event]) => event === 'ai_connector_notice_dismissed')
                .map(([, { from }]) => from),
        ).toEqual(['card', 'modal']);
    });

    it('comes back, with no promise made, when the dismissal fails', async () => {
        post.mockRejectedValue(new Error('offline'));
        renderNotice();
        click('Not interested');

        await screen.findByRole('region');
        expect(toast).not.toHaveBeenCalled();
        expect(replaceProp).not.toHaveBeenCalled();
    });

    it('stays after the guide is only closed', () => {
        renderNotice();
        click('See how to connect');
        fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });

        expect(post).not.toHaveBeenCalled();
        screen.getByText("You've spent €64 more on Restaurants this month");
    });

    it('teaches the URL for Claude and our listing for ChatGPT', () => {
        renderNotice();
        click('See how to connect');
        screen.getByText('https://whisper.money/mcp/oauth');

        click('ChatGPT', 'radio');

        expect(
            screen
                .getByRole('link', { name: 'the Whisper Money page' })
                .getAttribute('href'),
        ).toBe(CHATGPT_LISTING);
        expect(
            screen
                .getByRole('link', { name: /Open ChatGPT/ })
                .getAttribute('href'),
        ).toBe(CHATGPT_LISTING);
        expect(screen.queryByText(/developer mode/)).toBeNull();
        expect(
            screen.queryByText('https://whisper.money/mcp/oauth'),
        ).toBeNull();

        // Following the step's link waits as the button does.
        click('the Whisper Money page', 'link');
        screen.getByText('Waiting for you to approve the connection…');
        expect(events()).toContain('ai_connector_notice_app_chosen');
    });

    it('waits for the connection and then names the app that connected', async () => {
        vi.useFakeTimers();
        renderNotice();
        click('See how to connect');
        await passSeconds(20);
        expect(get).not.toHaveBeenCalled();

        click('Open Claude', 'link');
        screen.getByText('Waiting for you to approve the connection…');
        await passSeconds(5);
        expect(get).toHaveBeenCalledTimes(1);

        // Looking at another app's steps does not stop the wait.
        click('Perplexity', 'radio');
        get.mockResolvedValue({ connected: true, app: 'ChatGPT' });
        await passSeconds(5);

        screen.getByText('ChatGPT is connected');
        screen.getByText('Why am I spending more on Restaurants?');
        expect(screen.queryByRole('region')).toBeNull();
        await passSeconds(60);
        expect(get).toHaveBeenCalledTimes(2);
    });

    it('stops asking when the guide closes, the page hides or minutes pass', async () => {
        vi.useFakeTimers();
        const visibility = vi.spyOn(document, 'visibilityState', 'get');
        visibility.mockReturnValue('visible');
        renderNotice();
        click('See how to connect');
        click('Open Claude', 'link');

        visibility.mockReturnValue('hidden');
        await passSeconds(60);
        expect(get).not.toHaveBeenCalled();

        visibility.mockReturnValue('visible');
        await act(async () => {
            document.dispatchEvent(new Event('visibilitychange'));
        });
        expect(get).toHaveBeenCalledTimes(1);

        await passSeconds(600);
        const calls = get.mock.calls.length;
        expect(calls).toBeLessThanOrEqual(75);
        expect(screen.queryByText(/Waiting for you/)).toBeNull();

        click('Check again');
        fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
        await passSeconds(60);
        expect(get).toHaveBeenCalledTimes(calls);

        // Back in the guide, it picks up the connection made meanwhile.
        get.mockResolvedValue({ connected: true, app: 'Claude' });
        click('See how to connect');
        await passSeconds(5);
        screen.getByText('Claude is connected');
        visibility.mockRestore();
    });

    it('sells the plan to a free user, at the configured price', () => {
        props.auth.hasProPlan = false;
        renderNotice();
        screen.getByText('Standard');
        click('See how to connect');

        screen.getByText(/Connecting your AI is part of Standard\. Free for/);
        expect(screen.queryByRole('link', { name: /Open Claude/ })).toBeNull();
        click(/Try it free for \d+ days/);

        screen.getByText(
            'Connect Claude, ChatGPT or Perplexity to your accounts with Standard.',
        );
        expect(events()).toContain('ai_connector_notice_upgrade_clicked');
    });

    it('reports one view per user, and never an amount or a category', () => {
        renderNotice().unmount();
        renderNotice();
        click('See how to connect');
        click('Open Claude', 'link');

        expect(events()).toEqual([
            'ai_connector_notice_viewed',
            'ai_connector_notice_opened',
            'ai_connector_notice_app_chosen',
        ]);
        expect(captureEvent).toHaveBeenLastCalledWith(
            'ai_connector_notice_app_chosen',
            { has_plan: true, has_finding: true, app: 'claude' },
        );
        expect(JSON.stringify(captureEvent.mock.calls)).not.toMatch(
            /Restaurants|6400|237/,
        );
    });
});
