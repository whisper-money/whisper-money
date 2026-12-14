import type { BankingConnection } from '@/types/banking';
import { render, screen } from '@testing-library/react';
import type React from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import ConnectionsPage from './connections';

vi.mock('@/lib/pwa', () => ({
    isInstalledPwa: () => false,
    detectMobilePlatform: () => null,
}));

const mocks = vi.hoisted(() => ({
    routerPost: vi.fn(),
    routerVisit: vi.fn(),
    pollStart: vi.fn(),
    pollStop: vi.fn(),
    bankAggregatorLocked: false,
    openBankingEnabled: undefined as boolean | undefined,
}));

vi.mock('@inertiajs/react', () => ({
    Head: ({ title }: { title: string }) => <title>{title}</title>,
    Link: ({ href, children }: { href: string; children: React.ReactNode }) => (
        <a href={href}>{children}</a>
    ),
    router: {
        post: mocks.routerPost,
        visit: mocks.routerVisit,
    },
    usePage: () => ({
        props: {
            auth: {
                isDemoAccount: false,
                isSharedAccount: false,
                hasProPlan: true,
                bankAggregatorLocked: mocks.bankAggregatorLocked,
            },
            flash: {},
            subscriptionsEnabled: false,
            openBankingEnabled: mocks.openBankingEnabled,
            features: {
                cashflow: true,
            },
            locale: 'en',
        },
    }),
    usePoll: () => ({
        start: mocks.pollStart,
        stop: mocks.pollStop,
    }),
}));

vi.mock('@/components/ui/dropdown-menu', () => ({
    DropdownMenu: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DropdownMenuTrigger: () => null,
    DropdownMenuContent: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DropdownMenuItem: ({
        children,
        onClick,
    }: {
        children: React.ReactNode;
        onClick?: () => void;
    }) => (
        <div role="menuitem" onClick={onClick}>
            {children}
        </div>
    ),
}));

vi.mock('@/layouts/app-layout', () => ({
    default: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));

vi.mock('@/layouts/settings/layout', () => ({
    default: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));

vi.mock('@/components/open-banking/connect-account-dialog', () => ({
    ConnectAccountDialog: () => null,
}));

vi.mock('@/components/open-banking/disconnect-dialog', () => ({
    DisconnectDialog: () => null,
}));

vi.mock('@/components/open-banking/update-credentials-dialog', () => ({
    UpdateCredentialsDialog: () => null,
}));

vi.mock('@/components/subscription/upgrade-dialog', () => ({
    UpgradeDialog: () => null,
}));

function makeConnection(
    overrides: Partial<BankingConnection> = {},
): BankingConnection {
    return {
        id: 'connection-1',
        provider: 'enablebanking',
        aspsp_name: 'Test Bank',
        aspsp_country: 'ES',
        status: 'active',
        valid_until: null,
        last_synced_at: '2026-01-01T00:00:00.000000Z',
        error_message: null,
        accounts_count: 1,
        created_at: '2026-01-01T00:00:00.000000Z',
        updated_at: '2026-01-01T00:00:00.000000Z',
        ...overrides,
    };
}

function needsReconnect(
    reason: NonNullable<BankingConnection['action_reason']>,
): Partial<BankingConnection> {
    return {
        status: reason === 'consent_expired' ? 'expired' : 'error',
        requires_action: true,
        action_reason: reason,
        required_action: 'reconnect',
    };
}

describe('ConnectionsPage', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.bankAggregatorLocked = false;
        mocks.openBankingEnabled = undefined;
    });

    describe('on a plan without the bank aggregator', () => {
        beforeEach(() => {
            mocks.bankAggregatorLocked = true;
            mocks.openBankingEnabled = true;
        });

        it('says banks need the standard plan and links to billing', () => {
            render(<ConnectionsPage connections={[]} />);

            expect(
                screen.getByText(
                    'Bank connections are available on the standard plan. Brokers, exchanges and Wise are included in yours.',
                ),
            ).toBeInTheDocument();
            expect(
                screen.getByRole('link', { name: 'Change plan' }),
            ).toHaveAttribute('href', '/settings/billing');
        });

        it('offers neither sync nor reconnect on a bank, but keeps them on a direct integration', () => {
            render(
                <ConnectionsPage
                    connections={[
                        makeConnection({
                            id: 'bank',
                            status: 'expired',
                            can_sync_manually: true,
                        }),
                        makeConnection({
                            id: 'binance',
                            provider: 'binance',
                            aspsp_name: 'Binance',
                            can_sync_manually: true,
                        }),
                    ]}
                />,
            );

            expect(
                screen.getByText(
                    'This bank no longer syncs: bank connections are available on the standard plan.',
                ),
            ).toBeInTheDocument();
            expect(screen.queryByText('Reconnect')).not.toBeInTheDocument();
            expect(
                screen.getAllByRole('menuitem', { name: /Sync Now/ }),
            ).toHaveLength(1);
        });
    });

    it('shows visible reconnect buttons for expired EnableBanking connections', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        id: 'connection-1',
                        aspsp_name: 'First Bank',
                        ...needsReconnect('consent_expired'),
                    }),
                    makeConnection({
                        id: 'connection-2',
                        aspsp_name: 'Second Bank',
                        ...needsReconnect('consent_expired'),
                    }),
                ]}
            />,
        );

        expect(
            screen.getAllByRole('button', { name: /reconnect/i }),
        ).toHaveLength(2);
    });

    describe('a connection that needs the user', () => {
        it.each(['consent_expired', 'auth_failed', 'sync_failing'] as const)(
            'reads the same whatever the reason (%s)',
            (reason) => {
                render(
                    <ConnectionsPage
                        connections={[
                            makeConnection({
                                ...needsReconnect(reason),
                                error_message:
                                    'Authentication failed. Your credentials may have expired or been revoked.',
                            }),
                        ]}
                    />,
                );

                expect(
                    screen.getByText('This connection stopped syncing.'),
                ).toBeInTheDocument();
                expect(screen.getByText('Action required')).toBeInTheDocument();
                expect(
                    screen.getByRole('button', { name: /reconnect/i }),
                ).toBeInTheDocument();
                // The raw provider message is never what the user reads.
                expect(
                    screen.queryByText(/Authentication failed/),
                ).not.toBeInTheDocument();
            },
        );

        it.each([
            ['consent_expired', false],
            ['auth_failed', false],
            ['sync_failing', true],
        ] as const)(
            'offers a retry beside the reconnect only where it may help (%s)',
            (reason, offersRetry) => {
                render(
                    <ConnectionsPage
                        connections={[makeConnection(needsReconnect(reason))]}
                    />,
                );

                expect(
                    screen.queryByRole('menuitem', { name: /retry/i }) !== null,
                ).toBe(offersRetry);
            },
        );

        it('asks an API-key provider for new credentials instead of a reconnect', () => {
            render(
                <ConnectionsPage
                    connections={[
                        makeConnection({
                            provider: 'kraken',
                            aspsp_name: 'Kraken',
                            status: 'error',
                            requires_action: true,
                            action_reason: 'sync_failing',
                            required_action: 'update_credentials',
                        }),
                    ]}
                />,
            );

            expect(
                screen.getByText(/Update its credentials to resume/),
            ).toBeInTheDocument();
            expect(
                screen.getByRole('button', { name: /update credentials/i }),
            ).toBeInTheDocument();
            expect(
                screen.getByRole('menuitem', { name: /update credentials/i }),
            ).toBeInTheDocument();
            expect(
                screen.queryByRole('button', { name: /reconnect/i }),
            ).not.toBeInTheDocument();
        });

        it('does not trust an error message the backend did not flag', () => {
            render(
                <ConnectionsPage
                    connections={[
                        makeConnection({
                            provider: 'kraken',
                            aspsp_name: 'Kraken',
                            status: 'error',
                            error_message:
                                'Authentication failed. Your credentials may have expired or been revoked.',
                            requires_action: false,
                        }),
                    ]}
                />,
            );

            expect(
                screen.queryByText('This connection stopped syncing.'),
            ).not.toBeInTheDocument();
            expect(
                screen.queryByRole('menuitem', { name: /update credentials/i }),
            ).not.toBeInTheDocument();
        });
    });

    it('shows a failure our retries are still working on as a quiet status, not an error', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        status: 'error',
                        error_message:
                            'The bank provider is temporarily unavailable. We will try syncing again later.',
                        requires_action: false,
                    }),
                ]}
            />,
        );

        expect(
            screen.getByText(
                'The last sync did not go through. We will retry automatically.',
            ),
        ).toBeInTheDocument();
        expect(screen.getByText('Retrying')).toBeInTheDocument();
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(
            screen.queryByText(/temporarily unavailable/),
        ).not.toBeInTheDocument();
        expect(
            screen.queryByRole('button', { name: /reconnect/i }),
        ).not.toBeInTheDocument();
    });

    it('offers a reconnect for a re-authorization abandoned at the bank', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({ status: 'pending', accounts_count: 2 }),
                ]}
            />,
        );

        expect(
            screen.getByRole('button', { name: /reconnect/i }),
        ).toBeInTheDocument();
    });

    it('offers no reconnect for a first connection still being authorized', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({ status: 'pending', accounts_count: 0 }),
                ]}
            />,
        );

        expect(
            screen.queryByRole('button', { name: /reconnect/i }),
        ).not.toBeInTheDocument();
        expect(
            screen.queryByRole('menuitem', { name: /reconnect/i }),
        ).not.toBeInTheDocument();
    });

    it('offers an early renewal on a consent that is about to run out', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        valid_until: new Date(
                            Date.now() + 3 * 24 * 60 * 60 * 1000,
                        ).toISOString(),
                    }),
                ]}
            />,
        );

        expect(screen.getByText(/expiring soon/i)).toBeInTheDocument();
        expect(
            screen.getByText(/only grants access for a limited time/i),
        ).toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: /reconnect/i }),
        ).toBeInTheDocument();
    });

    it('says nothing about expiry while the consent still has months to run', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        valid_until: new Date(
                            Date.now() + 90 * 24 * 60 * 60 * 1000,
                        ).toISOString(),
                    }),
                ]}
            />,
        );

        expect(screen.queryByText(/expiring soon/i)).not.toBeInTheDocument();
        expect(
            screen.queryByRole('button', { name: /reconnect/i }),
        ).not.toBeInTheDocument();
    });

    it('polls and spins while a first sync is genuinely running', () => {
        render(
            <ConnectionsPage
                connections={[makeConnection({ last_synced_at: null })]}
            />,
        );

        expect(
            screen.getByText(/syncing transactions and balances/i),
        ).toBeInTheDocument();
        expect(mocks.pollStart).toHaveBeenCalled();
    });

    it('shows a waiting state instead of an endless spinner once the bank refused us', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        last_synced_at: null,
                        error_message: 'Rate limit exceeded.',
                        next_sync_attempt_at: '2999-01-01T12:00:00.000000Z',
                    }),
                ]}
            />,
        );

        expect(screen.getByText(/waiting for the bank/i)).toBeInTheDocument();
        expect(
            screen.getByText(/your bank limits how often/i),
        ).toBeInTheDocument();
        expect(screen.getByText(/next attempt/i)).toBeInTheDocument();
        expect(
            screen.queryByText(/syncing transactions and balances/i),
        ).not.toBeInTheDocument();
        expect(mocks.pollStart).not.toHaveBeenCalled();
    });

    it('drops the next attempt line when the server could not name one', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        last_synced_at: null,
                        error_message: 'Rate limit exceeded.',
                        next_sync_attempt_at: null,
                    }),
                ]}
            />,
        );

        expect(screen.getByText(/waiting for the bank/i)).toBeInTheDocument();
        expect(screen.queryByText(/next attempt/i)).not.toBeInTheDocument();
    });

    it('hides the manual sync while the bank has told us to back off', () => {
        render(
            <ConnectionsPage
                connections={[makeConnection({ can_sync_manually: false })]}
            />,
        );

        expect(
            screen.queryByRole('menuitem', { name: /sync now/i }),
        ).not.toBeInTheDocument();
        expect(
            screen.getByRole('menuitem', { name: /disconnect/i }),
        ).toBeInTheDocument();
    });

    it('keeps Retry on an errored connection even while a backoff is set', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        status: 'error',
                        error_message: 'Something went wrong.',
                        can_sync_manually: false,
                    }),
                ]}
            />,
        );

        expect(
            screen.getByRole('menuitem', { name: /retry/i }),
        ).toBeInTheDocument();
    });

    it('keeps the manual sync when no backoff is in the way', () => {
        render(
            <ConnectionsPage
                connections={[makeConnection({ can_sync_manually: true })]}
            />,
        );

        expect(
            screen.getByRole('menuitem', { name: /sync now/i }),
        ).toBeInTheDocument();
    });

    it('badges a connection whose bank is a beta connector', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({ id: 'c1', is_beta: true }),
                    makeConnection({ id: 'c2', is_beta: false }),
                ]}
            />,
        );

        // Only the beta one.
        expect(screen.getAllByText('Beta')).toHaveLength(1);
    });

    it('explains a failing beta connector where the user reads the error', () => {
        render(
            <ConnectionsPage
                connections={[
                    makeConnection({
                        status: 'error',
                        error_message: 'Something went wrong.',
                        is_beta: true,
                    }),
                ]}
            />,
        );

        expect(
            screen.getByText(/its connection fails more often/i),
        ).toBeInTheDocument();
    });

    it('keeps the beta explanation out of a healthy connection', () => {
        render(
            <ConnectionsPage
                connections={[makeConnection({ is_beta: true })]}
            />,
        );

        expect(
            screen.queryByText(/its connection fails more often/i),
        ).not.toBeInTheDocument();
    });
});
