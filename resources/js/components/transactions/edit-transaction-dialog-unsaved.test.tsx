import { listenAsThePage } from '@/hooks/back-closes-test-page';
import {
    clickButton,
    DIALOG_WAYS_OUT,
    goBack,
    pressEscape,
    type,
    warning,
    type WayOut,
} from '@/hooks/ways-out-test-helpers';
import { transactionSyncService } from '@/services/transaction-sync';
import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
} from '@testing-library/react';
import { useState, type ComponentProps } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { EditTransactionDialog } from './edit-transaction-dialog';

// The real Dialog and AlertDialog: how they close is what is tested here.

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));
vi.mock('@/components/shared/label-combobox', () => ({
    LabelCombobox: () => <div />,
}));
vi.mock('@/components/transactions/category-select', () => ({
    CategorySelect: () => <div />,
}));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/lib/posthog', () => ({ captureEvent: vi.fn() }));
vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: {
        create: vi.fn(),
        update: vi.fn(),
        getById: vi.fn(),
    },
}));
vi.mock('@inertiajs/react', () => ({
    router: { on: vi.fn(() => vi.fn()) },
    usePage: () => ({
        props: {
            auth: { user: { currency_code: 'EUR' } },
            currencies: {
                accounts: [{ code: 'EUR', name: 'Euro' }],
                decimals: { EUR: 2 },
            },
        },
    }),
}));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

const account = {
    id: 'account-1',
    name: 'Checking',
    bank: null,
    type: 'checking',
    currency_code: 'EUR',
    banking_connection_id: null,
    ownership_percentage: 50,
} as unknown as Account;

const transaction: ServerTransaction = {
    id: 'tx-1',
    user_id: 'user-1',
    account_id: 'account-1',
    category_id: null,
    description: 'Groceries',
    transaction_date: '2026-05-27',
    amount: -1200,
    currency_code: 'EUR',
    notes: null,
    source: 'manually_created',
    created_at: '2026-05-27T00:00:00Z',
    updated_at: '2026-05-27T00:00:00Z',
    label_ids: [],
};

const onClose = vi.fn();
const onSplit = vi.fn();
const onDelete = vi.fn();

const accounts = [account];
const none: never[] = [];
const rowActions = {
    onEdit: vi.fn(),
    onDuplicate: vi.fn(),
    onReEvaluateRules: vi.fn(),
    onAutomate: vi.fn(),
    onDelete,
    onSplit: vi.fn(),
    onUnsplit: vi.fn(),
    onShare: vi.fn(),
    onAddToRecurringCharge: vi.fn(),
};

function Harness(props: Partial<ComponentProps<typeof EditTransactionDialog>>) {
    const [open, setOpen] = useState(true);

    return (
        <EditTransactionDialog
            transaction={transaction}
            categories={none}
            accounts={accounts}
            banks={none}
            labels={none}
            open={open}
            onOpenChange={(next) => {
                onClose();
                setOpen(next);
            }}
            onSuccess={vi.fn()}
            onSplit={onSplit}
            rowActions={rowActions}
            mode="edit"
            {...props}
        />
    );
}

const createProps = { mode: 'create', transaction: null } as const;

const description = () => screen.getByLabelText('Description');

const WAYS_OUT: [...WayOut, expectNext?: () => void][] = [
    ...DIALOG_WAYS_OUT,
    [
        'Split',
        () => void fireEvent.click(screen.getByTestId('split-transaction')),
        () => expect(onSplit).toHaveBeenCalledWith(transaction),
    ],
    [
        'a More actions item',
        async () => {
            fireEvent.pointerDown(
                screen.getByRole('button', { name: 'More actions' }),
                { button: 0, ctrlKey: false },
            );
            fireEvent.click(
                await screen.findByRole('menuitem', { name: 'Delete' }),
            );
        },
        () => expect(onDelete).toHaveBeenCalledWith(transaction),
    ],
];

describe('leaving the transaction dialog', () => {
    const pageListener = listenAsThePage();

    beforeEach(() => {
        vi.clearAllMocks();
        globalThis.ResizeObserver = class {
            observe() {}
            unobserve() {}
            disconnect() {}
        };
        vi.mocked(transactionSyncService.create).mockResolvedValue({
            id: 'tx-new',
        } as never);
        vi.mocked(transactionSyncService.update).mockResolvedValue({} as never);
    });

    describe.each(WAYS_OUT)('with %s', (_name, wayOut, expectNext) => {
        it('closes at once when nothing changed', async () => {
            render(<Harness />);

            await wayOut();

            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
            expectNext?.();
        });

        it('asks before losing a change, and discards it when told to', async () => {
            render(<Harness />);
            type(description(), 'Rent');

            await wayOut();

            expect(warning()).toHaveTextContent('Discard changes?');
            expect(onClose).not.toHaveBeenCalled();
            expect(onSplit).not.toHaveBeenCalled();
            expect(onDelete).not.toHaveBeenCalled();

            fireEvent.click(screen.getByRole('button', { name: 'Discard' }));

            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
            expectNext?.();
        });
    });

    it('adds to a recurring charge over the form, which keeps what was typed', async () => {
        render(<Harness />);
        type(description(), 'Rent');
        fireEvent.pointerDown(
            screen.getByRole('button', { name: 'More actions' }),
            { button: 0, ctrlKey: false },
        );
        fireEvent.click(
            await screen.findByRole('menuitem', {
                name: 'Add to a recurring charge',
            }),
        );

        expect(rowActions.onAddToRecurringCharge).toHaveBeenCalledWith(
            transaction,
        );
        expect(warning()).toBeNull();
        expect(onClose).not.toHaveBeenCalled();
        expect(description()).toHaveValue('Rent');
    });

    it('keeps everything typed, and the focus, on Keep editing', async () => {
        render(<Harness />);
        act(() => description().focus());
        type(description(), 'Rent');
        type(screen.getByLabelText('Note'), 'June');
        pressEscape();

        const keep = screen.getByRole('button', { name: 'Keep editing' });
        await waitFor(() => expect(keep).toHaveFocus());
        fireEvent.click(keep);

        expect(warning()).toBeNull();
        expect(onClose).not.toHaveBeenCalled();
        expect(description()).toHaveValue('Rent');
        expect(screen.getByLabelText('Note')).toHaveValue('June');
        await waitFor(() => expect(description()).toHaveFocus());
    });

    it('goes back to the form with Esc on the warning', () => {
        render(<Harness />);
        type(description(), 'Rent');
        pressEscape();
        pressEscape();

        expect(warning()).toBeNull();
        expect(onClose).not.toHaveBeenCalled();
        expect(description()).toHaveValue('Rent');
    });

    it('goes back to the form with back on the warning, as often as it takes', async () => {
        render(<Harness />);
        type(description(), 'Rent');

        for (let round = 0; round < 2; round++) {
            await goBack();
            expect(warning()).not.toBeNull();
            await goBack();
            expect(warning()).toBeNull();
        }

        expect(description()).toHaveValue('Rent');
        expect(onClose).not.toHaveBeenCalled();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('does not count a value put back as it was', () => {
        render(<Harness />);
        type(description(), 'Rent');
        type(description(), 'Groceries');
        pressEscape();

        expect(warning()).toBeNull();
        expect(onClose).toHaveBeenCalledOnce();
    });

    it('counts an amount still being typed', () => {
        render(<Harness />);
        act(() => screen.getByLabelText('Amount').focus());
        type(screen.getByLabelText('Amount'), '15');
        pressEscape();

        expect(warning()).not.toBeNull();
    });

    it('does not ask after saving', async () => {
        render(<Harness />);
        type(description(), 'Rent');
        fireEvent.click(screen.getByTestId('submit-transaction'));

        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
        expect(warning()).toBeNull();
    });

    it('stays open while a save is on its way', async () => {
        let finishSave: (result: never) => void = () => {};
        vi.mocked(transactionSyncService.update).mockReturnValue(
            new Promise((resolve) => {
                finishSave = resolve as typeof finishSave;
            }),
        );
        render(<Harness />);
        type(description(), 'Rent');
        fireEvent.click(screen.getByTestId('submit-transaction'));
        pressEscape();

        expect(warning()).toBeNull();
        expect(onClose).not.toHaveBeenCalled();

        await act(async () => finishSave({} as never));
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    });

    describe('creating', () => {
        it.each([
            ['an untouched form', createProps],
            [
                'an untouched duplicate',
                { ...createProps, duplicateFrom: transaction },
            ],
        ])('closes %s at once', (_name, props) => {
            render(<Harness {...props} />);
            pressEscape();

            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
        });

        it('asks once something was typed', () => {
            render(<Harness {...createProps} />);
            type(description(), 'Rent');
            pressEscape();

            expect(warning()).not.toBeNull();
        });

        it('starts over after Save and add another', async () => {
            render(<Harness {...createProps} />);
            type(description(), 'Rent');
            type(screen.getByLabelText('Amount'), '15');
            fireEvent.click(screen.getByTestId('submit-and-add-another'));
            await waitFor(() => expect(description()).toHaveValue(''));
            await waitFor(() => expect(description()).toBeEnabled());

            type(description(), 'Next');
            pressEscape();
            expect(warning()).not.toBeNull();
            pressEscape();

            type(description(), '');
            pressEscape();
            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
        });
    });

    describe('with my share', () => {
        /** A view that closed takes its history entry out a moment later. */
        const historySettled = () =>
            act(() => new Promise((resolve) => setTimeout(resolve, 50)));

        function openShare() {
            fireEvent.click(screen.getByTestId('transaction-share-row'));
        }

        function pickShare() {
            openShare();
            clickButton('25%');
        }

        it('asks before losing an applied share', () => {
            render(<Harness />);
            pickShare();
            fireEvent.click(screen.getByTestId('transaction-share-apply'));
            pressEscape();

            expect(warning()).not.toBeNull();
        });

        it('asks when the X would lose a share picked but not applied, and back returns to it', async () => {
            render(<Harness />);
            pickShare();
            fireEvent.click(screen.getByText('Close'));
            expect(warning()).not.toBeNull();

            await goBack();

            expect(warning()).toBeNull();
            expect(screen.getByRole('button', { name: '25%' })).toHaveAttribute(
                'aria-pressed',
                'true',
            );
        });

        it('asks when closing would lose a share that reads as nothing', () => {
            render(<Harness />);
            openShare();
            type(screen.getByLabelText('Percentage'), '120');
            fireEvent.click(screen.getByText('Close'));

            expect(warning()).not.toBeNull();
        });

        describe.each<WayOut>([
            ['Esc', pressEscape],
            ['Back', () => clickButton('Back')],
            ["the browser's back", goBack],
        ])('returning to the form with %s', (_name, wayBack) => {
            const onForm = () => screen.queryByTestId('submit-transaction');

            it('does it at once with nothing picked', async () => {
                render(<Harness />);
                type(description(), 'Rent');
                openShare();
                await wayBack();

                expect(warning()).toBeNull();
                expect(onForm()).toBeVisible();
                expect(description()).toHaveValue('Rent');
                expect(onClose).not.toHaveBeenCalled();
            });

            it('asks over a share picked, and drops only that one', async () => {
                render(<Harness />);
                type(description(), 'Rent');
                pickShare();
                fireEvent.click(screen.getByTestId('transaction-share-apply'));
                await historySettled();
                openShare();
                clickButton('33%');
                await wayBack();

                expect(warning()).not.toBeNull();
                expect(onForm()).toBeNull();

                clickButton('Discard');

                expect(warning()).toBeNull();
                expect(onForm()).toBeVisible();
                expect(description()).toHaveValue('Rent');
                expect(
                    screen.getByTestId('transaction-share-row'),
                ).toHaveTextContent('25%');
                expect(onClose).not.toHaveBeenCalled();
                await waitFor(() =>
                    expect(screen.getByRole('dialog')).toHaveFocus(),
                );

                // The dialog's own entry is still there for the next back.
                await historySettled();
                await goBack();
                expect(warning()).not.toBeNull();
                expect(pageListener).not.toHaveBeenCalled();
            });

            it('asks over a share that reads as nothing', async () => {
                render(<Harness />);
                openShare();
                type(screen.getByLabelText('Percentage'), '');
                await wayBack();

                expect(warning()).not.toBeNull();
            });
        });

        it('keeps the share picked with back on the warning, as often as it takes', async () => {
            render(<Harness />);
            pickShare();

            for (let round = 0; round < 2; round++) {
                await goBack();
                expect(warning()).not.toBeNull();
                await goBack();
                expect(warning()).toBeNull();
            }

            expect(screen.getByRole('button', { name: '25%' })).toHaveAttribute(
                'aria-pressed',
                'true',
            );
            expect(pageListener).not.toHaveBeenCalled();
        });

        it("does not ask on Apply or Use the account's", () => {
            render(<Harness />);
            pickShare();
            fireEvent.click(screen.getByTestId('transaction-share-apply'));
            expect(warning()).toBeNull();

            openShare();
            clickButton('33%');
            clickButton("Use the account's (50%)");
            expect(warning()).toBeNull();
            expect(
                screen.getByTestId('transaction-share-row'),
            ).toHaveTextContent('50%');
        });
    });
});
