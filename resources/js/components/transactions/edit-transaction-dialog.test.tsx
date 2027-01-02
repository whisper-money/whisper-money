import { manualCategorizationCount } from '@/lib/manual-categorization';
import { captureEvent } from '@/lib/posthog';
import { evaluateRulesForNewTransaction } from '@/lib/rule-engine';
import { transactionSyncService } from '@/services/transaction-sync';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { todayDateString } from '@/utils/date';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type React from 'react';
import { toast } from 'sonner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { EditTransactionDialog } from './edit-transaction-dialog';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));

vi.mock('@/components/shared/label-combobox', () => ({
    LabelCombobox: () => <div />,
}));

vi.mock('@/components/transactions/category-select', () => ({
    // Stands in for the combobox: it reports what it holds and offers every
    // category as a button, so a pick is one click.
    CategorySelect: ({
        value,
        onValueChange,
        categories,
        'data-testid': dataTestId,
    }: {
        value: string;
        onValueChange: (value: string) => void;
        categories: Category[];
        'data-testid'?: string;
    }) => (
        <div data-testid={dataTestId} data-value={value}>
            {categories.map((category) => (
                <button
                    key={category.id}
                    type="button"
                    onClick={() => onValueChange(category.id)}
                >
                    {category.name}
                </button>
            ))}
        </div>
    ),
}));

vi.mock('@/hooks/use-locale', () => ({
    useLocale: () => 'en-US',
}));

vi.mock('@/lib/posthog', () => ({
    captureEvent: vi.fn(),
}));

vi.mock('@/lib/rule-engine', () => ({
    evaluateRulesForNewTransaction: vi.fn(),
}));

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: {
        create: vi.fn(),
        update: vi.fn(),
        getById: vi.fn(),
        delete: vi.fn(),
    },
}));

vi.mock('@inertiajs/react', () => ({
    router: {
        visit: vi.fn(),
        reload: vi.fn(),
        delete: vi.fn(),
    },
    usePage: () => ({
        props: {
            auth: { user: { currency_code: 'EUR' } },
            currencies: {
                profile: [{ code: 'EUR', name: 'Euro' }],
                accounts: [
                    { code: 'EUR', name: 'Euro' },
                    { code: 'USD', name: 'US Dollar' },
                ],
                decimals: { EUR: 2, USD: 2 },
            },
        },
    }),
}));

vi.mock('sonner', () => ({
    toast: {
        success: vi.fn(),
        error: vi.fn(),
    },
}));

vi.mock('@/components/ui/select', () => ({
    // The dialog renders more than one Select; a named one gets a testid of its
    // own so the account's stays unambiguous.
    Select: ({
        name,
        value,
        onValueChange,
        children,
    }: {
        name?: string;
        value?: string;
        onValueChange?: (value: string) => void;
        children: React.ReactNode;
    }) => (
        <div
            data-testid={name ? `${name}-value` : 'account-value'}
            data-value={value ?? ''}
            onClick={(event) => {
                const next = (event.target as HTMLElement).dataset.selectValue;
                if (next) {
                    onValueChange?.(next);
                }
            }}
        >
            {children}
        </div>
    ),
    SelectTrigger: ({ children, ...props }: React.ComponentProps<'div'>) => (
        <div {...props}>{children}</div>
    ),
    SelectContent: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    SelectItem: ({
        value,
        children,
    }: {
        value: string;
        children: React.ReactNode;
    }) => <div data-select-value={value}>{children}</div>,
    SelectValue: ({
        placeholder,
        children,
    }: {
        placeholder?: string;
        children?: React.ReactNode;
    }) => <span>{children ?? placeholder}</span>,
}));

vi.mock('@/components/ui/dialog', () => ({
    Dialog: ({
        children,
        open,
    }: {
        children: React.ReactNode;
        open: boolean;
    }) => (open ? <div>{children}</div> : null),
    DialogContent: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogDescription: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogFooter: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogHeader: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogTitle: ({ children }: { children: React.ReactNode }) => (
        <h2>{children}</h2>
    ),
}));

/** Opens the collapsed disclosure holding what the bank or file brought. */
function openSourceDetails() {
    fireEvent.click(screen.getByTestId('transaction-source-details'));
}

function openMoreActions() {
    fireEvent.pointerDown(
        screen.getByRole('button', { name: 'More actions' }),
        {
            button: 0,
            ctrlKey: false,
        },
    );
}

describe('EditTransactionDialog', () => {
    beforeEach(() => {
        globalThis.ResizeObserver = class {
            observe() {}
            unobserve() {}
            disconnect() {}
        };
        Object.defineProperty(globalThis, 'localStorage', {
            value: {
                getItem: vi.fn(() => null),
                setItem: vi.fn(),
            },
            configurable: true,
        });
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it('shows counterparty names in the read-only details', () => {
        render(
            <EditTransactionDialog
                transaction={{
                    id: 'tx-1',
                    user_id: 'user-1',
                    account_id: 'account-1',
                    category_id: null,
                    description: 'Card payment',
                    transaction_date: '2026-05-27',
                    amount: -1200,
                    currency_code: 'EUR',
                    notes: null,
                    creditor_name: 'Amazon EU',
                    debtor_name: 'Victor Falcon',
                    source: 'imported',
                    created_at: '2026-05-27T00:00:00Z',
                    updated_at: '2026-05-27T00:00:00Z',
                    label_ids: [],
                }}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(screen.queryByText('Creditor')).not.toBeInTheDocument();

        openSourceDetails();

        expect(screen.getByText('Creditor')).toBeInTheDocument();
        expect(screen.getByText('Amazon EU')).toBeInTheDocument();
        expect(screen.getByText('Debtor')).toBeInTheDocument();
        expect(screen.getByText('Victor Falcon')).toBeInTheDocument();
    });

    it('shows the whole concept in the header instead of truncating it', () => {
        const longDescription =
            'Adeudo de Comunidad de Propietarios y Verificacion Pago Mensual Extraordinario';

        render(
            <EditTransactionDialog
                transaction={{
                    id: 'tx-1',
                    user_id: 'user-1',
                    account_id: 'account-1',
                    category_id: null,
                    description: longDescription,
                    transaction_date: '2026-05-27',
                    amount: -1200,
                    currency_code: 'EUR',
                    notes: null,
                    source: 'imported',
                    created_at: '2026-05-27T00:00:00Z',
                    updated_at: '2026-05-27T00:00:00Z',
                    label_ids: [],
                }}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        const header = screen.getByTestId('transaction-header-description');

        // The name is the editable field itself, a textarea that wraps.
        expect(header.tagName).toBe('TEXTAREA');
        expect(header).toHaveValue(longDescription);
        expect(header.className).not.toContain('truncate');
        expect(screen.getAllByText(longDescription)).toHaveLength(1);

        // What makes it as tall as its text is a hidden copy of the current
        // value, which nothing but the layout may notice.
        const copy = header.nextElementSibling;
        expect(copy).toHaveAttribute('aria-hidden', 'true');
        expect(copy).toHaveAttribute('data-value', longDescription);

        fireEvent.change(header, { target: { value: 'Rent\nJune' } });
        expect(header).toHaveValue('Rent June');
        expect(copy).toHaveAttribute('data-value', 'Rent June');
    });

    const checkingAccount = {
        id: 'account-1',
        name: 'Checking',
        bank: null,
        type: 'checking' as const,
        currency_code: 'EUR',
        banking_connection_id: null,
        external_account_id: null,
        linked_at: null,
    };

    function renderCreateDialog(
        props: Partial<React.ComponentProps<typeof EditTransactionDialog>> = {},
    ) {
        return render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
                {...props}
            />,
        );
    }

    async function fillAndSubmit(testId: string) {
        fireEvent.change(
            screen.getByPlaceholderText('Transaction description'),
            { target: { value: 'Dinner' } },
        );
        const amountInput = screen.getByPlaceholderText('0.00');
        fireEvent.change(amountInput, { target: { value: '25' } });
        fireEvent.blur(amountInput);
        fireEvent.click(screen.getByTestId(testId));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalled();
        });
    }

    it('falls back to the first account when nothing else names one', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
            />,
        );

        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-1',
        );
    });

    it('leaves the account empty when there is none to pick', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
            />,
        );

        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            '',
        );
    });

    it('falls back to the profile currency while no account is selected', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
            />,
        );

        expect(screen.getByText('EUR')).toBeInTheDocument();
        expect(screen.getByTestId('currency_code-value')).toHaveAttribute(
            'data-value',
            'EUR',
        );
    });

    it('shows each account currency in the account options', async () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[
                    checkingAccount,
                    {
                        ...checkingAccount,
                        id: 'account-2',
                        name: 'Savings',
                        currency_code: 'PEN',
                    },
                ]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
            />,
        );

        expect(await screen.findByText('Checking · EUR')).toBeInTheDocument();
        expect(screen.getByText('Savings · PEN')).toBeInTheDocument();
    });

    it('auto-selects the account matching initialAccountId (account page)', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
            />,
        );

        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-1',
        );
    });

    it('offers to update the balance by default in create mode', () => {
        renderCreateDialog();

        expect(screen.getByTestId('balance-chip')).toHaveAttribute(
            'aria-pressed',
            'true',
        );

        fireEvent.click(screen.getByTestId('toggle-more-options'));

        expect(screen.getByRole('checkbox')).toBeChecked();
    });

    it('lets you edit every field of a manually created transaction', () => {
        render(
            <EditTransactionDialog
                transaction={{
                    id: 'tx-manual',
                    user_id: 'user-1',
                    account_id: 'account-1',
                    category_id: null,
                    description: 'Groceries',
                    transaction_date: '2026-05-27',
                    amount: -1200,
                    currency_code: 'EUR',
                    notes: null,
                    creditor_name: null,
                    debtor_name: null,
                    source: 'manually_created',
                    created_at: '2026-05-27T00:00:00Z',
                    updated_at: '2026-05-27T00:00:00Z',
                    label_ids: [],
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        // Amount, date and description render as editable inputs, not read-only text.
        expect(screen.getByPlaceholderText('0.00')).toBeInTheDocument();
        expect(
            screen.getByPlaceholderText('Transaction description'),
        ).toBeInTheDocument();
        expect(
            document.querySelector('input[type="date"]'),
        ).toBeInTheDocument();
    });

    it('keeps the amount read-only for an imported transaction but lets the date and description move', () => {
        // Dates leave out the year only while it is the current one.
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2026-05-28T12:00:00'));

        render(
            <EditTransactionDialog
                transaction={{
                    id: 'tx-imported',
                    user_id: 'user-1',
                    account_id: 'account-1',
                    category_id: null,
                    description: 'Card payment',
                    transaction_date: '2026-05-27',
                    amount: -1200,
                    currency_code: 'EUR',
                    notes: null,
                    creditor_name: null,
                    debtor_name: null,
                    source: 'imported',
                    created_at: '2026-05-27T00:00:00Z',
                    updated_at: '2026-05-27T00:00:00Z',
                    label_ids: [],
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(screen.queryByPlaceholderText('0.00')).not.toBeInTheDocument();
        expect(
            screen.getByPlaceholderText('Transaction description'),
        ).toHaveValue('Card payment');

        // The date still moves — it decides which month the row counts towards.
        expect(document.querySelector('input[type="date"]')).toHaveValue(
            '2026-05-27',
        );
        expect(
            screen.getByText(
                'The date decides which month and budget it counts towards; my share, how much of the amount is yours.',
            ),
        ).toBeInTheDocument();

        expect(
            screen.getByTestId('transaction-header-description'),
        ).toHaveValue('Card payment');
        expect(screen.getByTestId('transaction-header-meta')).toHaveTextContent(
            'May 27 · CheckingFrom a file',
        );

        // The locked data waits in a collapsed details card.
        openSourceDetails();
        expect(screen.getByText('Imported from a file')).toBeInTheDocument();
        expect(
            screen.getByText("These come from the file and can't be changed."),
        ).toBeInTheDocument();
    });

    it('explains why the balance stays put on a connected account', () => {
        const connectedAccount = {
            ...checkingAccount,
            id: 'account-connected',
            banking_connection_id: 'connection-1',
        };

        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[connectedAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-connected"
            />,
        );

        expect(screen.queryByTestId('balance-chip')).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('toggle-more-options'));

        expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
        expect(
            screen.getByText(
                "This account's balance comes from your bank, so it won't change.",
            ),
        ).toBeInTheDocument();
    });

    const manualTransaction = {
        id: 'tx-manual',
        user_id: 'user-1',
        account_id: 'account-1',
        category_id: null,
        description: 'Groceries',
        transaction_date: '2026-05-27',
        amount: -1200,
        currency_code: 'EUR',
        notes: null,
        creditor_name: null,
        debtor_name: null,
        source: 'manually_created' as const,
        created_at: '2026-05-27T00:00:00Z',
        updated_at: '2026-05-27T00:00:00Z',
        label_ids: [],
    };

    describe('renaming a bank or imported transaction', () => {
        const bankTransaction: ServerTransaction = {
            ...manualTransaction,
            id: 'tx-bank',
            source: 'enablebanking',
            description: 'Mercadona weekly shop',
            source_description: 'COMPRA TARJ 4512 MERCADONA SA',
        };

        function renderBankTransaction(transaction: ServerTransaction) {
            render(
                <EditTransactionDialog
                    transaction={transaction}
                    categories={[]}
                    accounts={[checkingAccount]}
                    banks={[]}
                    labels={[]}
                    open
                    onOpenChange={vi.fn()}
                    onSuccess={vi.fn()}
                    mode="edit"
                />,
            );

            // A manual row has no details to open.
            if (transaction.source !== 'manually_created') {
                openSourceDetails();
            }
        }

        it('shows the original text under a renamed description', () => {
            renderBankTransaction(bankTransaction);

            expect(
                screen.getByTestId('original-transaction-description'),
            ).toHaveTextContent('Original: COMPRA TARJ 4512 MERCADONA SA');
        });

        it('shows nothing while the description is still the original', () => {
            renderBankTransaction({
                ...bankTransaction,
                description: 'COMPRA TARJ 4512 MERCADONA SA',
            });

            expect(
                screen.queryByTestId('original-transaction-description'),
            ).not.toBeInTheDocument();
        });

        it('shows nothing until the backfill fills the original in', () => {
            renderBankTransaction({
                ...bankTransaction,
                source_description: null,
            });

            expect(
                screen.queryByTestId('original-transaction-description'),
            ).not.toBeInTheDocument();
        });

        it('offers the original as soon as the field moves off it', () => {
            renderBankTransaction({
                ...bankTransaction,
                description: 'COMPRA TARJ 4512 MERCADONA SA',
            });

            fireEvent.change(
                screen.getByPlaceholderText('Transaction description'),
                { target: { value: 'Groceries' } },
            );

            expect(
                screen.getByTestId('original-transaction-description'),
            ).toBeInTheDocument();
        });

        it('restores the original and saves it like any edit', async () => {
            vi.mocked(transactionSyncService.update).mockResolvedValue(
                {} as never,
            );
            renderBankTransaction(bankTransaction);

            fireEvent.click(
                screen.getByRole('button', {
                    name: 'Restore the original description',
                }),
            );

            expect(
                screen.getByPlaceholderText('Transaction description'),
            ).toHaveValue('COMPRA TARJ 4512 MERCADONA SA');
            expect(
                screen.queryByTestId('original-transaction-description'),
            ).not.toBeInTheDocument();

            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() => {
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-bank',
                    expect.objectContaining({
                        description: 'COMPRA TARJ 4512 MERCADONA SA',
                    }),
                    expect.anything(),
                );
            });
        });

        it('saves a new name for the description', async () => {
            vi.mocked(transactionSyncService.update).mockResolvedValue(
                {} as never,
            );
            renderBankTransaction(bankTransaction);

            fireEvent.change(
                screen.getByPlaceholderText('Transaction description'),
                { target: { value: 'Groceries' } },
            );
            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() => {
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-bank',
                    expect.objectContaining({ description: 'Groceries' }),
                    expect.anything(),
                );
            });
            expect(transactionSyncService.update).toHaveBeenCalledWith(
                'tx-bank',
                expect.not.objectContaining({ amount: expect.anything() }),
                expect.anything(),
            );
        });

        it('never offers an original on a manually created transaction', () => {
            renderBankTransaction({
                ...manualTransaction,
                source_description: manualTransaction.description,
            });

            fireEvent.change(
                screen.getByPlaceholderText('Transaction description'),
                { target: { value: 'Something else' } },
            );

            expect(
                screen.queryByTestId('original-transaction-description'),
            ).not.toBeInTheDocument();
        });

        it('never offers an original on a part of a split', () => {
            renderBankTransaction({
                ...bankTransaction,
                split_parent_id: 'tx-original',
            });

            expect(
                screen.queryByTestId('original-transaction-description'),
            ).not.toBeInTheDocument();
        });
    });

    describe('my share', () => {
        const jointAccount = {
            ...checkingAccount,
            name: 'Joint',
            ownership_percentage: 50,
        };

        function renderShareDialog(onSuccess = vi.fn()) {
            render(
                <EditTransactionDialog
                    transaction={manualTransaction}
                    categories={[]}
                    accounts={[jointAccount]}
                    banks={[]}
                    labels={[]}
                    open
                    onOpenChange={vi.fn()}
                    onSuccess={onSuccess}
                    mode="edit"
                />,
            );

            return onSuccess;
        }

        beforeEach(() => {
            vi.mocked(transactionSyncService.update).mockResolvedValue(
                {} as never,
            );
        });

        it("says the share follows the account's, and sends none when it is left alone", async () => {
            renderShareDialog();

            expect(
                screen.getByTestId('transaction-share-row'),
            ).toHaveTextContent('My shareSame as the account50%');

            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() =>
                expect(transactionSyncService.update).toHaveBeenCalled(),
            );
            expect(
                vi.mocked(transactionSyncService.update).mock.calls[0][1],
            ).not.toHaveProperty('ownership_percentage');
        });

        it('picks a share in its own view and saves it with the rest', async () => {
            const onSuccess = renderShareDialog();

            fireEvent.click(screen.getByTestId('transaction-share-row'));
            expect(screen.getByTestId('transaction-share-panel')).toBeTruthy();
            expect(screen.queryByTestId('submit-transaction')).toBeNull();

            fireEvent.click(screen.getByRole('button', { name: '25%' }));
            fireEvent.click(screen.getByTestId('transaction-share-apply'));

            // Applying only goes back to the form: nothing is saved yet.
            expect(transactionSyncService.update).not.toHaveBeenCalled();
            expect(
                screen.getByTestId('transaction-share-row'),
            ).toHaveTextContent('My shareChanged on this transaction25%');

            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() =>
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-manual',
                    expect.objectContaining({ ownership_percentage: 25 }),
                    expect.anything(),
                ),
            );
            expect(onSuccess).toHaveBeenCalledWith(
                expect.objectContaining({
                    ownership_percentage: 25,
                    effective_ownership_percentage: 25,
                }),
            );
        });

        it('will not apply an unreadable share after passing through the amount', () => {
            renderShareDialog();

            fireEvent.click(screen.getByTestId('transaction-share-row'));
            fireEvent.change(screen.getByLabelText('Percentage'), {
                target: { value: 'abc' },
            });
            fireEvent.focus(screen.getByLabelText('Or the amount'));
            fireEvent.blur(screen.getByLabelText('Or the amount'));

            expect(screen.getByLabelText('Percentage')).toHaveValue('abc');
            expect(
                screen.getByTestId('transaction-share-apply'),
            ).toBeDisabled();
        });

        it('goes back to the form without changing the share', () => {
            renderShareDialog();

            fireEvent.click(screen.getByTestId('transaction-share-row'));
            fireEvent.click(screen.getByRole('button', { name: '25%' }));
            fireEvent.click(screen.getByRole('button', { name: 'Back' }));
            fireEvent.click(screen.getByRole('button', { name: 'Discard' }));

            expect(
                screen.getByTestId('transaction-share-row'),
            ).toHaveTextContent('Same as the account50%');
        });

        it("hands a share of its own back to the account's", async () => {
            const onSuccess = vi.fn();
            render(
                <EditTransactionDialog
                    transaction={{
                        ...manualTransaction,
                        ownership_percentage: 25,
                    }}
                    categories={[]}
                    accounts={[jointAccount]}
                    banks={[]}
                    labels={[]}
                    open
                    onOpenChange={vi.fn()}
                    onSuccess={onSuccess}
                    mode="edit"
                />,
            );

            fireEvent.click(screen.getByTestId('transaction-share-row'));
            fireEvent.click(
                screen.getByRole('button', { name: "Use the account's (50%)" }),
            );
            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() =>
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-manual',
                    expect.objectContaining({ ownership_percentage: null }),
                    expect.anything(),
                ),
            );
            expect(onSuccess).toHaveBeenCalledWith(
                expect.objectContaining({
                    ownership_percentage: null,
                    effective_ownership_percentage: 50,
                }),
            );
        });
    });

    describe('on a credit card', () => {
        const creditCard = {
            ...checkingAccount,
            id: 'account-card',
            name: 'Visa',
            type: 'credit_card' as const,
        };

        function renderCardDialog(
            props: Partial<
                React.ComponentProps<typeof EditTransactionDialog>
            > = {},
        ) {
            return renderCreateDialog({
                accounts: [creditCard],
                initialAccountId: 'account-card',
                ...props,
            });
        }

        it('offers no balance update', async () => {
            vi.mocked(transactionSyncService.create).mockResolvedValue({
                id: 'tx-new',
            } as never);

            renderCardDialog();

            expect(
                screen.queryByTestId('balance-chip'),
            ).not.toBeInTheDocument();

            fireEvent.click(screen.getByTestId('toggle-more-options'));

            expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
            expect(
                screen.queryByText(
                    "This account's balance comes from your bank, so it won't change.",
                ),
            ).not.toBeInTheDocument();

            await fillAndSubmit('submit-transaction');

            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.anything(),
                { updateBalance: false },
            );
        });

        it('sends no balance update when editing a card transaction', async () => {
            vi.mocked(transactionSyncService.update).mockResolvedValue(
                {} as never,
            );

            renderCardDialog({
                mode: 'edit',
                initialAccountId: null,
                transaction: {
                    ...manualTransaction,
                    account_id: 'account-card',
                },
            });

            fireEvent.change(screen.getByPlaceholderText('0.00'), {
                target: { value: '30' },
            });
            fireEvent.click(screen.getByTestId('submit-transaction'));

            await waitFor(() => {
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-manual',
                    expect.anything(),
                    { updateBalance: false },
                );
            });
        });
    });

    it('closes the dialog and asks the parent to delete from More actions', async () => {
        const rowActions = rowActionHandlers();
        const onOpenChange = vi.fn();

        renderWithRowActions(manualTransaction, rowActions, onOpenChange);

        // The footer holds Save alone; Delete lives in the menu.
        expect(
            screen.queryByRole('button', { name: 'Delete' }),
        ).not.toBeInTheDocument();

        openMoreActions();
        fireEvent.click(
            await screen.findByRole('menuitem', { name: 'Delete' }),
        );

        expect(onOpenChange).toHaveBeenCalledWith(false);
        expect(rowActions.onDelete).toHaveBeenCalledWith(manualTransaction);
    });

    it('closes the dialog and asks the parent to split when the split row is clicked', () => {
        const onSplit = vi.fn();
        const onOpenChange = vi.fn();

        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={onOpenChange}
                onSuccess={vi.fn()}
                onSplit={onSplit}
                mode="edit"
            />,
        );

        expect(
            screen.queryByRole('button', { name: 'Cancel' }),
        ).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('split-transaction'));

        expect(onOpenChange).toHaveBeenCalledWith(false);
        expect(onSplit).toHaveBeenCalledWith(manualTransaction);
    });

    function rowActionHandlers() {
        return {
            onEdit: vi.fn(),
            onDuplicate: vi.fn(),
            onReEvaluateRules: vi.fn(),
            onAutomate: vi.fn(),
            onDelete: vi.fn(),
            onSplit: vi.fn(),
            onUnsplit: vi.fn(),
            onShare: vi.fn(),
            onAddToRecurringCharge: vi.fn(),
        };
    }

    function renderWithRowActions(
        transaction: ServerTransaction,
        rowActions = rowActionHandlers(),
        onOpenChange = vi.fn(),
    ) {
        render(
            <EditTransactionDialog
                transaction={transaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={onOpenChange}
                onSuccess={vi.fn()}
                rowActions={rowActions}
                mode="edit"
            />,
        );
    }

    async function moreActionsLabels() {
        openMoreActions();

        return (await screen.findAllByRole('menuitem')).map(
            (item) => item.textContent,
        );
    }

    it('offers the row menu actions, edit aside, in the More actions menu', async () => {
        renderWithRowActions(manualTransaction);

        expect(await moreActionsLabels()).toEqual([
            'Duplicate',
            'Split',
            'My share…100%',
            'Add to a recurring charge',
            'Apply rules',
            'Create rule',
            'Delete',
        ]);
    });

    it('follows the row menu on a split part: no duplicate, split or delete, but merge back', async () => {
        renderWithRowActions({
            ...manualTransaction,
            split_parent_id: 'parent-1',
        });

        expect(await moreActionsLabels()).toEqual([
            'My share…100%',
            'Add to a recurring charge',
            'Apply rules',
            'Create rule',
            'Merge the split back',
        ]);
    });

    it.each([
        ['Duplicate', 'onDuplicate'],
        ['Split', 'onSplit'],
        ['Apply rules', 'onReEvaluateRules'],
        ['Create rule', 'onAutomate'],
        ['Delete', 'onDelete'],
    ] as const)(
        'closes the dialog and calls the %s handler from the More actions menu',
        async (label, handler) => {
            const rowActions = rowActionHandlers();
            const onOpenChange = vi.fn();

            renderWithRowActions(manualTransaction, rowActions, onOpenChange);
            openMoreActions();
            fireEvent.click(
                await screen.findByRole('menuitem', { name: label }),
            );

            expect(onOpenChange).toHaveBeenCalledWith(false);
            expect(rowActions[handler]).toHaveBeenCalledWith(manualTransaction);
        },
    );

    it('hides the More actions menu without row actions', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(
            screen.queryByRole('button', { name: 'More actions' }),
        ).not.toBeInTheDocument();
    });

    it('offers no Delete without row actions', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(
            screen.queryByRole('button', { name: 'Delete' }),
        ).not.toBeInTheDocument();
    });

    it('keeps description editable for a split part while the rest stays locked', () => {
        render(
            <EditTransactionDialog
                transaction={{
                    ...manualTransaction,
                    id: 'tx-part',
                    split_parent_id: 'tx-original',
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(
            screen.getByPlaceholderText('Transaction description'),
        ).toBeInTheDocument();
        expect(screen.queryByPlaceholderText('0.00')).not.toBeInTheDocument();
        expect(
            document.querySelector('input[type="date"]'),
        ).not.toBeInTheDocument();
        // The locked date shows up in the header's meta line instead.
        expect(screen.getByTestId('transaction-header-meta')).toHaveTextContent(
            'May 27',
        );
        openSourceDetails();
        expect(
            screen.getByText('Part of a split transaction'),
        ).toBeInTheDocument();
    });

    const importedTransaction = {
        id: 'tx-imported',
        user_id: 'user-1',
        account_id: 'account-1',
        category_id: null,
        description: 'Card payment',
        transaction_date: '2026-05-27',
        amount: -1200,
        currency_code: 'EUR',
        notes: null,
        creditor_name: null,
        debtor_name: null,
        source: 'imported' as const,
        created_at: '2026-05-27T00:00:00Z',
        updated_at: '2026-05-27T00:00:00Z',
        label_ids: [],
    };

    it('shows the source date once the transaction has been moved', () => {
        render(
            <EditTransactionDialog
                transaction={{
                    ...importedTransaction,
                    transaction_date: '2026-06-01',
                    source_date: '2026-05-27',
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(
            screen.getByTestId('original-transaction-date'),
        ).toHaveTextContent('Original date: May 27');
    });

    it('shows the source date as soon as the field moves off it, before saving', () => {
        render(
            <EditTransactionDialog
                transaction={importedTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        // Nothing to point at while the field still sits on the source's day.
        expect(
            screen.queryByTestId('original-transaction-date'),
        ).not.toBeInTheDocument();

        const dateInput = document.querySelector(
            'input[type="date"]',
        ) as HTMLInputElement;
        fireEvent.change(dateInput, { target: { value: '2026-06-01' } });

        expect(
            screen.getByTestId('original-transaction-date'),
        ).toHaveTextContent('Original date: May 27');

        // Moving it back onto the source's own day hides it again.
        fireEvent.change(dateInput, { target: { value: '2026-05-27' } });

        expect(
            screen.queryByTestId('original-transaction-date'),
        ).not.toBeInTheDocument();
    });

    it('never offers a source date on a manually created transaction', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        const dateInput = document.querySelector(
            'input[type="date"]',
        ) as HTMLInputElement;
        fireEvent.change(dateInput, { target: { value: '2026-06-01' } });

        expect(
            screen.queryByTestId('original-transaction-date'),
        ).not.toBeInTheDocument();
    });

    // Sentry PHP-LARAVEL-5G: Chromium lets the year segment take six digits, and
    // formatting the "20266-10-01" that leaves behind threw during render.
    it('keeps rendering when the date field holds a year past four digits', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        const dateInput = document.querySelector(
            'input[type="date"]',
        ) as HTMLInputElement;
        fireEvent.change(dateInput, { target: { value: '20266-10-01' } });

        expect(dateInput).toHaveValue('20266-10-01');
        expect(screen.getByText('Edit Transaction')).toBeInTheDocument();
    });

    it('persists description edits on a split part', async () => {
        vi.mocked(transactionSyncService.update).mockResolvedValue({} as never);

        render(
            <EditTransactionDialog
                transaction={{
                    ...manualTransaction,
                    id: 'tx-part',
                    split_parent_id: 'tx-original',
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        fireEvent.change(
            screen.getByPlaceholderText('Transaction description'),
            { target: { value: 'Groceries — my half' } },
        );
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.update).toHaveBeenCalledWith(
                'tx-part',
                expect.objectContaining({
                    description: 'Groceries — my half',
                }),
                expect.anything(),
            );
        });
    });

    it('counts a category picked while editing as categorized by hand', async () => {
        window.sessionStorage.clear();
        vi.mocked(transactionSyncService.update).mockResolvedValue({} as never);

        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[
                    { id: 'category-1', name: 'Groceries' } as Category,
                ]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        fireEvent.click(screen.getByText('Groceries'));
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() =>
            expect(manualCategorizationCount('user-1')).toBe(1),
        );
    });

    it('submits expenses as negative amounts by default', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
            />,
        );

        fireEvent.change(
            screen.getByPlaceholderText('Transaction description'),
            { target: { value: 'Dinner' } },
        );
        const amountInput = screen.getByPlaceholderText('0.00');
        fireEvent.change(amountInput, { target: { value: '25' } });
        fireEvent.blur(amountInput);
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.objectContaining({ amount: -2500 }),
                expect.anything(),
            );
        });
    });

    it('submits positive amounts when income is selected', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
            />,
        );

        fireEvent.click(screen.getByTestId('transaction-type-income'));
        fireEvent.change(
            screen.getByPlaceholderText('Transaction description'),
            { target: { value: 'Salary' } },
        );
        const amountInput = screen.getByPlaceholderText('0.00');
        fireEvent.change(amountInput, { target: { value: '25' } });
        fireEvent.blur(amountInput);
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.objectContaining({ amount: 2500 }),
                expect.anything(),
            );
        });
    });

    it('shows the absolute amount with the expense toggle active when editing', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(screen.getByDisplayValue('12.00')).toBeInTheDocument();
        expect(screen.getByTestId('transaction-type-expense')).toHaveAttribute(
            'data-state',
            'on',
        );
    });

    it('defaults the currency to the account it is being added to', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[{ ...checkingAccount, currency_code: 'USD' }]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
            />,
        );

        expect(screen.getByTestId('currency_code-value')).toHaveAttribute(
            'data-value',
            'USD',
        );
        expect(screen.getByText('USD')).toBeInTheDocument();
    });

    it('stores the picked currency rather than the account one', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue(
            manualTransaction,
        );

        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
                initialAccountId="account-1"
            />,
        );

        fireEvent.click(screen.getByText('USD - US Dollar'));

        fireEvent.change(
            screen.getByPlaceholderText('Transaction description'),
            { target: { value: 'Hotel' } },
        );
        const amountInput = screen.getByPlaceholderText('0.00');
        fireEvent.change(amountInput, { target: { value: '40' } });
        fireEvent.blur(amountInput);
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.objectContaining({
                    amount: -4000,
                    currency_code: 'USD',
                }),
                expect.anything(),
            );
        });
    });

    it('shows what a foreign-currency amount comes to in the account currency', async () => {
        const fetchMock = vi.fn().mockResolvedValue({
            ok: true,
            json: async () => ({ amount: 3700 }),
        });
        vi.stubGlobal('fetch', fetchMock);

        render(
            <EditTransactionDialog
                transaction={{ ...manualTransaction, currency_code: 'USD' }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(await screen.findByTestId('converted-amount')).toHaveTextContent(
            '\u2248 €37.00 in the account currency',
        );
        expect(fetchMock).toHaveBeenCalledWith(
            '/api/exchange-rate?from=USD&to=EUR&date=2026-05-27&amount=1200',
        );

        vi.unstubAllGlobals();
    });

    it('shows nothing extra when the transaction is in the account currency', async () => {
        const fetchMock = vi.fn();
        vi.stubGlobal('fetch', fetchMock);

        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        await waitFor(() => {
            expect(screen.getByDisplayValue('12.00')).toBeInTheDocument();
        });
        expect(
            screen.queryByTestId('converted-amount'),
        ).not.toBeInTheDocument();
        expect(fetchMock).not.toHaveBeenCalled();

        vi.unstubAllGlobals();
    });

    it('keeps the original alone when no rate can be found', async () => {
        vi.stubGlobal(
            'fetch',
            vi.fn().mockResolvedValue({
                ok: true,
                json: async () => ({ amount: null }),
            }),
        );

        render(
            <EditTransactionDialog
                transaction={{ ...manualTransaction, currency_code: 'USD' }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        await waitFor(() => {
            expect(screen.getByDisplayValue('12.00')).toBeInTheDocument();
        });
        expect(
            screen.queryByTestId('converted-amount'),
        ).not.toBeInTheDocument();

        vi.unstubAllGlobals();
    });

    it('adds the account-currency figure to a locked transaction details', async () => {
        vi.stubGlobal(
            'fetch',
            vi.fn().mockResolvedValue({
                ok: true,
                json: async () => ({ amount: -1100 }),
            }),
        );

        render(
            <EditTransactionDialog
                transaction={{
                    ...manualTransaction,
                    source: 'imported' as const,
                    currency_code: 'USD',
                }}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );
        openSourceDetails();

        expect(
            await screen.findByText('In account currency'),
        ).toBeInTheDocument();
        expect(screen.getByText('-€11.00')).toBeInTheDocument();

        vi.unstubAllGlobals();
    });

    it('hides the Delete button in create mode', () => {
        render(
            <EditTransactionDialog
                transaction={null}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="create"
            />,
        );

        expect(
            screen.queryByRole('button', { name: 'Delete' }),
        ).not.toBeInTheDocument();
    });

    it('opens the create form collapsed, with the rest behind More options', () => {
        renderCreateDialog();

        expect(screen.queryByText('Category')).not.toBeInTheDocument();
        expect(screen.queryByText('Labels')).not.toBeInTheDocument();
        expect(screen.queryByLabelText('Date')).not.toBeInTheDocument();
        expect(screen.queryByLabelText(/Note/)).not.toBeInTheDocument();
        expect(screen.getByTestId('date-chip')).toBeInTheDocument();
        expect(screen.getByTestId('balance-chip')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('toggle-more-options'));

        expect(screen.getByText('Category')).toBeInTheDocument();
        expect(screen.getByText('Labels')).toBeInTheDocument();
        expect(screen.getByLabelText('Date')).toBeInTheDocument();
        expect(screen.queryByTestId('date-chip')).not.toBeInTheDocument();
    });

    it('leaves edit mode showing every field, with nothing to expand', () => {
        render(
            <EditTransactionDialog
                transaction={manualTransaction}
                categories={[]}
                accounts={[checkingAccount]}
                banks={[]}
                labels={[]}
                open
                onOpenChange={vi.fn()}
                onSuccess={vi.fn()}
                mode="edit"
            />,
        );

        expect(screen.getByText('Category')).toBeInTheDocument();
        expect(screen.getByLabelText('Date')).toBeInTheDocument();
        expect(
            screen.queryByTestId('toggle-more-options'),
        ).not.toBeInTheDocument();
        expect(screen.queryByTestId('date-chip')).not.toBeInTheDocument();
    });

    it('opens on the account the last manual transaction went to', () => {
        vi.mocked(localStorage.getItem).mockImplementation((key: string) =>
            key === 'whisper_money_last_transaction_account'
                ? 'account-2'
                : null,
        );

        renderCreateDialog({
            accounts: [
                checkingAccount,
                { ...checkingAccount, id: 'account-2' },
            ],
            initialAccountId: null,
        });

        expect(screen.getByTestId('account-chip')).toBeInTheDocument();
        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-2',
        );
    });

    it('reveals the date field from the date chip', () => {
        renderCreateDialog();

        expect(screen.getByTestId('date-chip')).toHaveTextContent('Today');

        fireEvent.click(screen.getByTestId('date-chip'));

        expect(screen.getByLabelText('Date')).toBeInTheDocument();
    });

    it('turns the balance off from the chip and remembers the choice', () => {
        renderCreateDialog();

        fireEvent.click(screen.getByTestId('balance-chip'));

        const chip = screen.getByTestId('balance-chip');
        expect(chip).toHaveAttribute('aria-pressed', 'false');
        expect(chip).toHaveTextContent('Leaves the balance alone');
        expect(localStorage.setItem).toHaveBeenCalledWith(
            'whisper_money_update_balance_on_transaction',
            'false',
        );
    });

    it('keeps the dialog open and the account when adding another', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);
        const onOpenChange = vi.fn();

        renderCreateDialog({ onOpenChange });
        await fillAndSubmit('submit-and-add-another');

        expect(onOpenChange).not.toHaveBeenCalled();
        expect(
            screen.getByPlaceholderText('Transaction description'),
        ).toHaveValue('');
        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-1',
        );
        expect(localStorage.setItem).toHaveBeenCalledWith(
            'whisper_money_last_transaction_account',
            'account-1',
        );
        await waitFor(() => {
            expect(screen.getByPlaceholderText('0.00')).toHaveFocus();
        });
    });

    it('names the category a rule picked while the form was collapsed', async () => {
        vi.mocked(evaluateRulesForNewTransaction).mockReturnValue({
            categoryId: 'category-1',
            labelIds: [],
            labels: [],
            note: null,
            rule: { title: 'Supermarkets' },
        } as never);
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);
        const onRequestEdit = vi.fn();

        renderCreateDialog({
            categories: [{ id: 'category-1', name: 'Groceries' } as Category],
            automationRules: [{ id: 'rule-1' } as AutomationRule],
            onRequestEdit,
        });
        await fillAndSubmit('submit-transaction');

        const [message, options] = vi.mocked(toast.success).mock.calls.at(-1)!;
        expect(message).toBe('Transaction saved');
        expect(options!.description).toBe('A rule categorized it as Groceries');

        options!.action!.onClick!(
            null as unknown as React.MouseEvent<HTMLButtonElement>,
        );
        expect(onRequestEdit).toHaveBeenCalled();

        await options!.cancel!.onClick!(
            null as unknown as React.MouseEvent<HTMLButtonElement>,
        );
        expect(transactionSyncService.delete).toHaveBeenCalledWith('tx-new', {
            updateBalance: true,
        });
        expect(captureEvent).toHaveBeenCalledWith(
            'transaction_created',
            expect.objectContaining({ rule_applied_category: true }),
        );
    });

    it('reports every created transaction with how it was entered', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({ origin: 'quick_add' });
        await fillAndSubmit('submit-transaction');

        expect(captureEvent).toHaveBeenCalledWith('transaction_created', {
            source: 'manually_created',
            origin: 'quick_add',
            expanded: false,
            saved_and_added_another: false,
            account_chip_changed: false,
            date_chip_changed: false,
            category_chip_changed: false,
            rule_applied_category: false,
        });
    });

    const groceries = { id: 'category-1', name: 'Groceries' } as Category;

    it('sets the category from the chip without expanding the form', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({ categories: [groceries] });

        const chip = screen.getByTestId('category-chip');
        expect(chip).toHaveAttribute('data-value', 'null');
        expect(screen.queryByTestId('category-select')).not.toBeInTheDocument();

        fireEvent.click(screen.getByText('Groceries'));
        await fillAndSubmit('submit-transaction');

        expect(transactionSyncService.create).toHaveBeenCalledWith(
            expect.objectContaining({ category_id: 'category-1' }),
            expect.anything(),
        );
        expect(captureEvent).toHaveBeenCalledWith(
            'transaction_created',
            expect.objectContaining({ category_chip_changed: true }),
        );
    });

    it('keeps the category the chip holds when adding another', async () => {
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({ categories: [groceries] });

        fireEvent.click(screen.getByText('Groceries'));
        await fillAndSubmit('submit-and-add-another');

        expect(screen.getByTestId('category-chip')).toHaveAttribute(
            'data-value',
            'category-1',
        );
    });

    it('keeps a rule from overwriting what the chip picked', async () => {
        vi.mocked(evaluateRulesForNewTransaction).mockReturnValue({
            categoryId: 'category-2',
            labelIds: [],
            labels: [],
            note: null,
            rule: { title: 'Supermarkets' },
        } as never);
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({
            categories: [groceries],
            automationRules: [{ id: 'rule-1' } as AutomationRule],
        });

        fireEvent.click(screen.getByText('Groceries'));
        await fillAndSubmit('submit-transaction');

        // The chip's pick wins: the rule only fills a category nobody chose.
        expect(transactionSyncService.create).toHaveBeenCalledWith(
            expect.objectContaining({ category_id: 'category-1' }),
            expect.anything(),
        );
        expect(captureEvent).toHaveBeenCalledWith(
            'transaction_created',
            expect.objectContaining({ rule_applied_category: false }),
        );
    });

    const savingsAccount = {
        ...checkingAccount,
        id: 'account-2',
        name: 'Savings',
    };

    const monthlyRent = {
        id: 'tx-rent',
        account_id: 'account-2',
        description: 'Rent',
        transaction_date: '2026-01-01',
        amount: -85000,
        currency_code: 'USD',
        category_id: 'category-1',
        label_ids: ['label-1'],
        notes: 'Flat on Main St',
        source: 'enablebanking',
    } as ServerTransaction;

    it('fills a duplicate in from the original, dated today', async () => {
        vi.mocked(evaluateRulesForNewTransaction).mockClear();
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({
            accounts: [checkingAccount, savingsAccount],
            categories: [groceries],
            automationRules: [{ id: 'rule-1' } as AutomationRule],
            duplicateFrom: monthlyRent,
        });

        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-2',
        );

        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.objectContaining({
                    account_id: 'account-2',
                    description: 'Rent',
                    amount: -85000,
                    currency_code: 'USD',
                    category_id: 'category-1',
                    label_ids: ['label-1'],
                    notes: 'Flat on Main St',
                    transaction_date: todayDateString(),
                    source: 'manually_created',
                }),
                expect.anything(),
            );
        });
        // The copy keeps what the user settled on; no rule gets a say.
        expect(evaluateRulesForNewTransaction).not.toHaveBeenCalled();
        expect(captureEvent).toHaveBeenCalledWith(
            'transaction_created',
            expect.objectContaining({
                origin: 'duplicate',
                category_chip_changed: false,
            }),
        );
    });

    it('leaves archived labels behind on a duplicate', async () => {
        vi.mocked(transactionSyncService.create).mockClear();
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({
            accounts: [checkingAccount, savingsAccount],
            labels: [
                { id: 'label-1', name: 'Home', archived_at: null },
                {
                    id: 'label-2',
                    name: 'Old flat',
                    archived_at: '2026-02-01T00:00:00Z',
                },
            ] as Label[],
            duplicateFrom: {
                ...monthlyRent,
                label_ids: ['label-1', 'label-2'],
            },
        });

        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => {
            expect(transactionSyncService.create).toHaveBeenCalledWith(
                expect.objectContaining({ label_ids: ['label-1'] }),
                expect.anything(),
            );
        });
    });

    it('falls back to the usual account when the original one is gone', () => {
        renderCreateDialog({ duplicateFrom: monthlyRent });

        expect(screen.getByTestId('account-value')).toHaveAttribute(
            'data-value',
            'account-1',
        );
    });

    it('treats what comes after a duplicate as a transaction of its own', async () => {
        vi.mocked(evaluateRulesForNewTransaction).mockClear();
        vi.mocked(captureEvent).mockClear();
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);

        renderCreateDialog({
            accounts: [checkingAccount, savingsAccount],
            automationRules: [{ id: 'rule-1' } as AutomationRule],
            duplicateFrom: monthlyRent,
        });

        fireEvent.click(screen.getByTestId('submit-and-add-another'));
        await waitFor(() => {
            expect(captureEvent).toHaveBeenCalledTimes(1);
        });
        await fillAndSubmit('submit-transaction');
        await waitFor(() => {
            expect(captureEvent).toHaveBeenCalledTimes(2);
        });

        expect(evaluateRulesForNewTransaction).toHaveBeenCalledTimes(1);
        expect(
            vi.mocked(captureEvent).mock.calls.map(([, props]) => props),
        ).toEqual([
            expect.objectContaining({ origin: 'duplicate' }),
            expect.objectContaining({ origin: 'full_dialog' }),
        ]);
    });
    describe('keyboard shortcuts', () => {
        let platform: ReturnType<typeof vi.spyOn> | null = null;

        function onPlatform(name: string) {
            platform = vi
                .spyOn(Navigator.prototype, 'platform', 'get')
                .mockReturnValue(name);
        }

        afterEach(() => {
            platform?.mockRestore();
            platform = null;
        });

        function renderEditDialog(
            transaction: ServerTransaction = manualTransaction,
        ) {
            return render(
                <EditTransactionDialog
                    transaction={transaction}
                    categories={[]}
                    accounts={[checkingAccount]}
                    banks={[]}
                    labels={[]}
                    open
                    onOpenChange={vi.fn()}
                    onSuccess={vi.fn()}
                    mode="edit"
                />,
            );
        }

        function fillCreateForm() {
            fireEvent.change(
                screen.getByPlaceholderText('Transaction description'),
                { target: { value: 'Dinner' } },
            );
            const amountInput = screen.getByPlaceholderText('0.00');
            fireEvent.change(amountInput, { target: { value: '25' } });
            fireEvent.blur(amountInput);
        }

        it('saves with Ctrl+Enter while typing the description', async () => {
            vi.mocked(transactionSyncService.create)
                .mockClear()
                .mockResolvedValue({ id: 'tx-new' } as never);
            renderCreateDialog();
            fillCreateForm();

            fireEvent.keyDown(
                screen.getByPlaceholderText('Transaction description'),
                { key: 'Enter', ctrlKey: true },
            );

            await waitFor(() => {
                expect(transactionSyncService.create).toHaveBeenCalledWith(
                    expect.objectContaining({
                        description: 'Dinner',
                        amount: -2500,
                    }),
                    expect.anything(),
                );
            });
        });

        it('saves with ⌘⏎ on a Mac while typing a note', async () => {
            onPlatform('MacIntel');
            vi.mocked(transactionSyncService.update)
                .mockClear()
                .mockResolvedValue({} as never);
            renderEditDialog({ ...manualTransaction, notes: 'Lunch' });
            const notes = screen.getByPlaceholderText('Add notes...');

            fireEvent.change(notes, { target: { value: 'Lunch with Ana' } });
            fireEvent.keyDown(notes, { key: 'Enter', metaKey: true });

            await waitFor(() => {
                expect(transactionSyncService.update).toHaveBeenCalledWith(
                    'tx-manual',
                    expect.objectContaining({ notes: 'Lunch with Ana' }),
                    expect.anything(),
                );
            });
        });

        it('does not save again while the first save is in flight', async () => {
            let finishSaving: (value: unknown) => void = () => {};
            vi.mocked(transactionSyncService.create)
                .mockClear()
                .mockReturnValue(
                    new Promise((resolve) => {
                        finishSaving = resolve;
                    }) as never,
                );
            renderCreateDialog();
            fillCreateForm();
            const description = screen.getByPlaceholderText(
                'Transaction description',
            );

            fireEvent.keyDown(description, { key: 'Enter', ctrlKey: true });
            await waitFor(() => {
                expect(screen.getByTestId('submit-transaction')).toBeDisabled();
            });
            // "Saving..." drops the chip, since the keys do nothing meanwhile.
            expect(screen.getByTestId('submit-transaction')).toHaveTextContent(
                /^Saving\.\.\.$/,
            );
            fireEvent.keyDown(description, { key: 'Enter', ctrlKey: true });

            expect(transactionSyncService.create).toHaveBeenCalledTimes(1);

            finishSaving({ id: 'tx-new' });
            await waitFor(() => {
                expect(
                    screen.getByTestId('submit-transaction'),
                ).not.toBeDisabled();
            });
        });

        it('shows the save shortcut inside the submit button, the Mac way on a Mac', () => {
            onPlatform('MacIntel');
            renderCreateDialog();

            const submit = screen.getByTestId('submit-transaction');

            expect(submit).toHaveTextContent('Create Transaction⌘⏎');
            expect(submit).toHaveAttribute('aria-keyshortcuts', 'Meta+Enter');
            // The chip is not read out as part of the button's name.
            expect(
                screen.getByRole('button', { name: 'Create Transaction' }),
            ).toBe(submit);
        });

        it('shows it with Ctrl on Windows and Linux', () => {
            onPlatform('Win32');
            renderEditDialog();

            const submit = screen.getByTestId('submit-transaction');

            expect(submit).toHaveTextContent('Save ChangesCtrl ⏎');
            expect(submit).toHaveAttribute(
                'aria-keyshortcuts',
                'Control+Enter',
            );
        });

        it('focuses the note with N, without typing the n', () => {
            renderEditDialog();
            const note = screen.getByLabelText(/Note/);

            expect(note).toHaveAttribute('aria-keyshortcuts', 'N');

            const notPrevented = fireEvent.keyDown(document.body, {
                key: 'n',
            });

            expect(notPrevented).toBe(false);
            expect(note).toHaveFocus();
            expect(note).toHaveValue('');
        });

        it('focuses notes already open with N, the caret after the text', () => {
            renderEditDialog({ ...manualTransaction, notes: 'Flat' });
            const notes = screen.getByPlaceholderText(
                'Add notes...',
            ) as HTMLTextAreaElement;
            // Clicked at the start earlier, then left for another field.
            notes.setSelectionRange(0, 0);

            fireEvent.keyDown(document.body, { key: 'n' });

            expect(notes).toHaveFocus();
            expect(notes.selectionStart).toBe('Flat'.length);
        });

        it('leaves an n typed into a field alone', () => {
            renderEditDialog();
            const description = screen.getByPlaceholderText(
                'Transaction description',
            );
            description.focus();

            const notPrevented = fireEvent.keyDown(description, { key: 'n' });

            expect(notPrevented).toBe(true);
            expect(description).toHaveFocus();
        });

        it('has no N while the collapsed create form hides the notes', () => {
            renderCreateDialog();

            expect(fireEvent.keyDown(document.body, { key: 'n' })).toBe(true);

            fireEvent.click(screen.getByTestId('toggle-more-options'));
            fireEvent.keyDown(document.body, { key: 'n' });
            expect(screen.getByPlaceholderText('Add notes...')).toHaveFocus();
        });

        it('shows the note always, with no Add note step', () => {
            renderEditDialog();

            expect(screen.getByPlaceholderText('Add notes...')).toBeVisible();
            expect(
                screen.queryByRole('button', { name: /Add note/ }),
            ).not.toBeInTheDocument();
        });
    });
});
