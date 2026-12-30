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
import { type ServerTransaction } from '@/types/transaction';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { SplitTransactionDialog } from './split-transaction-dialog';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { split: vi.fn() },
}));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
// Plain fields for the pickers: what they hand back is what counts here.
vi.mock('@/components/transactions/category-select', () => ({
    CategorySelect: ({
        value,
        onValueChange,
    }: {
        value: string;
        onValueChange: (value: string) => void;
    }) => (
        <input
            aria-label="Category"
            value={value}
            onChange={(event) => onValueChange(event.target.value)}
        />
    ),
}));
vi.mock('@/components/shared/label-combobox', () => ({
    LabelCombobox: ({
        value,
        onValueChange,
    }: {
        value: string[];
        onValueChange: (value: string[]) => void;
    }) => (
        <input
            aria-label="Labels"
            value={value.join(' ')}
            onChange={(event) =>
                onValueChange(event.target.value.split(' ').filter(Boolean))
            }
        />
    ),
}));

const transaction = {
    id: 'tx-1',
    account_id: 'account-1',
    category_id: null,
    description: 'Groceries',
    transaction_date: '2026-05-27',
    amount: -1200,
    currency_code: 'EUR',
    label_ids: ['home', 'food'],
} as ServerTransaction;

const onClose = vi.fn();
const onSuccess = vi.fn();

function Harness() {
    const [open, setOpen] = useState(true);

    return (
        <SplitTransactionDialog
            transaction={open ? transaction : null}
            categories={[]}
            labels={[]}
            open={open}
            onOpenChange={(next) => {
                onClose();
                setOpen(next);
            }}
            onSuccess={onSuccess}
        />
    );
}

const amount = (index: number) =>
    document.querySelector<HTMLInputElement>(`#split-amount-${index}`)!;
const category = () => screen.getAllByLabelText('Category')[0];
const labels = () => screen.getAllByLabelText('Labels')[0];

function shareOut() {
    type(amount(0), '7');
    type(amount(1), '5');
}

describe('leaving the split dialog', () => {
    const pageListener = listenAsThePage();

    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(transactionSyncService.split).mockResolvedValue([]);
    });

    describe.each<WayOut>([
        ...DIALOG_WAYS_OUT,
        ['Cancel', () => clickButton('Cancel')],
    ])('with %s', (_name, wayOut) => {
        it('closes at once when nothing changed', async () => {
            render(<Harness />);
            await wayOut();

            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
        });

        it('asks before losing a change, and discards it when told to', async () => {
            render(<Harness />);
            type(amount(0), '7');
            await wayOut();

            expect(warning()).toHaveTextContent('Discard changes?');
            expect(onClose).not.toHaveBeenCalled();

            clickButton('Discard');

            expect(warning()).toBeNull();
            expect(onClose).toHaveBeenCalledOnce();
            expect(screen.queryByRole('dialog')).toBeNull();
        });
    });

    it.each([
        [
            'a category',
            () => type(category(), 'cat-1'),
            () => type(category(), 'null'),
        ],
        ['an amount', () => type(amount(0), '7'), () => type(amount(0), '')],
        [
            // Picked again, a label goes to the end.
            'the labels',
            () => type(labels(), 'food'),
            () => type(labels(), 'food home'),
        ],
        [
            'the number of parts',
            () => clickButton('Add split'),
            () =>
                fireEvent.click(
                    screen.getAllByRole('button', { name: 'Remove split' })[0],
                ),
        ],
    ])('counts %s, but not once put back', (_name, change, putBack) => {
        render(<Harness />);
        change();
        pressEscape();
        expect(warning()).not.toBeNull();
        pressEscape();
        expect(warning()).toBeNull();

        putBack();
        pressEscape();
        expect(warning()).toBeNull();
        expect(onClose).toHaveBeenCalledOnce();
    });

    it('keeps the parts and the focus with back on the warning, as often as it takes', async () => {
        render(<Harness />);
        amount(0).focus();
        type(amount(0), '7');

        for (let round = 0; round < 2; round++) {
            await goBack();
            expect(warning()).not.toBeNull();
            await goBack();
            expect(warning()).toBeNull();
        }

        await waitFor(() => expect(amount(0)).toHaveFocus());
        expect(amount(0)).toHaveValue('7.00');
        expect(onClose).not.toHaveBeenCalled();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('does not ask after saving', async () => {
        render(<Harness />);
        shareOut();
        fireEvent.click(screen.getByTestId('submit-split'));

        await waitFor(() => expect(onSuccess).toHaveBeenCalledOnce());
        expect(onClose).toHaveBeenCalledOnce();
        expect(warning()).toBeNull();
    });

    it('stays open while saving, and asks again once the save failed', async () => {
        let failSave: () => void = () => {};
        vi.mocked(transactionSyncService.split).mockReturnValue(
            new Promise((_resolve, reject) => {
                failSave = () => reject(new Error('offline'));
            }),
        );
        vi.spyOn(console, 'error').mockImplementation(() => {});
        render(<Harness />);
        shareOut();
        fireEvent.click(screen.getByTestId('submit-split'));
        pressEscape();

        expect(warning()).toBeNull();
        expect(onClose).not.toHaveBeenCalled();

        failSave();
        await waitFor(() => expect(amount(0)).toBeEnabled());
        expect(amount(0)).toHaveValue('7.00');
        pressEscape();
        expect(warning()).not.toBeNull();
    });
});
