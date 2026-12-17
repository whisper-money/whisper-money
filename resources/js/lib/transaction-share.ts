import { type Account } from '@/types/account';
import { type ServerTransaction } from '@/types/transaction';

/**
 * The user's share of one transaction: an override on the row, or else its
 * account's share. Shares are percentages (0–100, two decimals), as the server
 * stores and validates them.
 */

/** The shares the share dialog offers in one click. */
export const SHARE_PRESETS = [100, 50, 33, 25] as const;

/** The bulk picker's presets: the same minus the last, whose slot is "Other". */
export const BULK_SHARE_PRESETS = SHARE_PRESETS.slice(0, 3);

/** Rounds to the two decimals the server accepts. */
function toTwoDecimals(value: number): number {
    return Math.round(value * 100) / 100;
}

/** A share kept within 0–100 and to two decimals. */
export function clampSharePercentage(value: number): number {
    return toTwoDecimals(Math.min(100, Math.max(0, value)));
}

/**
 * The share of the row's account: the account the row carries, else the one
 * in `accounts`, else all of it.
 */
export function accountSharePercentage(
    transaction: ServerTransaction,
    accounts: Account[] = [],
): number {
    return (
        transaction.account?.ownership_percentage ??
        accounts.find((account) => account.id === transaction.account_id)
            ?.ownership_percentage ??
        100
    );
}

/**
 * The share that applies to the row: its override, else what the server
 * resolved for it, else its account's share (see `accountSharePercentage`).
 */
export function effectiveSharePercentage(
    transaction: ServerTransaction,
    accounts: Account[] = [],
): number {
    return (
        transaction.ownership_percentage ??
        transaction.effective_ownership_percentage ??
        accountSharePercentage(transaction, accounts)
    );
}

/** Whether the row has its own share, set on the transaction itself. */
export function hasShareOverride(transaction: ServerTransaction): boolean {
    return (
        transaction.ownership_percentage !== null &&
        transaction.ownership_percentage !== undefined
    );
}

/**
 * Whether the row counts differently from its full amount, or carries a share
 * of its own (an override of 100 % still says "this one is all mine").
 */
export function isSharedTransaction(transaction: ServerTransaction): boolean {
    return (
        hasShareOverride(transaction) ||
        effectiveSharePercentage(transaction) < 100
    );
}

/** How a row reads once its share is taken into account. */
export interface RowShare {
    /** Whether it reads as a share: the user's part, its chip and the total. */
    shared: boolean;
    percentage: number;
    overridden: boolean;
    /** The amount to show: the user's part when shared, else all of it. */
    amount: number;
}

/**
 * How a row reads in a list: its full amount, or, when the row counts only
 * partly or carries a share of its own, the user's part.
 */
export function rowShare(transaction: ServerTransaction): RowShare {
    const shared = isSharedTransaction(transaction);
    const percentage = effectiveSharePercentage(transaction);

    return {
        shared,
        percentage,
        overridden: hasShareOverride(transaction),
        amount: shared
            ? shareOfAmount(transaction.amount, percentage)
            : transaction.amount,
    };
}

/**
 * The part of `amount` (minor units, sign kept) that `percentage` makes yours,
 * rounded half away from zero as the server rounds it (`OwnershipShare::of`),
 * so a row and its day's total never part by a cent.
 */
export function shareOfAmount(amount: number, percentage: number): number {
    const hundredths = Math.round(percentage * 100);
    const weighed = Math.floor((Math.abs(amount) * hundredths + 5000) / 10000);

    return amount < 0 ? -weighed : weighed;
}

/**
 * The share that makes `part` of `total` yours (both in minor units, signs
 * ignored): 30 of 84 is 35.71 %. A zero total leaves nothing to divide, so
 * it reads as all of it.
 */
export function percentageForAmount(part: number, total: number): number {
    if (total === 0) {
        return 100;
    }

    return clampSharePercentage((Math.abs(part) / Math.abs(total)) * 100);
}

/**
 * Reads a typed share ("35,71", "50") as a percentage, or null when it is
 * not one the server would take.
 */
export function parseSharePercentage(text: string): number | null {
    const normalized = text.trim().replace(',', '.');

    if (normalized === '' || !/^\d+(\.\d*)?$/.test(normalized)) {
        return null;
    }

    const value = Number(normalized);

    if (!Number.isFinite(value) || value > 100) {
        return null;
    }

    return toTwoDecimals(value);
}

/** A share as the percentage field shows it, no sign: `35,71` for `es-ES`. */
export function sharePercentageText(
    percentage: number,
    locale: string,
): string {
    return new Intl.NumberFormat(locale, {
        maximumFractionDigits: 2,
        useGrouping: false,
    }).format(percentage);
}

/**
 * A share as the reader's locale writes it, with only the decimals it has:
 * `50 %` or `35,71 %` for `es-ES`, `50%` for `en-US`.
 */
export function formatSharePercentage(value: number, locale: string): string {
    return new Intl.NumberFormat(locale, {
        style: 'percent',
        maximumFractionDigits: 2,
    }).format(value / 100);
}

/**
 * The row once its share is saved: `null` hands it back to its account's
 * share. The effective share is set here because the update response does not
 * resolve it.
 */
export function withSharePercentage(
    transaction: ServerTransaction,
    percentage: number | null,
    accountShare: number,
): ServerTransaction {
    return {
        ...transaction,
        ownership_percentage: percentage,
        effective_ownership_percentage: percentage ?? accountShare,
    };
}
