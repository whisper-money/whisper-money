import { isValid } from 'date-fns';

/**
 * The date-fns tokens this app uses, as the `Intl` option each one asks for.
 *
 * Only the fields are carried over, never the order: `Intl` puts them where the
 * reader's region puts them, which is the whole point. So "MMM d, yyyy" prints
 * "Sep 10, 2026" in Boston and "10 sept 2026" in Madrid off the same call — and
 * a Mexican no longer reads a British date because they read Spanish.
 */
const TOKEN_OPTIONS: Record<string, Intl.DateTimeFormatOptions> = {
    yyyy: { year: 'numeric' },
    yy: { year: '2-digit' },
    MMMM: { month: 'long' },
    MMM: { month: 'short' },
    MM: { month: '2-digit' },
    M: { month: 'numeric' },
    dd: { day: '2-digit' },
    d: { day: 'numeric' },
    EEEE: { weekday: 'long' },
    EEE: { weekday: 'short' },
};

/** Quoted literals in a pattern — date-fns' "''yy" — carry no field of their own. */
const TOKENS = /y{2,4}|M{1,4}|d{1,2}|E{3,4}/g;

function toIntlOptions(pattern: string): Intl.DateTimeFormatOptions {
    return (pattern.match(TOKENS) ?? []).reduce<Intl.DateTimeFormatOptions>(
        (options, token) => ({ ...options, ...TOKEN_OPTIONS[token] }),
        {},
    );
}

/**
 * `new Date('2026-08-01')` is UTC midnight per the ECMAScript spec, so at a
 * negative UTC offset it formats as the previous day. Appending a time makes
 * the same string parse as local midnight, which is what a date-only value
 * from the server (a budget period, a transaction date) actually means.
 */
export function toLocalDate(date: Date | string | number): Date {
    if (typeof date === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(date)) {
        return new Date(`${date}T00:00:00`);
    }

    return date instanceof Date ? date : new Date(date);
}

/**
 * The other half: the calendar day a `Date` names locally. `toISOString()`
 * cannot stand in for it, because it reads the `Date` in UTC — local midnight
 * is the day before east of Greenwich and the day after west of it.
 */
export function formatLocalDate(date: Date): string {
    const year = date.getFullYear();
    const month = String(date.getMonth() + 1).padStart(2, '0');
    const day = String(date.getDate()).padStart(2, '0');

    return `${year}-${month}-${day}`;
}

/**
 * Today where the reader is standing, as `YYYY-MM-DD`. What a form defaults a
 * transaction or balance date to: at 23:30 in Buenos Aires the UTC clock has
 * already turned over, and the user did not mean tomorrow.
 */
export function todayDateString(): string {
    return formatLocalDate(new Date());
}

/**
 * A date written the way the reader's region writes it.
 *
 * `formatStr` still names the fields in date-fns' spelling, because that is what
 * every call site already passes; what it no longer decides is their order.
 *
 * A date that cannot be read comes back as the string it was given, or as an
 * empty string when it was not one. `Intl` throws on an Invalid Date, and a
 * throw during render takes the whole page down to the error boundary.
 */
export function formatDate(
    date: Date | string | number,
    formatStr: string,
    locale: string = 'en-US',
): string {
    const localDate = toLocalDate(date);

    if (!isValid(localDate)) {
        return typeof date === 'string' ? date : '';
    }

    return new Intl.DateTimeFormat(locale, toIntlOptions(formatStr)).format(
        localDate,
    );
}

/**
 * A month from a YYYY-MM key, for chart axes: the month alone inside the
 * current year, the month and the full year outside it.
 *
 * The year is written out rather than abbreviated. date-fns wrote "Sep '25" and
 * the apostrophe was doing the work of saying "this is a year"; `Intl` has no
 * way to ask for one, and "Sep 25" beside "Sep 10" reads as a day.
 */
export function formatMonthFromYearMonth(
    yearMonth: string,
    locale: string = 'en-US',
): string {
    const [year, month] = yearMonth.split('-');
    const date = new Date(parseInt(year), parseInt(month) - 1);
    const isCurrentYear = date.getFullYear() === new Date().getFullYear();

    const formatStr = isCurrentYear ? 'MMM' : 'MMM yyyy';

    return formatDate(date, formatStr, locale);
}

/** The month before a `Y-m` month, as `Y-m`. */
export function previousYearMonth(yearMonth: string): string {
    const [year, month] = yearMonth.split('-').map(Number);
    const previous = new Date(year, month - 2, 1);

    return `${previous.getFullYear()}-${String(previous.getMonth() + 1).padStart(2, '0')}`;
}

/**
 * The full name of a `Y-m` month as a sentence reads it, without the year:
 * "October", "octubre".
 */
export function formatMonthName(
    yearMonth: string,
    locale: string = 'en-US',
): string {
    return formatDate(`${yearMonth}-01`, 'MMMM', locale);
}

/**
 * Format a date to show month and year (e.g., "January 2026" or "Enero 2026")
 * Capitalizes the first letter
 */
export function formatMonthYear(date: Date, locale: string = 'en-US'): string {
    const formatted = formatDate(date, 'MMMM yyyy', locale);

    // Capitalize first letter (important for Spanish months)
    return formatted.charAt(0).toUpperCase() + formatted.slice(1);
}

/**
 * Format a date with day, month, and year (e.g., "Jan 23, 2025" or "23 ene 2025")
 * Capitalizes the first letter
 */
export function formatDateMedium(
    dateStr: string,
    locale: string = 'en-US',
): string {
    const formatted = formatDate(dateStr, 'MMM d, yyyy', locale);

    // Capitalize first letter (important for Spanish dates)
    return formatted.charAt(0).toUpperCase() + formatted.slice(1);
}

/**
 * A day for a daily chart's X axis: "Feb 14" inside the current year, and the
 * full year alongside it outside — "Feb 14 25" would be three numbers in a row.
 */
export function formatDayFromDate(
    dateStr: string,
    locale: string = 'en-US',
): string {
    const date = toLocalDate(dateStr);
    const isCurrentYear = date.getFullYear() === new Date().getFullYear();

    const formatStr = isCurrentYear ? 'MMM d' : 'MMM d yyyy';

    return formatDate(date, formatStr, locale);
}

/**
 * Format a date with weekday, day, month, and year (e.g., "Thu, Jan 23, 2025" or "Jue, 23 ene 2025")
 * Capitalizes the first letter
 */
export function formatDateLong(
    dateStr: string,
    locale: string = 'en-US',
): string {
    const formatted = formatDate(dateStr, 'EEE, MMM d, yyyy', locale);

    // Capitalize first letter (important for Spanish dates)
    return formatted.charAt(0).toUpperCase() + formatted.slice(1);
}

/**
 * Two days as one range, the way the reader's region writes it: "Jun 1 – Aug
 * 31" inside the current year, with the year when either end is outside it.
 */
export function formatDayRange(
    from: string,
    to: string,
    locale: string = 'en-US',
): string {
    const start = toLocalDate(from);
    const end = toLocalDate(to);

    if (!isValid(start) || !isValid(end)) {
        return `${from} – ${to}`;
    }

    const thisYear = new Date().getFullYear();
    const withYear =
        start.getFullYear() !== thisYear || end.getFullYear() !== thisYear;

    return new Intl.DateTimeFormat(locale, {
        month: 'short',
        day: 'numeric',
        ...(withYear ? { year: 'numeric' } : {}),
    }).formatRange(start, end);
}

/** "5 minutes ago", "3 hours ago", "2 days ago". */
export function formatMinutesAgo(minutes: number): string {
    // The language the sentence around it is in, not `useLocale()`: that is
    // the region amounts and dates are written for, which may differ.
    const format = new Intl.RelativeTimeFormat(
        document.documentElement.lang || 'en',
    );
    const hours = Math.floor(minutes / 60);

    if (hours < 1) {
        return format.format(-minutes, 'minute');
    }

    return hours < 24
        ? format.format(-hours, 'hour')
        : format.format(-Math.floor(hours / 24), 'day');
}
