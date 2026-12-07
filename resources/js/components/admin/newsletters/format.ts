/**
 * A UTC timestamp as wall-clock time in `timeZone` (the zone newsletters are
 * scheduled in), whatever zone the admin's browser is in.
 */
export function formatInTimeZone(
    iso: string,
    timeZone: string,
    locale: string,
): string {
    return new Intl.DateTimeFormat(locale, {
        dateStyle: 'medium',
        timeStyle: 'short',
        timeZone,
    }).format(new Date(iso));
}

/**
 * `yyyy-MM-ddTHH:mm` for the next minute in `timeZone`: the `min` of a
 * datetime-local input. The current minute has already begun, so the server
 * would refuse it as past.
 */
export function nextMinuteForDateTimeInput(timeZone: string): string {
    const parts = Object.fromEntries(
        new Intl.DateTimeFormat('en-CA', {
            timeZone,
            year: 'numeric',
            month: '2-digit',
            day: '2-digit',
            hour: '2-digit',
            minute: '2-digit',
            hourCycle: 'h23',
        })
            .formatToParts(new Date(Date.now() + 60_000))
            .map((part) => [part.type, part.value]),
    );

    return `${parts.year}-${parts.month}-${parts.day}T${parts.hour}:${parts.minute}`;
}

export function formatPercent(rate: number, locale: string): string {
    return new Intl.NumberFormat(locale, {
        style: 'percent',
        maximumFractionDigits: 1,
    }).format(rate);
}
