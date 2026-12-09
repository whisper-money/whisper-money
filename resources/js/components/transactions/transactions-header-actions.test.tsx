import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { TransactionsHeaderActions } from './transactions-header-actions';

vi.mock('@/components/transactions/transaction-actions-menu', () => ({
    CategorizeButton: () => <button type="button">Categorize</button>,
    CategorizeMenuItem: () => null,
    useReEvaluateRules: () => ({ reEvaluate: vi.fn(), isReEvaluating: false }),
}));

vi.mock('@/components/transactions/transaction-export-button', () => ({
    useTransactionExport: () => ({
        start: vi.fn(),
        disabled: false,
        dialog: null,
    }),
}));

vi.mock('@/components/transactions/add-transaction-button', () => ({
    AddTransactionButton: () => <button type="button">Add</button>,
}));

function renderActions(
    recurring?: Parameters<typeof TransactionsHeaderActions>[0]['recurring'],
) {
    render(
        <TransactionsHeaderActions
            transactions={[]}
            hasTransactionalAccounts
            onReEvaluateComplete={vi.fn()}
            exportOptions={{} as never}
            recurring={recurring}
        />,
    );
}

describe('TransactionsHeaderActions', () => {
    it('has no Recurring button when not given one', () => {
        renderActions();

        expect(screen.queryByTestId('recurring-charges-button')).toBe(null);
        expect(screen.getByRole('button', { name: 'Categorize' })).toBeTruthy();
    });

    it('opens the recurring charges from their button, first of all', () => {
        const onOpen = vi.fn();

        renderActions({ unreviewedCount: 3, onOpen });

        const actions = screen.getByTestId('transactions-header-actions');
        const button = screen.getByTestId('recurring-charges-button');

        expect(actions.firstElementChild).toBe(button);

        fireEvent.click(button);
        expect(onOpen).toHaveBeenCalledOnce();
    });
});
