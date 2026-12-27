/**
 * A point in time in UTC with the few Carbon-like operations the fixtures use.
 * Immutable; the database writes it as `YYYY-MM-DD HH:MM:SS`.
 */
export class Moment {
    constructor(private readonly date: Date) {}

    private with(change: (date: Date) => void): Moment {
        const date = new Date(this.date);
        change(date);

        return new Moment(date);
    }

    addDays(days: number): Moment {
        return this.with((date) => date.setUTCDate(date.getUTCDate() + days));
    }

    subDays(days: number): Moment {
        return this.addDays(-days);
    }

    subDay(): Moment {
        return this.subDays(1);
    }

    addHour(): Moment {
        return this.with((date) => date.setUTCHours(date.getUTCHours() + 1));
    }

    subMinutes(minutes: number): Moment {
        return this.with((date) =>
            date.setUTCMinutes(date.getUTCMinutes() - minutes),
        );
    }

    /** The same day of another month, or that month's last day when it is shorter. */
    addMonths(months: number): Moment {
        return this.with((date) => {
            const day = date.getUTCDate();
            date.setUTCDate(1);
            date.setUTCMonth(date.getUTCMonth() + months);
            const last = new Date(
                Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + 1, 0),
            ).getUTCDate();
            date.setUTCDate(Math.min(day, last));
        });
    }

    subMonths(months: number): Moment {
        return this.addMonths(-months);
    }

    subMonth(): Moment {
        return this.subMonths(1);
    }

    addYear(): Moment {
        return this.addMonths(12);
    }

    startOfDay(): Moment {
        return this.with((date) => date.setUTCHours(0, 0, 0, 0));
    }

    startOfMonth(): Moment {
        return this.startOfDay().with((date) => date.setUTCDate(1));
    }

    endOfMonth(): Moment {
        return this.with((date) => {
            date.setUTCHours(23, 59, 59, 999);
            date.setUTCMonth(date.getUTCMonth() + 1, 0);
        });
    }

    timestamp(): number {
        return Math.floor(this.date.getTime() / 1000);
    }

    /** `2026-10-31` */
    toDateString(): string {
        return this.date.toISOString().slice(0, 10);
    }

    /** `2026-10` */
    toMonthString(): string {
        return this.date.toISOString().slice(0, 7);
    }

    /** The date in English, written with `Intl` options. */
    toEnglish(options: Intl.DateTimeFormatOptions): string {
        return new Intl.DateTimeFormat('en-US', {
            timeZone: 'UTC',
            ...options,
        }).format(this.date);
    }

    toISOString(): string {
        return this.date.toISOString();
    }

    /** `2026-10-31 10:00:00`, as MySQL reads it. */
    toString(): string {
        return this.date.toISOString().slice(0, 19).replace('T', ' ');
    }
}

let frozen: Moment | null = null;

/** The application's time: the real one, or the one `travelTo()` stopped it at. */
export function now(): Moment {
    return frozen ?? new Moment(new Date());
}

export function day(date: string): Moment {
    return new Moment(
        new Date(date.includes('T') ? date : `${date.replace(' ', 'T')}Z`),
    );
}

export function freeze(moment: Moment | null): void {
    frozen = moment;
}
