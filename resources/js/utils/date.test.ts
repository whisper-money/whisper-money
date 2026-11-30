import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import {
    formatDate,
    formatDateLong,
    formatDateMedium,
    formatDayFromDate,
    formatDayRange,
    formatMonthFromYearMonth,
    formatMonthYear,
    todayDateString,
} from './date';

describe('formatDate', () => {
    // Reported from America/Buenos_Aires: budget periods rendered a day early
    // because a bare YYYY-MM-DD parses as UTC midnight.
    const originalTimeZone = process.env.TZ;

    beforeAll(() => {
        process.env.TZ = 'America/Argentina/Buenos_Aires';
    });

    afterAll(() => {
        process.env.TZ = originalTimeZone;
    });

    // Asserted in Swedish, the one region on the list that writes a date in ISO
    // order: the pattern names the fields now, and the region decides where
    // they go, so a bare "yyyy-MM-dd" in en-US comes back as "08/01/2026".
    it('keeps the calendar day of a bare date key at a negative UTC offset', () => {
        expect(formatDate('2026-08-01', 'yyyy-MM-dd', 'sv-SE')).toBe(
            '2026-08-01',
        );
        expect(formatDate('2026-08-31', 'yyyy-MM-dd', 'sv-SE')).toBe(
            '2026-08-31',
        );
    });

    it('still formats a full instant in the local time zone', () => {
        expect(
            formatDate('2026-08-01T12:00:00.000000Z', 'yyyy-MM-dd', 'sv-SE'),
        ).toBe('2026-08-01');
    });
});

describe('formatDate with a date it cannot read', () => {
    // Sentry PHP-LARAVEL-5G: `Intl.DateTimeFormat#format` throws on an Invalid
    // Date, and a throw during render takes the whole page down to the error
    // boundary. A label is not worth a page.
    it('hands back the string it was given instead of throwing', () => {
        expect(formatDate('2026-13-45', 'MMM d, yyyy', 'en-US')).toBe(
            '2026-13-45',
        );
        expect(formatDate('not a date', 'MMM d, yyyy', 'en-US')).toBe(
            'not a date',
        );
    });

    it('returns an empty string for an Invalid Date or a NaN timestamp', () => {
        expect(formatDate(new Date(Number.NaN), 'MMM d, yyyy', 'en-US')).toBe(
            '',
        );
        expect(formatDate(Number.NaN, 'MMM d, yyyy', 'en-US')).toBe('');
    });

    it('keeps the helpers built on it from throwing', () => {
        expect(formatMonthYear(new Date(Number.NaN), 'en-US')).toBe('');
        expect(formatMonthFromYearMonth('not a month', 'en-US')).toBe('');
        expect(formatDateMedium('2026-13-45', 'en-US')).toBe('2026-13-45');
        expect(formatDateLong('2026-13-45', 'en-US')).toBe('2026-13-45');
        expect(formatDayFromDate('2026-13-45', 'en-US')).toBe('');
    });
});

describe('chart axis labels outside the current year', () => {
    // date-fns wrote these as "Sep '25", and the apostrophe was what said the
    // number was a year. `Intl` cannot be asked for one, so the year is written
    // out instead: "Sep 10 25" is three numbers in a row on a chart axis.
    it('writes the year out rather than leaving a bare two digits', () => {
        expect(formatMonthFromYearMonth('2025-09', 'en-US')).toBe('Sep 2025');
        expect(formatDayFromDate('2025-09-10', 'en-US')).toBe('Sep 10, 2025');
    });

    it('still drops the year inside the current one', () => {
        const thisYear = new Date().getFullYear();

        expect(formatMonthFromYearMonth(`${thisYear}-09`, 'en-US')).toBe('Sep');
        expect(formatDayFromDate(`${thisYear}-09-10`, 'en-US')).toBe('Sep 10');
    });
});

describe('formatDate across regions', () => {
    // The one reason this moved off date-fns: the pattern used to fix the order
    // as well as the fields, so every reader got the American one.
    it('orders the fields the way the region does, not the way the pattern does', () => {
        expect(formatDate('2026-09-10', 'MMM d, yyyy', 'en-US')).toBe(
            'Sep 10, 2026',
        );
        expect(formatDate('2026-09-10', 'MMM d, yyyy', 'es-ES')).toBe(
            '10 sept 2026',
        );
        expect(formatDate('2026-09-10', 'MMM d, yyyy', 'es-MX')).toBe(
            '10 sep 2026',
        );
    });

    it('splits the two regions that share a language', () => {
        // en-US is the only one of the forty-three that writes month first.
        expect(formatDate('2026-09-10', 'd/M/yyyy', 'en-US')).toBe('9/10/2026');
        expect(formatDate('2026-09-10', 'd/M/yyyy', 'en-GB')).toBe(
            '10/09/2026',
        );
    });

    it('reads a pattern for its fields and nothing else', () => {
        expect(formatDate('2026-09-10', 'yyyy', 'en-US')).toBe('2026');
        expect(formatDate('2026-09-10', 'EEEE', 'en-US')).toBe('Thursday');
        // The escaped quote in date-fns' "''yy" is not a field.
        expect(formatDate('2026-09-10', "MMM d, ''yy", 'en-US')).toBe(
            'Sep 10, 26',
        );
    });
});

/**
 * Reported from Argentina (GMT-3): a balance saved on Sept 9 came back as Sept
 * 8, and one entered at night came back as Sept 10. Both directions of the UTC
 * offset are covered, because the two symptoms live on opposite sides of it.
 */
describe.each([
    ['America/Argentina/Buenos_Aires', -3],
    ['Europe/Madrid', 2],
    ['Pacific/Auckland', 12],
])('calendar dates in %s', (timeZone) => {
    const originalTimeZone = process.env.TZ;

    beforeAll(() => {
        process.env.TZ = timeZone;
    });

    afterAll(() => {
        process.env.TZ = originalTimeZone;
        vi.useRealTimers();
    });

    it('renders a stored date-only value as the day it names', () => {
        expect(formatDateMedium('2026-09-09', 'en-US')).toBe('Sep 9, 2026');
        expect(formatDateLong('2026-09-09', 'en-US')).toBe('Wed, Sep 9, 2026');
    });

    // The two edges where the UTC day and the local day disagree: late evening
    // west of Greenwich, early morning east of it.
    it.each(['23:30', '00:30'])(
        'calls %s local today, not the UTC day',
        (time) => {
            vi.useFakeTimers();
            vi.setSystemTime(new Date(`2026-09-09T${time}:00`));

            expect(todayDateString()).toBe('2026-09-09');

            vi.useRealTimers();
        },
    );
});

describe('formatDayRange', () => {
    it('drops the year when both days are in the current one', () => {
        const thisYear = new Date().getFullYear();

        expect(
            formatDayRange(`${thisYear}-06-01`, `${thisYear}-08-31`, 'en-US'),
        ).toMatch(/^Jun 1\s–\sAug 31$/);
    });

    it('writes the year when a day is outside the current one', () => {
        expect(formatDayRange('2025-12-20', '2026-01-02', 'en-US')).toMatch(
            /^Dec 20, 2025\s–\sJan 2, 2026$/,
        );
    });
});
