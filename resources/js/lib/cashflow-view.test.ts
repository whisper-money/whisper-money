import { formatLocalDate } from '@/utils/date';
import { describe, expect, it } from 'vitest';
import {
    budgetReserveView,
    calendarPeriodRange,
    cashflowUrlQuery,
    cashflowViewFor,
    comparisonPhrases,
    previousRange,
    stepRange,
    type CashflowUrlState,
    type DateRange,
} from './cashflow-view';

const day = (value: string) => new Date(`${value}T00:00:00`);
const range = (from: string, to: string): DateRange => ({
    from: day(from),
    to: day(to),
});
const asStrings = ({ from, to }: DateRange) => [
    formatLocalDate(from),
    formatLocalDate(to),
];

const bare: CashflowUrlState = {
    periodType: 'month',
    period: '2026-11',
    from: null,
    to: null,
    compare: false,
    category: null,
};

describe('cashflowUrlQuery', () => {
    it('keeps a calendar period as the server reads it', () => {
        expect(cashflowUrlQuery(bare)).toEqual({
            period: '2026-11',
            period_type: 'month',
        });
    });

    it('writes a custom range with its comparison and isolated category', () => {
        expect(
            cashflowUrlQuery({
                ...bare,
                periodType: 'custom',
                period: null,
                from: '2026-09-01',
                to: '2026-11-30',
                compare: true,
                category: 'restaurants',
            }),
        ).toEqual({
            period_type: 'custom',
            from: '2026-09-01',
            to: '2026-11-30',
            compare: '1',
            category: 'restaurants',
        });
    });

    it('drops the isolated category without the comparison', () => {
        expect(
            cashflowUrlQuery({ ...bare, category: 'restaurants' }),
        ).not.toHaveProperty('category');
    });
});

describe('previousRange', () => {
    it('is the calendar period before a calendar one', () => {
        expect(
            asStrings(
                previousRange(calendarPeriodRange(day('2026-03-15'), 'month')),
            ),
        ).toEqual(['2026-02-01', '2026-02-28']);
        expect(
            asStrings(
                previousRange(
                    calendarPeriodRange(day('2026-11-15'), 'quarter'),
                ),
            ),
        ).toEqual(['2026-07-01', '2026-09-30']);
    });

    it('moves a run of whole months by months, like the server', () => {
        expect(
            asStrings(previousRange(range('2026-09-01', '2026-11-30'))),
        ).toEqual(['2026-06-01', '2026-08-31']);
    });

    it('moves any other range by its own number of days', () => {
        expect(
            asStrings(previousRange(range('2026-09-15', '2026-09-24'))),
        ).toEqual(['2026-09-05', '2026-09-14']);
    });

    it('steps forward the same way', () => {
        expect(
            asStrings(stepRange(range('2026-06-01', '2026-08-31'), 1)),
        ).toEqual(['2026-09-01', '2026-11-30']);
    });
});

describe('comparisonPhrases', () => {
    it('names a calendar month by its label', () => {
        expect(
            comparisonPhrases(
                range('2026-10-01', '2026-10-31'),
                'October 2026',
            ),
        ).toEqual({
            current: 'in October 2026',
            previous: 'the month before',
        });
    });

    it('counts the months of a run of whole months', () => {
        expect(
            comparisonPhrases(range('2026-09-01', '2026-11-30'), 'whatever'),
        ).toEqual({
            current: 'in these 3 months',
            previous: 'the 3 months before',
        });
    });

    it('counts the days of any other range', () => {
        expect(
            comparisonPhrases(range('2026-09-15', '2026-09-24'), 'whatever'),
        ).toEqual({
            current: 'in these 10 days',
            previous: 'the 10 days before',
        });
    });
});

describe('budgetReserveView', () => {
    it('reads a custom range as the calendar view of its length', () => {
        expect(budgetReserveView(range('2026-09-01', '2026-09-30'))).toBe(
            'month',
        );
        expect(budgetReserveView(range('2026-09-01', '2026-11-30'))).toBe(
            'quarter',
        );
        expect(budgetReserveView(range('2026-01-01', '2026-06-30'))).toBe(
            'year',
        );
    });
});

describe('cashflowViewFor', () => {
    const stored = { ...bare, period: '2026-08', compare: true };

    it('opens a bare URL on the month in progress, not on the view a stored page carries', () => {
        expect(cashflowViewFor('/cashflow', stored)).toEqual({
            ...bare,
            period: null,
        });
    });

    it('opens a URL that names a view on that view', () => {
        expect(cashflowViewFor('/cashflow?period=2026-08', stored)).toBe(
            stored,
        );
    });
});
