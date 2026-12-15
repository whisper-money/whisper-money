import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';
import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { TransactionAmount } from './transaction-share-amount';

vi.mock('@/hooks/use-locale', () => ({
    useLocale: () => 'en-US',
}));

function transaction(
    overrides: Partial<ServerTransaction> = {},
): ServerTransaction {
    return {
        id: 'txn-1',
        account_id: 'account-1',
        amount: -6240,
        currency_code: 'EUR',
        ...overrides,
    } as ServerTransaction;
}

const sharedAccount = { ownership_percentage: 50 } as Account;

function renderAmount(row: ServerTransaction, showShare = true) {
    return render(
        <PrivacyModeProvider>
            <TransactionAmount transaction={row} showShare={showShare} />
        </PrivacyModeProvider>,
    );
}

describe('TransactionAmount', () => {
    it('shows the full amount and no chip for a row that is all yours', () => {
        renderAmount(transaction());

        expect(screen.queryByTestId('transaction-share-chip')).toBeNull();
        expect(screen.getByText('-€62.40')).toBeTruthy();
    });

    it("shows your part, a dashed chip and the total for the account's share", () => {
        renderAmount(transaction({ account: sharedAccount }));

        const chip = screen.getByTestId('transaction-share-chip');
        expect(chip.dataset.shareSource).toBe('account');
        expect(chip.className).toContain('border-dashed');
        expect(chip.textContent).toBe('50%');
        expect(chip.getAttribute('aria-label')).toBe(
            "Your share, from the account's: 50%",
        );
        expect(screen.getByText('-€31.20')).toBeTruthy();
        expect(screen.getByText('of €62.40')).toBeTruthy();
    });

    it('fills the chip for a share set on the transaction, even 100 %', () => {
        renderAmount(
            transaction({ ownership_percentage: 100, account: sharedAccount }),
        );

        const chip = screen.getByTestId('transaction-share-chip');
        expect(chip.dataset.shareSource).toBe('transaction');
        expect(chip.className).not.toContain('border-dashed');
        expect(chip.textContent).toBe('100%');
        expect(screen.getByText('-€62.40')).toBeTruthy();
        expect(screen.getByText('of €62.40')).toBeTruthy();
    });

    it('keeps income highlighted as the full amount is', () => {
        renderAmount(transaction({ amount: 4000, ownership_percentage: 25 }));

        expect(
            screen.getByText('€10.00').closest('.text-success'),
        ).not.toBeNull();
    });

    it('is unchanged with the flag off', () => {
        renderAmount(
            transaction({ ownership_percentage: 25, account: sharedAccount }),
            false,
        );

        expect(screen.queryByTestId('transaction-share-chip')).toBeNull();
        expect(screen.getByText('-€62.40')).toBeTruthy();
        expect(screen.queryByText(/^of /)).toBeNull();
    });
});
