import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { type ForecastDashboardAlertData } from '@/types/forecast-entry';
import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ForecastAlertNotice } from './forecast-alert-notice';

const post = vi.fn();

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));

vi.mock('@inertiajs/react', async () => ({
    Link: (await import('@/lib/inertia-link.fixture')).FixtureLink,
    useHttp: () => ({ post }),
}));

function alert(
    overrides: Partial<ForecastDashboardAlertData> = {},
): ForecastDashboardAlertData {
    return {
        id: 'alert-1',
        accountId: 'account-1',
        accountName: 'Checking',
        currencyCode: 'EUR',
        month: '2027-04',
        lowestBalance: -15500,
        lowestOn: '2027-04-27',
        causes: [
            { name: 'car insurance', amount: 70000 },
            { name: 'property tax', amount: 40000 },
        ],
        remindOn: '2027-03-01',
        ...overrides,
    };
}

function renderNotice(data: ForecastDashboardAlertData) {
    return render(
        <PrivacyModeProvider>
            <ForecastAlertNotice alert={data} />
        </PrivacyModeProvider>,
    );
}

describe('ForecastAlertNotice', () => {
    beforeEach(() => {
        post.mockReset();
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2026-11-30T12:00:00'));
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it('says which month runs short, how low and why', () => {
        renderNotice(alert());

        expect(
            screen.getByText('April 2027 looks tight in your Checking'),
        ).toBeInTheDocument();
        expect(
            screen.getByText(
                /You could drop to .*155 around Apr 27, 2027 because of car insurance and property tax\./,
            ),
        ).toBeInTheDocument();
    });

    it('leaves the causes out when there are none', () => {
        renderNotice(alert({ causes: [] }));

        expect(
            screen.getByText(/You could drop to .*155 around Apr 27, 2027\.$/),
        ).toBeInTheDocument();
    });

    it('falls back to a general line without the lowest balance', () => {
        renderNotice(alert({ lowestBalance: null, lowestOn: null }));

        expect(
            screen.getByText(
                'Your balance may not stretch that far that month.',
            ),
        ).toBeInTheDocument();
    });

    it('links to the forecast of the account', () => {
        renderNotice(alert());

        expect(
            screen.getByRole('link', { name: 'See forecast' }),
        ).toHaveAttribute('href', '/forecast?account=account-1');
    });

    it('goes away and snoozes the alert when asked to remind later', () => {
        renderNotice(alert());

        fireEvent.click(
            screen.getByRole('button', { name: 'Remind me in March 2027' }),
        );

        expect(post).toHaveBeenCalledWith(
            '/forecast/alerts/alert-1/snooze',
            expect.any(Object),
        );
        expect(
            screen.queryByText('April 2027 looks tight in your Checking'),
        ).not.toBeInTheDocument();
    });

    it('comes back when the snooze fails', () => {
        post.mockImplementation(
            (_url: string, options: { onHttpException: () => void }) =>
                options.onHttpException(),
        );
        renderNotice(alert());

        fireEvent.click(
            screen.getByRole('button', { name: 'Remind me in March 2027' }),
        );

        expect(
            screen.getByText('April 2027 looks tight in your Checking'),
        ).toBeInTheDocument();
    });

    it('offers no reminder when it would already be due', () => {
        renderNotice(alert({ remindOn: null }));

        expect(
            screen.queryByRole('button', { name: /Remind me/ }),
        ).not.toBeInTheDocument();
    });
});

describe('ForecastAlertNotice within the year', () => {
    afterEach(() => {
        vi.useRealTimers();
    });

    it('leaves the year out of a date in the current year', () => {
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2027-01-10T12:00:00'));
        renderNotice(alert());

        expect(
            screen.getByText('April looks tight in your Checking'),
        ).toBeInTheDocument();
        expect(screen.getByText(/around Apr 27 because/)).toBeInTheDocument();
    });
});
