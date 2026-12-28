import { matchingQuickPeriod } from '@/lib/cashflow-block';
import { type PeriodType } from '@/lib/period-param';
import { type DateRange, stepPeriod } from '@/lib/transaction-period';
import { formatLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import {
    addMonths,
    differenceInCalendarDays,
    differenceInCalendarMonths,
    endOfMonth,
    endOfQuarter,
    endOfYear,
    isLastDayOfMonth,
    startOfMonth,
    startOfQuarter,
    startOfYear,
} from 'date-fns';

/** A calendar month, quarter or year, or a free `custom` range. */
export type CashflowPeriodType = PeriodType | 'custom';

export type { DateRange };

/**
 * What the cashflow page is looking at, as its URL and its Inertia props
 * carry it: a calendar `period` (`2026-11`, `2026-Q4`, `2026`) or a custom
 * `from`/`to` range, whether it compares with the period before, and the
 * category it isolates. The server's `CashflowController` reads the same
 * query.
 */
export type CashflowUrlState = {
    periodType: CashflowPeriodType;
    period: string | null;
    from: string | null;
    to: string | null;
    compare: boolean;
    category: string | null;
};

/**
 * The view the page opens on. A bare URL asks for the month in progress,
 * whatever the props say: a page kept for offline use may carry the view that
 * was on screen when it was stored, a month that is over by now.
 */
export function cashflowViewFor(
    url: string,
    props: CashflowUrlState,
): CashflowUrlState {
    if (url.includes('?')) {
        return props;
    }

    return {
        periodType: 'month',
        period: null,
        from: null,
        to: null,
        compare: false,
        category: null,
    };
}

/** The query string of a state: only what it sets, so a bare page stays bare. */
export function cashflowUrlQuery(
    state: CashflowUrlState,
): Record<string, string> {
    const query: Record<string, string> =
        state.periodType === 'custom'
            ? {
                  period_type: 'custom',
                  from: state.from ?? '',
                  to: state.to ?? '',
              }
            : { period: state.period ?? '', period_type: state.periodType };

    if (state.compare) {
        query.compare = '1';

        if (state.category) {
            query.category = state.category;
        }
    }

    return query;
}

/** The range of the calendar period that holds `date`. */
export function calendarPeriodRange(
    date: Date,
    periodType: PeriodType,
): DateRange {
    if (periodType === 'quarter') {
        return { from: startOfQuarter(date), to: endOfQuarter(date) };
    }

    if (periodType === 'year') {
        return { from: startOfYear(date), to: endOfYear(date) };
    }

    return { from: startOfMonth(date), to: endOfMonth(date) };
}

/**
 * The calendar view whose budgets a range's reserve counts, mirroring
 * period_types_for() in rust/src/services/cashflow_budget_reserve.rs: up to 31
 * days reads as a month, up to 92 as a quarter, anything longer as a year.
 */
export function budgetReserveView(range: DateRange): PeriodType {
    const days = differenceInCalendarDays(range.to, range.from) + 1;

    if (days > 92) {
        return 'year';
    }

    return days > 31 ? 'quarter' : 'month';
}

/** Both ends as the `YYYY-MM-DD` the endpoints and the URL take. */
export function rangeQuery(range: DateRange): { from: string; to: string } {
    return { from: formatLocalDate(range.from), to: formatLocalDate(range.to) };
}

/**
 * A run of whole calendar months, as many as it holds: Sep 1 – Nov 30 is 3.
 * Null for any other range.
 */
function wholeMonthsIn(range: DateRange): number | null {
    if (range.from.getDate() !== 1 || !isLastDayOfMonth(range.to)) {
        return null;
    }

    return differenceInCalendarMonths(range.to, range.from) + 1;
}

/**
 * The range one step before (-1) or after (1): a run of whole months
 * moves by months, like the server's previous period does, so Sep – Nov steps
 * to Jun – Aug; any other range by its own number of days.
 */
export function stepRange(range: DateRange, direction: -1 | 1): DateRange {
    const months = wholeMonthsIn(range);

    if (months !== null) {
        const from = addMonths(range.from, direction * months);

        return { from, to: endOfMonth(addMonths(from, months - 1)) };
    }

    return stepPeriod(range.from, range.to, direction) ?? range;
}

/**
 * The period a range is compared with: the same length right before it,
 * mirroring Period::previous() on the server. The month, quarter or
 * year before a calendar one.
 */
export function previousRange(range: DateRange): DateRange {
    return stepRange(range, -1);
}

type Span =
    | { unit: 'month' | 'quarter' | 'year'; count: 1 }
    | { unit: 'months' | 'days'; count: number };

/**
 * How long a range is, in the words a sentence about it uses: a calendar
 * month, quarter or year, a run of whole months, or a number of days.
 */
function spanOf(range: DateRange): Span {
    const quickPeriod = matchingQuickPeriod(range.from, range.to);

    if (quickPeriod) {
        return { unit: quickPeriod, count: 1 };
    }

    const months = wholeMonthsIn(range);

    if (months !== null) {
        return { unit: 'months', count: months };
    }

    return {
        unit: 'days',
        count: differenceInCalendarDays(range.to, range.from) + 1,
    };
}

/**
 * The range a sentence is about, and the one before it: "in October 2026"
 * against "the month before", "in these 3 months" against "the 3 months
 * before". `label` is how the page names the range ("October 2026").
 */
export function comparisonPhrases(
    range: DateRange,
    label: string,
): { current: string; previous: string } {
    const span = spanOf(range);

    switch (span.unit) {
        case 'month':
            return {
                current: __('in :period', { period: label }),
                previous: __('the month before'),
            };
        case 'quarter':
            return {
                current: __('in :period', { period: label }),
                previous: __('the quarter before'),
            };
        case 'year':
            return {
                current: __('in :period', { period: label }),
                previous: __('the year before'),
            };
        case 'months':
            return {
                current: __('in these :count months', { count: span.count }),
                previous: __('the :count months before', {
                    count: span.count,
                }),
            };
        default:
            return span.count === 1
                ? {
                      current: __('in :period', { period: label }),
                      previous: __('the day before'),
                  }
                : {
                      current: __('in these :count days', {
                          count: span.count,
                      }),
                      previous: __('the :count days before', {
                          count: span.count,
                      }),
                  };
    }
}

/**
 * The change from `previous` to `current` in percent, or null when there was
 * nothing before to measure it against.
 */
export function percentChange(
    current: number,
    previous: number,
): number | null {
    if (previous === 0) {
        return null;
    }

    return ((current - previous) / Math.abs(previous)) * 100;
}
