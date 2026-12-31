import { AppSidebarHeader } from '@/components/app-sidebar-header';
import { SidebarProvider } from '@/components/ui/sidebar';
import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

vi.mock('@inertiajs/react', () => ({
    Link: () => null,
    usePage: () => ({ props: { auth: { user: { name: 'Zoe' } } } }),
}));
vi.mock('@/components/achievements/streak-chip', () => ({
    StreakChip: () => null,
}));
vi.mock('@/components/notifications/notification-bell', () => ({
    NotificationBell: () => <button type="button">Notifications</button>,
}));
vi.mock('@/components/open-banking/app-open-sync-chip', () => ({
    AppOpenSyncChip: () => null,
}));
vi.mock('@/components/transactions/header-add-transaction-button', () => ({
    HeaderAddTransactionButton: () => null,
}));
vi.mock('@/components/transactions/import-transactions-button', () => ({
    ImportTransactionsButton: () => null,
}));

it('keeps the bell and leaves the user menu to the bottom bar', () => {
    window.matchMedia = vi.fn().mockReturnValue({
        matches: true,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
    }) as unknown as typeof window.matchMedia;

    const { container } = render(
        <SidebarProvider>
            <AppSidebarHeader mobileLeading={<span />} />
        </SidebarProvider>,
    );

    expect(
        screen.getByRole('button', { name: 'Notifications' }),
    ).toBeInTheDocument();
    expect(
        container.querySelector('[data-test="sidebar-menu-button"]'),
    ).toBeNull();
});
