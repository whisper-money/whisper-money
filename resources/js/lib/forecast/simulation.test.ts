import { describe, expect, it } from 'vitest';
import {
    SIMULATED_LINE_ID,
    simulationEnd,
    withoutSimulation,
} from './simulation';

describe('the line being simulated', () => {
    it('is left out of the input the sheet compares against', () => {
        const input = withoutSimulation({
            accounts: [{ id: 'checking', openingBalance: 0 }],
            occurrences: [
                {
                    itemId: 'rent',
                    accountId: 'checking',
                    destinationAccountId: null,
                    date: '2026-12-05',
                    occurrenceDate: '2026-12-05',
                    amount: -1000,
                },
                {
                    itemId: SIMULATED_LINE_ID,
                    accountId: 'checking',
                    destinationAccountId: null,
                    date: '2026-12-01',
                    occurrenceDate: '2026-12-01',
                    amount: -5000,
                },
            ],
            estimates: [],
            startDate: '2026-11-26',
            horizonMonths: 2,
        });

        expect(
            input.occurrences.map((occurrence) => occurrence.itemId),
        ).toEqual(['rent']);
    });

    it('says where an account ends and the first month it takes it under its threshold', () => {
        const end = simulationEnd({
            id: 'checking',
            name: 'Checking',
            currencyCode: 'EUR',
            role: 'from',
            threshold: 20000,
            months: [
                {
                    month: '2026-12',
                    before: 50000,
                    after: 30000,
                    beforeMin: 50000,
                    afterMin: 30000,
                },
                {
                    month: '2027-01',
                    before: 50000,
                    after: 10000,
                    beforeMin: 50000,
                    afterMin: 10000,
                },
                {
                    month: '2027-02',
                    before: 50000,
                    after: -10000,
                    beforeMin: 50000,
                    afterMin: -10000,
                },
            ],
        });

        expect(end).toEqual({
            month: '2027-02',
            before: 50000,
            after: -10000,
            change: -60000,
            shortMonth: '2027-01',
            lowest: -10000,
        });
    });
});
