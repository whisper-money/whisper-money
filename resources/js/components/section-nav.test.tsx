import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { SectionNav, type SectionNavEntry } from './section-nav';

vi.mock('@inertiajs/react', () => ({
    router: { visit: vi.fn() },
    Link: ({ children, ...props }: { children: React.ReactNode }) => (
        <a {...props}>{children}</a>
    ),
}));

const items: SectionNavEntry[] = [
    { type: 'section-header', title: 'Account' },
    { type: 'nav-item', title: 'Profile', href: '/settings/profile' },
    { type: 'nav-item', title: 'Delete account', href: '/settings/delete' },
];

function openMobileNav() {
    render(
        <SectionNav
            items={items}
            currentPath="/settings/profile"
            testIdPrefix="settings"
        />,
    );

    // Radix Select's pointer path needs pointer capture, which jsdom lacks; the
    // keyboard opens the same listbox.
    fireEvent.keyDown(screen.getByTestId('settings-mobile-nav-trigger'), {
        key: 'ArrowDown',
    });
}

describe('SectionNav', () => {
    it('renders a section header in the mobile select as a group caption, not an option', () => {
        openMobileNav();

        const listbox = screen.getByRole('listbox');
        const caption = Array.from(
            listbox.querySelectorAll('[data-slot="select-label"]'),
        ).find((label) => label.textContent === 'Account');

        expect(caption).toBeDefined();
        expect(caption).not.toHaveAttribute('role', 'option');
        expect(caption).toHaveClass(
            'text-xs',
            'uppercase',
            'text-muted-foreground',
            'select-none',
        );
        // SelectLabel defaults to text-sm, the size of an option: the caption must override it.
        expect(caption).not.toHaveClass('text-sm');
        expect(caption!.closest('[role="group"]')).toHaveAccessibleName(
            'Account',
        );
        expect(
            screen.queryByRole('option', { name: 'Account' }),
        ).not.toBeInTheDocument();
        expect(
            screen.getByRole('option', { name: 'Profile' }),
        ).toBeInTheDocument();
    });

    it('styles the desktop section header the same way', () => {
        render(
            <SectionNav
                items={items}
                currentPath="/settings/profile"
                testIdPrefix="settings"
            />,
        );

        expect(
            screen.getByRole('heading', { level: 2, name: 'Account' }),
        ).toHaveClass('text-xs', 'uppercase', 'text-muted-foreground');
    });
});
