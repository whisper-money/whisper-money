import { describe, expect, it } from 'vitest';
import { alertDayName, alertMonthName, lineOrigin } from './format';

describe('lineOrigin', () => {
    it('reads a usual transfer between the accounts as the median of 3 months', () => {
        expect(lineOrigin('transfer', 'estimate', '2026-12-01', 'en')).toBe(
            'Based on your last 3 months · day 1',
        );
    });

    it('reads a weekly line by its weekday, not a day of the month', () => {
        expect(
            lineOrigin('transfer', 'manual', '2026-12-03', 'en', 'weekly'),
        ).toBe('Added by you · every Thursday');
    });

    it('keeps the origin of a transfer the user added', () => {
        expect(lineOrigin('transfer', 'manual', '2026-12-05', 'en')).toBe(
            'Added by you · day 5',
        );
    });
});

describe('alert dates', () => {
    it('leaves the year out within the current year', () => {
        expect(alertDayName('2026-12-15', '2026-11-30', 'en')).toBe('Dec 15');
        expect(alertMonthName('2026-12', '2026-11-30', 'en')).toBe('December');
    });

    it('always says the year of a date in another year', () => {
        expect(alertDayName('2027-09-15', '2026-11-30', 'en')).toBe(
            'Sep 15, 2027',
        );
        expect(alertMonthName('2027-09', '2026-11-30', 'en')).toBe(
            'September 2027',
        );
    });
});
