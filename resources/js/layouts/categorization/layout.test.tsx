import CategorizationLayout from '@/layouts/categorization/layout';
import { render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { page } = vi.hoisted(() => ({
    page: { url: '/settings/labels', props: {} },
}));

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

describe('Categorization hub', () => {
    it('names the page by what it holds and marks the open tab', () => {
        render(
            <CategorizationLayout>
                <p>content</p>
            </CategorizationLayout>,
        );

        expect(
            screen.getByRole('heading', {
                level: 1,
                name: 'Categories, labels & rules',
            }),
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
