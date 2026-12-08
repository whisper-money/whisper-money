import { render, screen } from '@testing-library/react';
import { type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@inertiajs/react', () => ({
    Link: ({ href, children }: { href: string; children: ReactNode }) => (
        <a href={href}>{children}</a>
    ),
}));

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));

const { OverviewKpis } = await import('./overview-kpis');

function renderKpis(
    overrides: Partial<Parameters<typeof OverviewKpis>[0]> = {},
) {
    return render(
        <OverviewKpis
            userCount={1234}
            recentSignups={{ current: 8, previous: 5 }}
            pendingIntegrationRequests={2}
            nextNewsletter={null}
            {...overrides}
        />,
    );
}

const scheduled = {
    id: 'abc',
    subject: 'December news',
    scheduled_at: '2026-12-10T08:00:00+00:00',
    timezone: 'Europe/Madrid',
};

describe('OverviewKpis', () => {
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2026-12-08T12:00:00Z'));
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it('shows the totals and the change against the previous week', () => {
        renderKpis();

        expect(screen.getByText('1,234')).toBeTruthy();
        expect(screen.getByText('8')).toBeTruthy();
        expect(screen.getByText('+3 vs previous week')).toBeTruthy();
        expect(screen.getByText('2').closest('a')?.getAttribute('href')).toBe(
            '/admin/integration-requests',
        );
    });

    it('says so when this week matches the previous one, and signs a drop', () => {
        const { rerender } = renderKpis({
            recentSignups: { current: 4, previous: 4 },
        });

        expect(screen.getByText('Same as previous week')).toBeTruthy();

        rerender(
            <OverviewKpis
                userCount={1}
                recentSignups={{ current: 1, previous: 4 }}
                pendingIntegrationRequests={0}
                nextNewsletter={null}
            />,
        );

        expect(screen.getByText('-3 vs previous week')).toBeTruthy();
    });

    it('links to the newsletters when none is scheduled', () => {
        renderKpis();

        expect(
            screen
                .getByText('None scheduled')
                .closest('a')
                ?.getAttribute('href'),
        ).toBe('/admin/newsletters');
    });

    it('shows the next newsletter with its date and subject, linking to it', () => {
        renderKpis({ nextNewsletter: scheduled });

        expect(screen.getByText('Dec 10, 2026, 9:00 AM')).toBeTruthy();
        expect(
            screen
                .getByText('December news')
                .closest('a')
                ?.getAttribute('href'),
        ).toBe('/admin/newsletters/abc');
    });

    it('flags a scheduled newsletter whose time has passed', () => {
        vi.setSystemTime(new Date('2026-12-11T12:00:00Z'));
        renderKpis({ nextNewsletter: scheduled });

        expect(screen.getByText('Overdue ·', { exact: false })).toBeTruthy();
    });
});
