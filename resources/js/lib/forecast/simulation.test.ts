import { type ForecastLine, type ForecastPlan } from '@/types/forecast';
import { describe, expect, it } from 'vitest';
import {
    planLine,
    SIMULATED_LINE_ID,
    simulationEnd,
    withoutChange,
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

describe('a simulated change', () => {
    const rent = {
        id: 'rent',
        accountId: 'checking',
        destinationAccountId: null,
        frequency: 'monthly' as const,
        anchorDate: '2026-12-05',
        endsOn: null,
        versions: [{ effectiveFrom: '2026-12-05', amount: -1000 }],
        overrides: [],
    };

    it('is undone in the input the line sheet compares against', () => {
        const occurrence = (itemId: string, amount: number) => ({
            itemId,
            accountId: 'checking',
            destinationAccountId: null,
            date: '2026-12-05',
            occurrenceDate: '2026-12-05',
            amount,
        });
        const input = withoutChange(
            {
                accounts: [{ id: 'checking', openingBalance: 0 }],
                occurrences: [
                    occurrence('rent', -2000),
                    occurrence(SIMULATED_LINE_ID, -2000),
                ],
                estimates: [],
                startDate: '2026-11-26',
                horizonMonths: 2,
            },
            {
                itemId: 'rent',
                name: 'Rent',
                accountId: 'checking',
                before: 1000,
                definition: rent,
                fields: {
                    scope: 'from_here',
                    occurrence_date: '2026-12-05',
                    amount: 2000,
                },
            },
        );

        expect(
            input.occurrences.map(({ itemId, amount }) => [itemId, amount]),
        ).toEqual([['rent', -1000]]);
    });

    it('finds the row of the line it changes in any section of the plan', () => {
        const row = { id: 'rent' } as ForecastLine;
        const transfer = { id: 'fund' } as ForecastLine;
        const plan = {
            income: [],
            expenses: [{ items: [row] }],
            transfers: [transfer],
        } as unknown as ForecastPlan;

        expect(planLine(plan, 'rent')).toBe(row);
        expect(planLine(plan, 'fund')).toBe(transfer);
        expect(planLine(plan, 'gone')).toBeUndefined();
    });
});
