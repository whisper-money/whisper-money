import { NavOrganize } from '@/components/nav-organize';
import CategorizationLayout from '@/layouts/categorization/layout';
import { render, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { page } = vi.hoisted(() => ({ page: { url: '/', props: {} } }));

vi.mock('@inertiajs/react', () => ({
    Link: (props: Record<string, unknown>) => {
        const { href, prefetch, preserveScroll, ...rest } = props as {
            href: string | { url: string };
            prefetch?: boolean;
            preserveScroll?: boolean;
        };
        void prefetch;
        void preserveScroll;

        return (
            <a {...rest} href={typeof href === 'string' ? href : href.url} />
        );
    },
    usePage: () => page,
}));

vi.mock('@/hooks/use-web-haptics', () => ({
    useWebHaptics: () => ({ trigger: vi.fn() }),
}));

function links(): { label: string; href: string; current: boolean }[] {
    return within(screen.getByTestId('nav-organize'))
        .getAllByRole('link')
        .map((link) => ({
            label: link.textContent ?? '',
            href: link.getAttribute('href') ?? '',
            current: link.getAttribute('aria-current') === 'page',
        }));
}

beforeEach(() => {
    page.url = '/dashboard';
});

describe('sidebar Organize group', () => {
    it('lists the second level and Settings, with no hub pages outside the hub', () => {
        render(<NavOrganize />);

        expect(links().map((link) => link.label)).toEqual([
            'Categorization',
            'Monthly summaries',
            'Manage accounts',
            'Settings',
        ]);
        expect(links().some((link) => link.current)).toBe(false);
    });

    it("opens Categorization's tabs under it while one is open, marking that one", () => {
        page.url = '/settings/automation-rules';
        render(<NavOrganize />);

        expect(links()).toEqual([
            {
                label: 'Categorization',
                href: '/settings/categories',
                current: false,
            },
            {
                label: 'Categories',
                href: '/settings/categories',
                current: false,
            },
            { label: 'Labels', href: '/settings/labels', current: false },
            {
                label: 'Rules',
                href: '/settings/automation-rules',
                current: true,
            },
            { label: 'Monthly summaries', href: '/summaries', current: false },
            {
                label: 'Manage accounts',
                href: '/settings/accounts',
                current: false,
            },
            { label: 'Settings', href: '/settings/appearance', current: false },
        ]);
    });

    it('marks Settings on a preference page only', () => {
        page.url = '/settings/notifications';
        render(<NavOrganize />);

        expect(links().filter((link) => link.current)).toEqual([
            { label: 'Settings', href: '/settings/appearance', current: true },
        ]);
    });
});

describe('Categorization hub', () => {
    it('titles the page and marks the open tab', () => {
        page.url = '/settings/labels';
        render(
            <CategorizationLayout>
                <p>content</p>
            </CategorizationLayout>,
        );

        expect(
            screen.getByRole('heading', { level: 1, name: 'Categorization' }),
        ).toBeInTheDocument();
        const tabs = within(
            screen.getByTestId('categorization-tabs'),
        ).getAllByRole('link');
        expect(tabs.map((tab) => tab.textContent)).toEqual([
            'Categories',
            'Labels',
            'Rules',
        ]);
        expect(tabs[1]).toHaveAttribute('aria-current', 'page');
        expect(tabs[0]).not.toHaveAttribute('aria-current');
        expect(screen.getByText('content')).toBeInTheDocument();
    });
});
