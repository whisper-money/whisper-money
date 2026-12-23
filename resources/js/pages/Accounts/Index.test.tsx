import type { Account } from '@/types/account';
import { render, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { describe, expect, it, vi } from 'vitest';

import AccountsIndex from './Index';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: ({ children }: { children: ReactNode }) => <a>{children}</a>,
    router: { reload: vi.fn(), patch: vi.fn() },
    usePage: () => ({
        props: { locale: 'en-US', auth: { user: { currency_code: 'EUR' } } },
    }),
}));

vi.mock('@/layouts/app/app-sidebar-layout', () => ({
    default: ({ children }: { children: ReactNode }) => <>{children}</>,
}));

vi.mock('@/components/accounts/create-account-dialog', () => ({
    CreateAccountDialog: ({ trigger }: { trigger?: ReactNode }) =>
        trigger ?? <button>Create Account</button>,
}));

vi.mock('@/components/accounts/account-list-card', () => ({
    AccountListCard: ({ account }: { account: Account }) => (
        <div>{account.name}</div>
    ),
}));

describe('AccountsIndex', () => {
    it('offers a single way to create the first account', () => {
        render(<AccountsIndex accounts={[]} archivedAccounts={[]} />);

        expect(screen.getByText('No accounts yet')).toBeInTheDocument();
        expect(screen.queryByText(/Settings/)).not.toBeInTheDocument();
        expect(screen.getAllByText('Create Account')).toHaveLength(1);
    });

    it('does not claim there are no accounts when they are archived', () => {
        render(
            <AccountsIndex
                accounts={[]}
                archivedAccounts={[
                    { id: 'a', name: 'Old', type: 'checking' } as Account,
                ]}
            />,
        );

        expect(screen.getByText('No active accounts')).toBeInTheDocument();
        expect(screen.queryByText('No accounts yet')).not.toBeInTheDocument();
    });

    it('lists the accounts instead of the empty state', () => {
        render(
            <AccountsIndex
                accounts={[{ id: 'a', name: 'Checking' } as Account]}
                archivedAccounts={[]}
            />,
        );

        expect(screen.getByText('Checking')).toBeInTheDocument();
        expect(screen.queryByText('No accounts yet')).not.toBeInTheDocument();
    });
});
