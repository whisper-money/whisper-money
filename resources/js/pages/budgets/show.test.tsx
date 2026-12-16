import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';
import { describe, expect, it, vi } from 'vitest';
import { rowsShowMoreThanTheTotalsCount } from './show';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    router: {},
    usePage: () => ({ url: '/budgets/1', props: {} }),
}));

function transaction(
    ownershipPercentage: number | null,
    accountOwnershipPercentage: number,
): ServerTransaction {
    return {
        id: 'transaction-1',
        account_id: 'account-1',
        amount: -10000,
        ownership_percentage: ownershipPercentage,
        account: {
            id: 'account-1',
            ownership_percentage: accountOwnershipPercentage,
        } as Account,
    } as ServerTransaction;
}

describe('rowsShowMoreThanTheTotalsCount', () => {
    it('is true for a transaction with its own share on an account that is all yours', () => {
        expect(
            rowsShowMoreThanTheTotalsCount([transaction(25, 100)], false),
        ).toBe(true);
    });

    it('is false for a transaction set to all yours on a shared account', () => {
        expect(
            rowsShowMoreThanTheTotalsCount([transaction(100, 50)], false),
        ).toBe(false);
    });

    it('falls back to the account share when the transaction has none', () => {
        expect(
            rowsShowMoreThanTheTotalsCount([transaction(null, 50)], false),
        ).toBe(true);
        expect(
            rowsShowMoreThanTheTotalsCount([transaction(null, 100)], false),
        ).toBe(false);
    });

    it('is false when the rows already show the share themselves', () => {
        expect(
            rowsShowMoreThanTheTotalsCount([transaction(25, 100)], true),
        ).toBe(false);
    });
});
