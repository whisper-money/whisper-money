import AdminLayout from '@/layouts/admin/layout';
import { render, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { page } = vi.hoisted(() => ({
    page: {
        url: '/admin',
        props: {} as Record<string, unknown>,
    },
}));

vi.mock('@inertiajs/react', () => ({
    Link: ({
        href,
        ...rest
    }: { href: string | { url: string } } & Record<string, unknown>) => (
        <a {...rest} href={typeof href === 'string' ? href : href.url} />
    ),
    router: { visit: vi.fn() },
    usePage: () => page,
}));

function renderAt(url: string, pendingIntegrationRequestCount = 0) {
    page.url = url;
    page.props = { pendingIntegrationRequestCount };

    render(
        <AdminLayout title="Section">
            <p>content</p>
        </AdminLayout>,
    );

    return within(screen.getByRole('navigation')).getAllByRole('link');
}

const current = (links: HTMLElement[]) =>
    links
        .filter((link) => link.getAttribute('aria-current') === 'page')
        .map((link) => link.textContent);

describe('Admin layout', () => {
    beforeEach(() => {
        page.props = {};
    });

    it('titles the section and lists every admin page', () => {
        const links = renderAt('/admin');

        expect(
            screen.getByRole('heading', { level: 1, name: 'Admin' }),
        ).toBeInTheDocument();
        expect(screen.getByRole('heading', { name: 'Section' })).toBeVisible();
        expect(links.map((link) => link.getAttribute('href'))).toEqual([
            '/admin',
            '/admin/users',
            '/admin/newsletters',
            '/admin/integration-requests',
            '/admin/commands',
        ]);
        expect(screen.getByText('Communication')).toBeInTheDocument();
        expect(screen.getByText('Tools')).toBeInTheDocument();
        expect(screen.getByText('content')).toBeInTheDocument();
    });

    it('lights the overview on /admin alone', () => {
        expect(current(renderAt('/admin'))).toEqual(['Overview']);
    });

    it('keeps a parent lit on the pages under it', () => {
        expect(current(renderAt('/admin/newsletters/5/edit'))).toEqual([
            'Newsletters',
        ]);
    });

    it('ignores the query string', () => {
        expect(current(renderAt('/admin/users?page=2'))).toEqual(['Users']);
    });

    it('counts the pending integration requests', () => {
        const withPending = renderAt('/admin', 3);
        expect(withPending[3]).toHaveTextContent('Integration requests3');
    });

    it('shows no count when nothing is pending', () => {
        const links = renderAt('/admin', 0);
        expect(links[3].textContent).toBe('Integration requests');
    });
});
