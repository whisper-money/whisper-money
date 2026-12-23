import { describe, expect, it } from 'vitest';

import {
    accountSharePercentage,
    effectiveSharePercentage,
    formatSharePercentage,
    isSharedTransaction,
    parseSharePercentage,
    percentageForAmount,
    shareOfAmount,
    withSharePercentage,
} from '@/lib/transaction-share';
import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';

function transaction(
    overrides: Partial<ServerTransaction> = {},
): ServerTransaction {
    return {
        id: 'txn-1',
        account_id: 'account-1',
        amount: -8400,
        currency_code: 'EUR',
        ...overrides,
    } as ServerTransaction;
}

const sharedAccount = { ownership_percentage: 50 } as Account;

describe('effectiveSharePercentage', () => {
    it('takes the override first, even over the account', () => {
        expect(
            effectiveSharePercentage(
                transaction({
                    ownership_percentage: 25,
                    account: sharedAccount,
                }),
            ),
        ).toBe(25);
    });

    it('falls back to what the server resolved, then the account, then 100', () => {
        expect(
            effectiveSharePercentage(
                transaction({ effective_ownership_percentage: 40 }),
            ),
        ).toBe(40);
        expect(
            effectiveSharePercentage(transaction({ account: sharedAccount })),
        ).toBe(50);
        expect(effectiveSharePercentage(transaction())).toBe(100);
    });

    it('reads the account list when the row carries no account', () => {
        expect(
            effectiveSharePercentage(transaction(), [
                { id: 'account-1', ownership_percentage: 60 } as Account,
            ]),
        ).toBe(60);
    });
});

describe('accountSharePercentage', () => {
    it('reads the row account, else the account list, else 100', () => {
        expect(
            accountSharePercentage(transaction({ account: sharedAccount })),
        ).toBe(50);
        expect(
            accountSharePercentage(transaction(), [
                { id: 'account-1', ownership_percentage: 70 } as Account,
            ]),
        ).toBe(70);
        expect(accountSharePercentage(transaction())).toBe(100);
    });
});

describe('isSharedTransaction', () => {
    it('is shared below 100 % or with any override, 100 % included', () => {
        expect(isSharedTransaction(transaction())).toBe(false);
        expect(
            isSharedTransaction(transaction({ account: sharedAccount })),
        ).toBe(true);
        expect(
            isSharedTransaction(
                transaction({
                    ownership_percentage: 100,
                    account: sharedAccount,
                }),
            ),
        ).toBe(true);
        expect(
            isSharedTransaction(transaction({ ownership_percentage: null })),
        ).toBe(false);
    });
});

describe('share maths', () => {
    it('takes a share of an amount, keeping its sign', () => {
        expect(shareOfAmount(-8400, 50)).toBe(-4200);
        expect(shareOfAmount(1799, 33)).toBe(594);
        expect(shareOfAmount(-8400, 0)).toBe(-0);
    });

    it('rounds a half cent away from zero, as the server does', () => {
        expect(shareOfAmount(-2537, 50)).toBe(-1269);
        expect(shareOfAmount(2537, 50)).toBe(1269);
        expect(shareOfAmount(-8400, 35.71)).toBe(-3000);
    });

    it('turns an amount back into a share: 30 of 84 is 35.71 %', () => {
        expect(percentageForAmount(3000, -8400)).toBe(35.71);
        expect(percentageForAmount(9000, 8400)).toBe(100);
        expect(percentageForAmount(0, 8400)).toBe(0);
        expect(percentageForAmount(10, 0)).toBe(100);
    });

    it('reads a typed share with either decimal separator', () => {
        expect(parseSharePercentage('35,71')).toBe(35.71);
        expect(parseSharePercentage('50')).toBe(50);
        expect(parseSharePercentage('12.345')).toBe(12.35);
        expect(parseSharePercentage('')).toBeNull();
        expect(parseSharePercentage('101')).toBeNull();
        expect(parseSharePercentage('-5')).toBeNull();
        expect(parseSharePercentage('abc')).toBeNull();
    });

    it('writes a share with only the decimals it has', () => {
        expect(formatSharePercentage(50, 'en-US')).toBe('50%');
        expect(formatSharePercentage(35.71, 'es-ES')).toBe('35,71 %');
    });
});

describe('withSharePercentage', () => {
    it('sets the override and the share that now applies', () => {
        expect(withSharePercentage(transaction(), 25, 50)).toMatchObject({
            ownership_percentage: 25,
            effective_ownership_percentage: 25,
        });
    });

    it('hands the row back to its account on null', () => {
        expect(
            withSharePercentage(
                transaction({
                    ownership_percentage: 25,
                    effective_ownership_percentage: 25,
                }),
                null,
                50,
            ),
        ).toMatchObject({
            ownership_percentage: null,
            effective_ownership_percentage: 50,
        });
    });
});
