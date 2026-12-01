import { type ChartComputedData } from '@/components/accounts/account-balance-chart';
import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { router } from '@inertiajs/react';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { useEffect, type ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AccountShow from './Show';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    router: { reload: vi.fn(), patch: vi.fn() },
    usePage: () => ({ props: {} }),
    Deferred: ({ children }: { children: ReactNode }) => <>{children}</>,
}));

vi.mock('@/actions/App/Http/Controllers/AccountController', () => ({
    index: () => ({ url: '/accounts' }),
    show: { url: (id: string) => `/accounts/${id}` },
    updateArchived: { url: (id: string) => `/accounts/${id}/archived` },
}));

vi.mock('@/actions/App/Http/Controllers/LoanDetailController', () => ({
    update: { form: () => ({ action: '/loan-detail', method: 'patch' }) },
}));

vi.mock('@/actions/App/Http/Controllers/RealEstateDetailController', () => ({
    update: {
        form: () => ({ action: '/real-estate-detail', method: 'patch' }),
    },
}));

vi.mock('@/layouts/app/app-sidebar-layout', () => ({
    default: ({ children }: { children: ReactNode }) => <>{children}</>,
}));

const { chartComputedData } = vi.hoisted(() => ({
    chartComputedData: { current: null as ChartComputedData | null },
}));

vi.mock('@/components/accounts/account-balance-chart', () => ({
    AccountBalanceChart: ({
        onDataLoaded,
    }: {
        onDataLoaded?: (data: ChartComputedData) => void;
    }) => {
        useEffect(() => {
            if (chartComputedData.current) {
                onDataLoaded?.(chartComputedData.current);
            }
        }, [onDataLoaded]);

        return null;
    },
}));

const creditCardUsageChart = vi.fn();

vi.mock('@/components/accounts/credit-card-usage-chart', () => ({
    CreditCardUsageChart: (props: Record<string, unknown>) => {
        creditCardUsageChart(props);
        return <div data-testid="credit-card-usage-chart" />;
    },
}));

vi.mock('@/components/accounts/credit-card-statement-card', () => ({
    CreditCardStatementCard: () => null,
}));

vi.mock('@/components/accounts/archive-account-dialog', () => ({
    ArchiveAccountDialog: () => null,
}));

const balancesModal = vi.fn();

vi.mock('@/components/accounts/balances-modal', () => ({
    BalancesModal: (props: Record<string, unknown>) => {
        balancesModal(props);
        return null;
    },
}));

vi.mock('@/components/accounts/edit-account-dialog', () => ({
    EditAccountDialog: () => null,
}));

vi.mock('@/components/accounts/edit-loan-detail-dialog', () => ({
    EditLoanDetailDialog: () => null,
}));

const importBalancesDrawer = vi.fn();

vi.mock('@/components/accounts/import-balances-drawer', () => ({
    ImportBalancesDrawer: (props: Record<string, unknown>) => {
        importBalancesDrawer(props);
        return null;
    },
}));

const updateBalanceDialog = vi.fn();

vi.mock('@/components/accounts/update-balance-dialog', () => ({
    UpdateBalanceDialog: (props: Record<string, unknown>) => {
        updateBalanceDialog(props);
        return null;
    },
}));

const editTransactionDialog = vi.fn();

vi.mock('@/components/transactions/edit-transaction-dialog', () => ({
    EditTransactionDialog: (props: Record<string, unknown>) => {
        editTransactionDialog(props);
        return null;
    },
}));

const transactionList = vi.fn();

vi.mock('@/components/transactions/transaction-list', () => ({
    TransactionList: (props: { headerActions?: ReactNode }) => {
        transactionList(props);
        return (
            <div data-testid="transaction-list-actions">
                {props.headerActions}
            </div>
        );
    },
}));

vi.mock('@/components/transactions/transaction-list-skeleton', () => ({
    TransactionListSkeleton: () => null,
}));

vi.mock('@/components/bank-logo', () => ({
    BankLogo: () => null,
}));

vi.mock('@/components/mobile-back-button', () => ({
    MobileBackButton: () => null,
}));

const baseAccount = {
    id: 'account-1',
    name: 'Checking',
    bank: null,
    type: 'checking' as const,
    currency_code: 'EUR',
    banking_connection_id: null,
    external_account_id: null,
    linked_at: null,
};

const connectedAccount = {
    ...baseAccount,
    banking_connection_id: 'connection-1',
};

const investmentAccount = {
    ...baseAccount,
    name: 'Index Fund',
    type: 'investment' as const,
};

const investmentChartData = (
    currentValue: number,
    invested: number,
): ChartComputedData => ({
    chartData: [
        {
            month: 'Jan 2026',
            timestamp: 1,
            value: 100000,
            invested_amount: invested,
        },
        {
            month: 'Feb 2026',
            timestamp: 2,
            value: currentValue,
            invested_amount: invested,
        },
    ],
    currentBalance: currentValue,
    currentInvestedAmount: invested,
    currentMortgageBalance: null,
    currencyCode: 'EUR',
    hasMortgageData: false,
    shortTrend: null,
    longTrend: null,
});

const creditCardAccount = {
    ...baseAccount,
    name: 'Visa',
    type: 'credit_card' as const,
};

const creditCardUsage = {
    limit: 100000,
    used: 25000,
    available: 75000,
    period_from: '2026-10-01',
    period_to: '2026-10-31',
    daily: [{ date: '2026-10-01', used: 25000 }],
};

const renderPage = (
    account: Parameters<typeof AccountShow>[0]['account'] = baseAccount,
) =>
    render(
        <PrivacyModeProvider>
            <AccountShow
                account={account}
                categories={[]}
                accounts={[account]}
                banks={[]}
                labels={[]}
                automationRules={[]}
            />
        </PrivacyModeProvider>,
    );

function openMoreOptionsMenu() {
    fireEvent.pointerDown(screen.getByLabelText('More options'), {
        button: 0,
        ctrlKey: false,
    });

    return screen.findByRole('menu');
}

describe('AccountShow', () => {
    afterEach(() => {
        chartComputedData.current = null;
    });

    /**
     * A manual investment account recorded what went in and what it is worth,
     * and the difference was readable nowhere but a chart tooltip.
     */
    it('reads out the gain of an investment account over what was invested', () => {
        chartComputedData.current = investmentChartData(150000, 120000);

        renderPage(investmentAccount);

        expect(screen.getByText('Invested')).toBeInTheDocument();
        expect(screen.getByText('Gain')).toBeInTheDocument();
        expect(screen.getByText('+25.0% of invested')).toBeInTheDocument();
    });

    it('reads out a loss when the account is worth less than what went in', () => {
        chartComputedData.current = investmentChartData(90000, 120000);

        renderPage(investmentAccount);

        expect(screen.getByText('-25.0% of invested')).toBeInTheDocument();
    });

    it('leaves out the gain cards when no invested amount was ever recorded', () => {
        chartComputedData.current = {
            ...investmentChartData(150000, 120000),
            currentInvestedAmount: null,
        };

        renderPage(investmentAccount);

        expect(screen.queryByText('Invested')).not.toBeInTheDocument();
        expect(screen.queryByText('Gain')).not.toBeInTheDocument();
    });

    /**
     * The button sat in the page header, above the chart, so adding a
     * transaction meant scrolling up to press it and back down to check it.
     */
    it('offers adding a transaction from the bar above the transactions list', () => {
        renderPage();

        expect(
            screen.getAllByRole('button', { name: 'Add transaction' }),
        ).toHaveLength(1);
        expect(
            within(screen.getByTestId('transaction-list-actions')).getByRole(
                'button',
                { name: 'Add transaction' },
            ),
        ).toBeInTheDocument();
    });

    /**
     * The list bar only holds this button and "Columns", so the label fits
     * even on a 320px phone and is never collapsed to the icon.
     */
    it('labels the add button "Transaction" at every width', () => {
        renderPage();

        const label = within(
            screen.getByRole('button', { name: 'Add transaction' }),
        ).getByText('Transaction');

        expect(label).not.toHaveClass('hidden');
    });

    it('opens create transaction dialog for disconnected transactional accounts', () => {
        renderPage();

        fireEvent.click(
            screen.getByRole('button', { name: 'Add transaction' }),
        );

        expect(editTransactionDialog).toHaveBeenLastCalledWith(
            expect.objectContaining({
                open: true,
                initialAccountId: 'account-1',
                mode: 'create',
            }),
        );
    });

    it('reloads only the deferred transactions prop after a transaction is created', () => {
        renderPage();

        const { onSuccess } = editTransactionDialog.mock.calls.at(-1)![0] as {
            onSuccess: () => void;
        };
        act(() => onSuccess());

        expect(router.reload).toHaveBeenCalledWith({ only: ['transactions'] });
    });

    it('opens create transaction dialog for connected transactional accounts', () => {
        renderPage(connectedAccount);

        fireEvent.click(
            screen.getByRole('button', { name: 'Add transaction' }),
        );

        expect(editTransactionDialog).toHaveBeenLastCalledWith(
            expect.objectContaining({
                open: true,
                initialAccountId: 'account-1',
                mode: 'create',
            }),
        );
    });

    it('opens the update balance dialog for connected accounts', () => {
        renderPage(connectedAccount);

        fireEvent.click(screen.getByRole('button', { name: 'Update balance' }));

        expect(updateBalanceDialog).toHaveBeenLastCalledWith(
            expect.objectContaining({ open: true, account: connectedAccount }),
        );
    });

    it('opens the import balances drawer for connected accounts', () => {
        renderPage(connectedAccount);

        fireEvent.click(
            screen.getByRole('button', { name: 'Import balances' }),
        );

        expect(importBalancesDrawer).toHaveBeenLastCalledWith(
            expect.objectContaining({ open: true, accountId: 'account-1' }),
        );
    });

    it('opens the balance history for connected accounts', async () => {
        renderPage(connectedAccount);

        const menu = await openMoreOptionsMenu();
        fireEvent.click(within(menu).getByText('See balances'));

        expect(balancesModal).toHaveBeenLastCalledWith(
            expect.objectContaining({ open: true, account: connectedAccount }),
        );
    });

    it('names the balance actions after what the account holds', () => {
        renderPage({ ...connectedAccount, type: 'loan' });

        expect(
            screen.getByRole('button', { name: 'Update owed amount' }),
        ).toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: 'Import owed amounts' }),
        ).toBeInTheDocument();
    });

    describe('a property', () => {
        const property = {
            ...baseAccount,
            name: 'Flat',
            type: 'real_estate' as const,
        };
        const mortgagedProperty = {
            ...property,
            linked_loan_account: {
                ...baseAccount,
                id: 'loan-1',
                type: 'loan' as const,
            },
        };

        function openUpdateMenu() {
            fireEvent.pointerDown(
                screen.getByRole('button', { name: 'Update' }),
                {
                    button: 0,
                    ctrlKey: false,
                },
            );

            return screen.findByRole('menu');
        }

        /**
         * Two long update buttons plus the menu overflowed a phone's row and
         * pushed "More options" off-screen: one "Update" asks which figure.
         */
        it('asks which figure to update on a property with a mortgage', async () => {
            chartComputedData.current = {
                ...investmentChartData(31200000, 0),
                currentInvestedAmount: null,
                currentMortgageBalance: 14825000,
                hasMortgageData: true,
            };

            renderPage(mortgagedProperty);

            expect(
                screen.queryByRole('button', { name: 'Update market value' }),
            ).not.toBeInTheDocument();
            expect(
                screen.queryByRole('button', { name: 'Update owed amount' }),
            ).not.toBeInTheDocument();

            const menu = await openUpdateMenu();
            const items = within(menu).getAllByRole('menuitem');
            expect(items).toHaveLength(2);
            expect(items[0]).toHaveTextContent('Market value');
            expect(items[0]).toHaveTextContent('Now: €312,000.00');
            expect(items[1]).toHaveTextContent('Mortgage owed amount');
            expect(items[1]).toHaveTextContent('Now: €148,250.00');
        });

        it('opens the market value dialog from the update menu', async () => {
            renderPage(mortgagedProperty);

            const menu = await openUpdateMenu();
            fireEvent.click(within(menu).getByText('Market value'));

            expect(updateBalanceDialog).toHaveBeenCalledWith(
                expect.objectContaining({
                    open: true,
                    account: mortgagedProperty,
                }),
            );
        });

        it('opens the owed amount dialog of the mortgage from the update menu', async () => {
            renderPage(mortgagedProperty);

            const menu = await openUpdateMenu();
            fireEvent.click(within(menu).getByText('Mortgage owed amount'));

            expect(updateBalanceDialog).toHaveBeenCalledWith(
                expect.objectContaining({
                    open: true,
                    account: mortgagedProperty.linked_loan_account,
                }),
            );
        });

        it('leaves the value out of the update menu until the chart has loaded it', async () => {
            renderPage(mortgagedProperty);

            const menu = await openUpdateMenu();
            expect(within(menu).queryByText(/^Now:/)).toBeNull();
        });

        it('leaves the market value out of the update menu while the property has no history', async () => {
            chartComputedData.current = {
                ...investmentChartData(0, 0),
                chartData: [],
                currentInvestedAmount: null,
                currentMortgageBalance: 14825000,
            };

            renderPage(mortgagedProperty);

            const menu = await openUpdateMenu();
            const items = within(menu).getAllByRole('menuitem');
            expect(items[0]).not.toHaveTextContent('Now:');
            expect(items[1]).toHaveTextContent('Now: €148,250.00');
        });

        it('keeps one edit entry and the market value actions in the menu', async () => {
            renderPage(mortgagedProperty);

            const menu = await openMoreOptionsMenu();
            expect(
                within(menu).getByText('See market values'),
            ).toBeInTheDocument();
            expect(
                within(menu).getByText('Import market values'),
            ).toBeInTheDocument();
            expect(within(menu).getAllByText(/^Edit/)).toHaveLength(1);
            expect(within(menu).getByText('Edit…')).toBeInTheDocument();
            expect(within(menu).queryByText('Edit loan details')).toBeNull();
            expect(within(menu).queryByText('Edit account')).toBeNull();
            expect(
                within(menu).getByText('Archive account'),
            ).toBeInTheDocument();
        });

        it('updates the market value directly on a property without a mortgage', async () => {
            renderPage(property);

            expect(
                screen.queryByRole('button', { name: 'Update' }),
            ).not.toBeInTheDocument();
            expect(
                screen.queryByRole('button', { name: 'Import market values' }),
            ).not.toBeInTheDocument();

            fireEvent.click(
                screen.getByRole('button', { name: 'Update market value' }),
            );
            expect(updateBalanceDialog).toHaveBeenCalledWith(
                expect.objectContaining({ open: true, account: property }),
            );

            const menu = await openMoreOptionsMenu();
            fireEvent.click(within(menu).getByText('Import market values'));
            expect(importBalancesDrawer).toHaveBeenLastCalledWith(
                expect.objectContaining({ open: true, accountId: 'account-1' }),
            );
        });

        it('fills the phone row with the update button next to the menu', () => {
            renderPage(property);

            expect(
                screen.getByRole('button', { name: 'Update market value' })
                    .parentElement,
            ).toHaveClass('w-full', 'sm:w-auto');
        });
    });

    it('hides transaction action for non-transactional accounts', () => {
        renderPage({ ...baseAccount, type: 'real_estate' });

        expect(
            screen.queryByRole('button', { name: 'Add transaction' }),
        ).not.toBeInTheDocument();
    });

    describe('a credit card', () => {
        const card = {
            ...creditCardAccount,
            credit_card_detail: null,
            credit_card_usage: creditCardUsage,
        };

        it('shows the credit limit view instead of the balance chart', () => {
            renderPage(card);

            expect(
                screen.getByTestId('credit-card-usage-chart'),
            ).toBeInTheDocument();
            expect(creditCardUsageChart).toHaveBeenLastCalledWith(
                expect.objectContaining({
                    accountId: 'account-1',
                    usage: creditCardUsage,
                }),
            );
        });

        it('offers no balance actions, only the account ones', async () => {
            renderPage(card);

            expect(
                screen.queryByRole('button', { name: 'Update balance' }),
            ).not.toBeInTheDocument();
            expect(
                screen.queryByRole('button', { name: 'Import balances' }),
            ).not.toBeInTheDocument();

            const menu = await openMoreOptionsMenu();
            expect(within(menu).queryByText('See balances')).toBeNull();
            expect(within(menu).getByText('Edit account')).toBeInTheDocument();
            expect(
                within(menu).getByText('Archive account'),
            ).toBeInTheDocument();
        });

        it('refreshes the usage after a transaction is created', () => {
            renderPage(card);

            const { onSuccess } = editTransactionDialog.mock.calls.at(
                -1,
            )![0] as { onSuccess: () => void };
            act(() => onSuccess());

            expect(router.reload).toHaveBeenCalledWith({
                only: ['transactions', 'account'],
            });
        });

        it('refreshes the usage after a listed transaction changes', () => {
            renderPage(card);

            const { onTransactionsChanged } = transactionList.mock.calls.at(
                -1,
            )![0] as { onTransactionsChanged: () => void };
            act(() => onTransactionsChanged());

            expect(router.reload).toHaveBeenCalledWith({ only: ['account'] });
        });
    });
});
