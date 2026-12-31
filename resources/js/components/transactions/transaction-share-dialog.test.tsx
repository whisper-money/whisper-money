import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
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
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { TransactionShareDialog } from './transaction-share-dialog';

vi.mock('@/hooks/use-locale', () => ({
    useLocale: () => 'en-US',
}));

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { update: vi.fn() },
}));

vi.mock('sonner', () => ({
    toast: { error: vi.fn(), success: vi.fn() },
}));

const account = {
    id: 'account-1',
    name: 'BBVA Personal',
    ownership_percentage: 100,
} as Account;

function transaction(
    overrides: Partial<ServerTransaction> = {},
): ServerTransaction {
    return {
        id: 'txn-1',
        account_id: 'account-1',
        account,
        description: 'La Tagliatella',
        transaction_date: '2026-12-12',
        amount: -8400,
        currency_code: 'EUR',
        ...overrides,
    } as ServerTransaction;
}

function renderDialog(row: ServerTransaction = transaction()) {
    const onSaved = vi.fn();
    const onOpenChange = vi.fn();

    function Harness() {
        const [open, setOpen] = useState(true);

        return (
            <PrivacyModeProvider>
                <TransactionShareDialog
                    transaction={open ? row : null}
                    accounts={[account]}
                    onOpenChange={(next) => {
                        onOpenChange(next);
                        setOpen(next);
                    }}
                    onSaved={onSaved}
                />
            </PrivacyModeProvider>
        );
    }

    render(<Harness />);

    return { onSaved, onOpenChange };
}

const percentageField = () =>
    screen.getByLabelText('Percentage') as HTMLInputElement;
const amountField = () =>
    screen.getByLabelText('Or the amount') as HTMLInputElement;
const mine = () => screen.getByTestId('transaction-share-mine').textContent;
const rest = () => screen.getByTestId('transaction-share-rest').textContent;

describe('TransactionShareDialog', () => {
    beforeEach(() => {
        vi.mocked(transactionSyncService.update).mockReset();
        vi.mocked(transactionSyncService.update).mockResolvedValue({} as never);
    });

    it('opens on the share that applies, with the row it is about', () => {
        renderDialog();

        expect(screen.getByText('My share of this transaction')).toBeTruthy();
        expect(screen.getByText('La Tagliatella · Dec 12')).toBeTruthy();
        expect(percentageField().value).toBe('100');
        expect(mine()).toBe('-€84.00');
        expect(screen.getByRole('button', { name: '100%' }).ariaPressed).toBe(
            'true',
        );
    });

    it('moves the percentage, the amount and the preview with a preset', () => {
        renderDialog();

        fireEvent.click(screen.getByRole('button', { name: '50%' }));

        expect(percentageField().value).toBe('50');
        expect(amountField().value).toBe('42.00');
        expect(mine()).toBe('-€42.00');
        expect(rest()).toBe("Doesn't count: €42.00");
        expect(screen.getByRole('button', { name: '50%' }).ariaPressed).toBe(
            'true',
        );
    });

    it('turns a typed amount into a share: 30 of 84 is 35.71 %', () => {
        renderDialog();

        fireEvent.focus(amountField());
        fireEvent.change(amountField(), { target: { value: '30' } });

        expect(percentageField().value).toBe('35.71');
        expect(mine()).toBe('-€30.00');
    });

    it('saves the share on the transaction', async () => {
        const { onSaved, onOpenChange } = renderDialog();

        fireEvent.change(percentageField(), { target: { value: '25' } });
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() => expect(onSaved).toHaveBeenCalled());
        expect(transactionSyncService.update).toHaveBeenCalledWith('txn-1', {
            ownership_percentage: 25,
        });
        expect(onSaved.mock.calls[0][0]).toMatchObject({
            ownership_percentage: 25,
            effective_ownership_percentage: 25,
        });
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it("hands the row back to the account's share with null", async () => {
        const { onSaved } = renderDialog(
            transaction({ ownership_percentage: 25 }),
        );

        expect(percentageField().value).toBe('25');
        fireEvent.click(
            screen.getByRole('button', { name: "Use the account's (100%)" }),
        );

        await waitFor(() => expect(onSaved).toHaveBeenCalled());
        expect(transactionSyncService.update).toHaveBeenCalledWith('txn-1', {
            ownership_percentage: null,
        });
        expect(onSaved.mock.calls[0][0]).toMatchObject({
            ownership_percentage: null,
            effective_ownership_percentage: 100,
        });
    });

    it('will not save a share it cannot read', () => {
        renderDialog();

        fireEvent.change(percentageField(), { target: { value: '120' } });

        expect(
            (screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement)
                .disabled,
        ).toBe(true);
        expect(screen.getByText('Enter a share from 0 to 100.')).toBeTruthy();
    });

    it.each(['abc', '150', ''])(
        'keeps "%s" unreadable after passing through the amount',
        (text) => {
            renderDialog();

            fireEvent.change(percentageField(), { target: { value: text } });
            fireEvent.focus(amountField());
            fireEvent.keyDown(amountField(), { key: 'Enter' });
            fireEvent.blur(amountField());

            expect(percentageField()).toHaveValue(text);
            expect(
                screen.getByText('Enter a share from 0 to 100.'),
            ).toBeTruthy();
            expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
        },
    );

    it.each([
        ['30', '35.71'],
        ['0', '0'],
    ])(
        'takes a typed amount of %s over an unreadable share',
        (amount, percentage) => {
            renderDialog();

            fireEvent.change(percentageField(), { target: { value: 'abc' } });
            fireEvent.focus(amountField());
            fireEvent.change(amountField(), { target: { value: amount } });
            fireEvent.blur(amountField());

            expect(percentageField()).toHaveValue(percentage);
            expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
        },
    );

    it('saves a typed 0 %', async () => {
        renderDialog();

        fireEvent.change(percentageField(), { target: { value: '0' } });
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() =>
            expect(transactionSyncService.update).toHaveBeenCalledWith(
                'txn-1',
                { ownership_percentage: 0 },
            ),
        );
    });

    it('has nothing to hand back while the row already follows its account', () => {
        renderDialog();

        expect(
            (
                screen.getByRole('button', {
                    name: "Use the account's (100%)",
                }) as HTMLButtonElement
            ).disabled,
        ).toBe(true);
    });
});

describe('leaving the share dialog', () => {
    const pageListener = listenAsThePage();

    beforeEach(() => {
        vi.mocked(transactionSyncService.update).mockReset();
        vi.mocked(transactionSyncService.update).mockResolvedValue({} as never);
    });

    describe.each<WayOut>([
        ...DIALOG_WAYS_OUT,
        ['Cancel', () => clickButton('Cancel')],
    ])('with %s', (_name, wayOut) => {
        it('closes at once when nothing changed', async () => {
            const { onOpenChange } = renderDialog();
            await wayOut();

            expect(warning()).toBeNull();
            expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false);
        });

        it('asks before losing a share, and discards it when told to', async () => {
            const { onOpenChange } = renderDialog();
            clickButton('25%');
            await wayOut();

            expect(warning()).toHaveTextContent('Discard changes?');
            expect(onOpenChange).not.toHaveBeenCalled();

            clickButton('Discard');

            expect(warning()).toBeNull();
            expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false);
            expect(screen.queryByRole('dialog')).toBeNull();
        });
    });

    it('keeps the share and the focus with back on the warning', async () => {
        const { onOpenChange } = renderDialog();
        percentageField().focus();
        type(percentageField(), '25');
        await goBack();
        expect(warning()).not.toBeNull();
        await goBack();

        expect(warning()).toBeNull();
        expect(percentageField()).toHaveValue('25');
        await waitFor(() => expect(percentageField()).toHaveFocus());
        expect(onOpenChange).not.toHaveBeenCalled();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('counts text that reads as no share, but not one put back', () => {
        const { onOpenChange } = renderDialog();
        type(percentageField(), '');
        pressEscape();
        expect(warning()).not.toBeNull();
        pressEscape();

        type(percentageField(), '100');
        pressEscape();
        expect(warning()).toBeNull();
        expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false);
    });

    it('does not count passing through the amount without typing', () => {
        const { onOpenChange } = renderDialog(
            transaction({ amount: -1001, ownership_percentage: 50 }),
        );
        fireEvent.focus(amountField());
        fireEvent.blur(amountField());

        expect(percentageField()).toHaveValue('50');
        pressEscape();
        expect(warning()).toBeNull();
        expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false);
    });

    it('stays open while saving, and asks again once the save failed', async () => {
        let failSave: () => void = () => {};
        vi.mocked(transactionSyncService.update).mockReturnValue(
            new Promise((_resolve, reject) => {
                failSave = () => reject(new Error('offline'));
            }),
        );
        vi.spyOn(console, 'error').mockImplementation(() => {});
        const { onOpenChange } = renderDialog();
        clickButton('25%');
        clickButton('Save');
        pressEscape();

        expect(warning()).toBeNull();
        expect(onOpenChange).not.toHaveBeenCalled();

        failSave();
        await waitFor(() => expect(percentageField()).toBeEnabled());
        expect(percentageField()).toHaveValue('25');
        pressEscape();
        expect(warning()).not.toBeNull();
    });

    it('does not ask after saving', async () => {
        const { onOpenChange } = renderDialog();
        clickButton('25%');
        clickButton('Save');

        await waitFor(() =>
            expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false),
        );
        expect(warning()).toBeNull();
    });
});
