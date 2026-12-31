import { MobileMoreTab } from '@/components/mobile-more-tab';
import { NavMain } from '@/components/nav-main';
import { SidebarProvider } from '@/components/ui/sidebar';
import { getMainNavItems } from '@/providers/menu-item-provider';
import { type Features } from '@/types';
import { render, screen, within } from '@testing-library/react';
import { type ComponentProps } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const page = vi.hoisted(() => ({
    url: '/dashboard',
    props: { bankConnectionIssues: [] as { id: string }[] },
}));

vi.mock('@inertiajs/react', () => ({
    Link: ({
        href,
        prefetch,
        ...rest
    }: Omit<ComponentProps<'a'>, 'href'> & {
        href: { url: string };
        prefetch?: boolean;
    }) => {
        void prefetch;

        return <a {...rest} href={href.url} />;
    },
    usePage: () => page,
}));

vi.mock('@/components/user-menu/use-user-menu-overlays', () => ({
    useUserMenuOverlays: () => ({
        handlers: { user: { name: 'Zoe' } },
        overlays: null,
    }),
}));

vi.mock('@/components/user-menu/user-menu-sheet', () => ({
    UserMenuSheet: () => null,
}));

const DOT = '[data-test="mobile-nav-more-dot"]';

function renderNavigation(brokenConnections: number) {
    page.props.bankConnectionIssues = Array.from(
        { length: brokenConnections },
        (_, index) => ({ id: `connection-${index}` }),
    );

    return render(
        <SidebarProvider>
            <NavMain
                items={getMainNavItems({ cashflow: true } as Features, 'en')}
            />
            <MobileMoreTab label="More" active={false} />
        </SidebarProvider>,
    );
}

beforeEach(() => {
    window.matchMedia = vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
    }) as unknown as typeof window.matchMedia;
});

describe('connections that need the user, in the navigation', () => {
    it('says nothing while every connection syncs', () => {
        renderNavigation(0);

        expect(
            screen.getByRole('link', { name: 'Connections' }),
        ).toHaveAttribute('href', '/settings/connections');
        const more = screen.getByRole('button', { name: 'More' });
        // The avatar, which draws the name's initial.
        expect(within(more).getByText('Z')).toBeInTheDocument();
        expect(more.querySelector(DOT)).toBeNull();
    });

    // The server stops listing at ten, so ten may stand for more.
    it.each([
        [1, '1'],
        [9, '9'],
        [10, '9+'],
    ])('counts %i as %s and marks More', (brokenConnections, count) => {
        renderNavigation(brokenConnections);

        expect(
            screen.getByRole('link', {
                name: `Connections Action required: ${count}`,
            }),
        ).toBeInTheDocument();
        expect(screen.getByText(count)).toBeInTheDocument();
        expect(
            screen
                .getByRole('button', { name: 'More Action required' })
                .querySelector(DOT),
        ).toBeInTheDocument();
    });
});
