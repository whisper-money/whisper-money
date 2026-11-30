import { type ColumnMapping, type ParsedTransaction } from '@/types/import';
import { describe, expect, it } from 'vitest';
import { detectFileCurrency, newestFileBalance } from './file-currency';

const SUPPORTED = ['EUR', 'USD', 'GBP', 'CAD', 'MXN'];

function mapping(overrides: Partial<ColumnMapping> = {}): ColumnMapping {
    return {
        transaction_date: 'Date',
        description: 'Description',
        amount: 'Amount',
        currency: null,
        balance: null,
        creditor_name: null,
        debtor_name: null,
        ...overrides,
    };
}

describe('detectFileCurrency', () => {
    it('reads the currency column when the file has one', () => {
        const rows = [
            { Amount: '-4.50', Currency: 'usd' },
            { Amount: '2400', Currency: 'USD' },
            { Amount: '10', Currency: 'EUR' },
        ];

        expect(
            detectFileCurrency(
                rows,
                mapping({ currency: 'Currency' }),
                SUPPORTED,
            ),
        ).toBe('USD');
    });

    it('reads a dollar sign on the amounts', () => {
        const rows = [{ Amount: '-$4.50' }, { Amount: '$2,400.00' }];

        expect(detectFileCurrency(rows, mapping(), SUPPORTED)).toBe('USD');
    });

    // A Mexican export writes "$" too: it is not a reason to offer dollars.
    it('reads a bare dollar sign as the account currency when that uses it', () => {
        const rows = [{ Amount: '-$450.00' }];

        expect(detectFileCurrency(rows, mapping(), SUPPORTED, 'MXN')).toBe(
            'MXN',
        );
        expect(detectFileCurrency(rows, mapping(), SUPPORTED, 'EUR')).toBe(
            'USD',
        );
    });

    it('tells a Canadian dollar from a plain one', () => {
        const rows = [{ Amount: 'C$12.00' }, { Amount: 'CA$3.10' }];

        expect(detectFileCurrency(rows, mapping(), SUPPORTED)).toBe('CAD');
    });

    it('reads a code written next to the balance', () => {
        const rows = [{ Amount: '-12.00', Balance: '1,204.50 GBP' }];

        expect(
            detectFileCurrency(
                rows,
                mapping({ balance: 'Balance' }),
                SUPPORTED,
            ),
        ).toBe('GBP');
    });

    it('falls back to the sign in the amount header', () => {
        const rows = [{ 'IMPORTE (€)': -7.99 }];

        expect(
            detectFileCurrency(
                rows,
                mapping({ amount: 'IMPORTE (€)' }),
                SUPPORTED,
            ),
        ).toBe('EUR');
    });

    it('says nothing when the file never names a currency', () => {
        const rows = [{ Amount: '-4.50' }, { Amount: 2400 }];

        expect(detectFileCurrency(rows, mapping(), SUPPORTED)).toBeNull();
    });

    it('ignores a currency the app does not support', () => {
        const rows = [{ Amount: '₹120' }, { Amount: '-50 INR' }];

        expect(detectFileCurrency(rows, mapping(), SUPPORTED)).toBeNull();
    });
});

describe('newestFileBalance', () => {
    function row(date: string, balance: number | null): ParsedTransaction {
        return {
            transaction_date: date,
            description: 'x',
            amount: -100,
            balance,
        } as ParsedTransaction;
    }

    it('takes the balance on the newest day, whatever order the rows are in', () => {
        expect(
            newestFileBalance([
                row('2026-10-02', 150_000),
                row('2026-11-27', 98_000),
                row('2026-11-03', 120_000),
            ]),
        ).toEqual({ date: '2026-11-27', balance: 98_000 });
    });

    it('keeps the first row of a day, which is its end-of-day balance', () => {
        expect(
            newestFileBalance([
                row('2026-11-27', 98_000),
                row('2026-11-27', 99_000),
            ]),
        ).toEqual({ date: '2026-11-27', balance: 98_000 });
    });

    it('is null when no row carries a balance', () => {
        expect(newestFileBalance([row('2026-11-27', null)])).toBeNull();
    });
});
