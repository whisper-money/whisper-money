import { type ChartComputedData } from '@/components/accounts/account-balance-chart';
import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { router } from '@inertiajs/react';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { useEffect, type ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AccountShow from './Show';

const { sharedProps } = vi.hoisted(() => ({
    sharedProps: { current: {} as Record<string, unknown> },
}));

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    router: { reload: vi.fn(), patch: vi.fn() },
    usePage: () => ({ props: sharedProps.current }),
    Link: ({ children, href }: { children: ReactNode; href: string }) => (
        <a href={href}>{children}</a>
    ),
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

const editAccountDialog = vi.fn();

vi.mock('@/components/accounts/edit-account-dialog', () => ({
    EditAccountDialog: (props: Record<string, unknown>) => {
        editAccountDialog(props);
        return null;
    },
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
        sharedProps.current = {};
    });

    describe('connection state', () => {
        const connection = {
            id: 'conn-1',
            aspsp_name: 'BBVA',
            provider: 'enablebanking',
            status: 'active',
        };
        const issue = { id: 'conn-1', aspsp_name: 'BBVA' };
        const fullListOfIssues = Array.from({ length: 10 }, (_, index) => ({
            id: `other-${index}`,
        }));
        const connectedAccount = {
            ...baseAccount,
            banking_connection_id: 'conn-1',
        };

        function renderConnected(props: Record<string, unknown> = {}) {
            sharedProps.current = {
                auth: { hasProPlan: true, bankAggregatorLocked: false },
                bankingConnections: [connection],
                bankConnectionIssues: [],
                ...props,
            };
            renderPage(connectedAccount);
        }

        it('names the bank, says it is active and links to the connections', () => {
            renderConnected();

            expect(screen.getByText('Connected to BBVA')).toBeInTheDocument();
            expect(screen.getByText('Active')).toBeInTheDocument();
            expect(
                screen.getByRole('link', { name: 'View connections →' }),
            ).toHaveAttribute('href', '/settings/connections');
        });

        it('asks for action when the connection needs the user', () => {
            renderConnected({ bankConnectionIssues: [issue] });

            expect(screen.getByText('Action required')).toBeInTheDocument();
            expect(
                screen.getByRole('link', { name: 'Review connections' }),
            ).toHaveAttribute('href', '/settings/connections');
            expect(screen.queryByText('Active')).not.toBeInTheDocument();
        });

        it('asks for action on an expired connection past the end of the list', () => {
            renderConnected({
                bankingConnections: [{ ...connection, status: 'expired' }],
                bankConnectionIssues: fullListOfIssues,
            });

            expect(screen.getByText('Action required')).toBeInTheDocument();
        });

        it.each([
            [
                'Not syncing',
                'the plan is off',
                { auth: { hasProPlan: false, bankAggregatorLocked: false } },
            ],
            [
                'Not syncing',
                'the plan leaves banks out',
                { auth: { hasProPlan: true, bankAggregatorLocked: true } },
            ],
            [
                'Retrying',
                'the last sync failed',
                { bankingConnections: [{ ...connection, status: 'error' }] },
            ],
            [
                null,
                'the list of issues is full',
                { bankConnectionIssues: fullListOfIssues },
            ],
        ])('says %s rather than active when %s', (label, _reason, props) => {
            renderConnected(props);

            expect(screen.getByText('Connected to BBVA')).toBeInTheDocument();
            expect(screen.queryByText('Active')).not.toBeInTheDocument();
            expect(
                screen.queryByText('Action required'),
            ).not.toBeInTheDocument();
            if (label) {
                expect(screen.getByText(label)).toBeInTheDocument();
            }
        });

        it('says nothing about connections on a manual account', () => {
            renderPage();

            expect(screen.queryByText(/Connected to/)).not.toBeInTheDocument();
        });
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

    it('opens the import balances drawer for connected accounts', async () => {
        renderPage(connectedAccount);

        expect(
            screen.queryByRole('button', { name: 'Import balances' }),
        ).not.toBeInTheDocument();

        const menu = await openMoreOptionsMenu();
        fireEvent.click(within(menu).getByText('Import balances'));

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

    describe('a loan', () => {
        const loan = { ...connectedAccount, type: 'loan' as const };

        // "Update owed amount" next to "Import owed amounts" pushed "More
        // options" off a phone's screen: one button stays, the rest moves into
        // the menu.
        it('updates the owed amount from the one button next to the menu', () => {
            renderPage(loan);

            expect(
                screen.queryByRole('button', { name: 'Import owed amounts' }),
            ).not.toBeInTheDocument();

            const updateButton = screen.getByRole('button', {
                name: 'Update owed amount',
            });
            expect(updateButton.parentElement).toHaveClass(
                'w-full',
                'sm:w-auto',
            );

            fireEvent.click(updateButton);
            expect(updateBalanceDialog).toHaveBeenLastCalledWith(
                expect.objectContaining({ open: true, account: loan }),
            );
        });

        it('keeps the owed amount history and the account actions in the menu', async () => {
            renderPage(loan);

            const menu = await openMoreOptionsMenu();
            expect(
                within(menu).getByText('See owed amounts'),
            ).toBeInTheDocument();
            expect(within(menu).getByText('Edit…')).toBeInTheDocument();
            expect(
                within(menu).getByText('Archive account'),
            ).toBeInTheDocument();

            fireEvent.click(within(menu).getByText('Import owed amounts'));
            expect(importBalancesDrawer).toHaveBeenLastCalledWith(
                expect.objectContaining({ open: true, accountId: 'account-1' }),
            );
        });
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

        describe('editing', () => {
            const propertyDetail = {
                id: 'detail-1',
                property_type: 'residential' as const,
                address: 'Main St 1',
                purchase_price: 24500000,
                purchase_date: '2019-03-14',
                area_value: '86',
                area_unit: 'sqm' as const,
                notes: null,
                revaluation_percentage: 2.5,
                linked_loan_account_id: 'loan-1',
                linked_loan_account: mortgagedProperty.linked_loan_account,
                current_market_value: null,
                current_loan_balance: null,
            };
            const loanDetail = {
                id: 'loan-detail-1',
                annual_interest_rate: '2.100',
                loan_term_months: 360,
                start_date: '2019-03-14',
                original_amount: 19600000,
                monthly_payment: 73500,
                remaining_months: 280,
            };
            const detailedProperty = {
                ...mortgagedProperty,
                real_estate_detail: propertyDetail,
                loan_detail: loanDetail,
            };

            /**
             * The header, the property card and the mortgage card used to
             * open three different editors; they now open one dialog, each
             * on its own tab.
             */
            it('opens the edit dialog on the account tab from the header', async () => {
                renderPage(detailedProperty);

                const menu = await openMoreOptionsMenu();
                fireEvent.click(within(menu).getByText('Edit…'));

                expect(editAccountDialog).toHaveBeenLastCalledWith(
                    expect.objectContaining({
                        open: true,
                        initialTab: 'account',
                    }),
                );
            });

            it('opens the edit dialog on the property tab from the property card', () => {
                renderPage(detailedProperty);

                const card = screen
                    .getByText('Property Details')
                    .closest('[data-slot="card"]') as HTMLElement;
                fireEvent.click(
                    within(card).getByRole('button', { name: 'Edit' }),
                );

                expect(editAccountDialog).toHaveBeenLastCalledWith(
                    expect.objectContaining({
                        open: true,
                        initialTab: 'property',
                    }),
                );
                // The card itself stays read-only.
                expect(
                    screen.queryByRole('button', { name: 'Save' }),
                ).not.toBeInTheDocument();
                expect(screen.getByText('Main St 1')).toBeInTheDocument();
            });

            it('opens the edit dialog on the mortgage tab from the loan card', () => {
                renderPage(detailedProperty);

                const card = screen
                    .getByText('Loan Details')
                    .closest('[data-slot="card"]') as HTMLElement;
                fireEvent.click(
                    within(card).getByRole('button', { name: 'Edit' }),
                );

                expect(editAccountDialog).toHaveBeenLastCalledWith(
                    expect.objectContaining({
                        open: true,
                        initialTab: 'loan',
                    }),
                );
                expect(
                    screen.queryByRole('button', { name: 'Save' }),
                ).not.toBeInTheDocument();
            });
        });

        it('fills the phone row with the update button next to the menu', () => {
            renderPage(property);

            expect(
                screen.getByRole('button', { name: 'Update market value' })
                    .parentElement,
            ).toHaveClass('w-full', 'sm:w-auto');
        });
    });

    it('opens the edit dialog on the loan tab to add a loan its terms', () => {
        renderPage({ ...baseAccount, type: 'loan', loan_detail: undefined });

        const card = screen
            .getByText('Loan Details')
            .closest('[data-slot="card"]') as HTMLElement;
        fireEvent.click(within(card).getByRole('button', { name: 'Add' }));

        expect(editAccountDialog).toHaveBeenLastCalledWith(
            expect.objectContaining({ open: true, initialTab: 'loan' }),
        );
    });

    it('opens the edit dialog on the account tab from a checking account menu', async () => {
        renderPage();

        const menu = await openMoreOptionsMenu();
        fireEvent.click(within(menu).getByText('Edit…'));

        expect(editAccountDialog).toHaveBeenLastCalledWith(
            expect.objectContaining({ open: true, initialTab: 'account' }),
        );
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
            expect(within(menu).getByText('Edit…')).toBeInTheDocument();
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
