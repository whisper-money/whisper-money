import {
    cellString,
    columnIndexes,
    DEFAULT_CURRENCY,
    findHeaderRow,
} from '@/lib/broker-imports/grid';
import { daysBetween } from '@/lib/broker-imports/series';
import { type BrokerGrid } from '@/lib/broker-imports/types';
import { normalizeText } from '@/lib/full-import-profiles';
import { toMinorUnits } from '@/utils/currency';
import { formatLocalDate } from '@/utils/date';

/*
 * Criptan's movements export: one CSV row per movement of the account, each
 * with the asset that left (origin) and the one that came in (destination),
 * and the asset's price in euros at the time (market_price).
 */

/** The columns of Criptan's export, by normalised name. */
const HEADER = [
    'id',
    'type',
    'origin',
    'o amount',
    'destination',
    'd amount',
    'created',
    'market price',
];

/**
 * What a movement does to the account, as seen from outside Criptan.
 * `internal` moves an asset between Criptan's own wallets (the savings
 * wallet, the Earn products), so it changes neither what is held nor what
 * was invested. `unknown` is a one-sided crypto movement of a type this
 * importer does not know: it is left out rather than guessed at, and the
 * step says how many there were.
 */
export type CriptanRowKind =
    | 'fiat_in'
    | 'fiat_out'
    | 'crypto_in'
    | 'crypto_out'
    | 'trade'
    | 'reward'
    | 'internal'
    | 'unknown';

export interface CriptanRow {
    /** `YYYY-MM-DD`, the local day of `created`. */
    date: string;
    /** Criptan's own type code, as the file writes it. */
    type: string;
    kind: CriptanRowKind;
    /** The asset that left, and how much of it; null when none did. */
    origin: string | null;
    originAmount: number;
    /** The asset that came in, and how much of it; null when none did. */
    destination: string | null;
    destinationAmount: number;
    /** The crypto asset's price in the file's currency at the time, in major units. */
    marketPrice: number;
    /**
     * Criptan's id with the row's type: a buy carries the same id as the
     * deposit that paid for it, so the id alone repeats.
     */
    externalId: string;
}

export interface CriptanFile {
    /** Oldest first. */
    rows: CriptanRow[];
    /** The fiat currency the account is kept in. */
    currency: string;
}

/** What is held of each asset, by its code. */
export type Holdings = Map<string, number>;

/** One day of the portfolio, in minor units of the file's currency. */
export interface CriptanDay {
    date: string;
    investedMinor: number;
    valueMinor: number;
}

const FIAT_TYPE = /^fiat-/i;
const REWARD_TYPE = /reward/i;
/** Moves between Criptan's wallets: into and out of Earn products and Savings. */
const INTERNAL_TYPE = /^(earn|savings)|custody/i;
/** Crypto sent to or received from a wallet outside Criptan. */
const EXTERNAL_CRYPTO_TYPE = /^crypto-(receive|send)/i;

/** Whether a row's normalised cells are Criptan's export header. */
export function isCriptanHeader(names: string[]): boolean {
    return HEADER.every((name) => names.includes(name));
}

/** A machine-written number ("0.00314478", "98306"), or 0 for an empty cell. */
function numberCell(cell: unknown): number {
    if (typeof cell === 'number') {
        return cell;
    }

    const value = Number(cellString(cell));

    return Number.isFinite(value) ? value : 0;
}

/** The local day of a timestamp ("2025-01-20T22:06:45.345Z"), as the user lived it. */
function dayCell(cell: unknown): string | null {
    const date = cell instanceof Date ? cell : new Date(cellString(cell));

    return Number.isNaN(date.getTime()) ? null : formatLocalDate(date);
}

/** The fiat currency of the file: the one its fiat deposits or buys are in. */
function fileCurrency(grid: BrokerGrid, columns: Map<string, number>): string {
    const at = (row: unknown[], name: string) =>
        cellString(row[columns.get(name) ?? -1]);
    const fiatRow = grid.find((row) => FIAT_TYPE.test(at(row, 'type')));

    if (fiatRow) {
        return (
            at(fiatRow, 'destination') ||
            at(fiatRow, 'origin') ||
            DEFAULT_CURRENCY
        ).toUpperCase();
    }

    const buy = grid.find((row) => /crypto-buy/i.test(at(row, 'type')));

    return (buy ? at(buy, 'origin') : '').toUpperCase() || DEFAULT_CURRENCY;
}

/** What a row does to the account, by its type and the assets it moves. */
export function criptanRowKind(
    type: string,
    origin: string | null,
    destination: string | null,
    currency: string,
): CriptanRowKind {
    // Before the wallet moves: Earn and Savings rewards are gains.
    if (REWARD_TYPE.test(type)) {
        return 'reward';
    }

    if (INTERNAL_TYPE.test(type)) {
        return 'internal';
    }

    if (origin && destination) {
        return 'trade';
    }

    if ((destination ?? origin) === currency) {
        return destination ? 'fiat_in' : 'fiat_out';
    }

    if (!EXTERNAL_CRYPTO_TYPE.test(type)) {
        return 'unknown';
    }

    return destination ? 'crypto_in' : 'crypto_out';
}

/**
 * Reads Criptan's movements export. Rows that move nothing (no asset on
 * either side) are left out; the rest come oldest first.
 */
export function parseCriptan(grid: BrokerGrid): CriptanFile {
    const headerIndex = findHeaderRow(grid, isCriptanHeader);

    if (headerIndex === -1) {
        throw new Error('Not a Criptan export');
    }

    const columns = columnIndexes(grid[headerIndex]);
    const body = grid.slice(headerIndex + 1);
    const currency = fileCurrency(body, columns);
    const cell = (row: unknown[], name: string) => row[columns.get(name) ?? -1];
    const rows: CriptanRow[] = [];

    for (const row of body) {
        const date = dayCell(cell(row, 'created'));
        const origin = cellString(cell(row, 'origin')).toUpperCase() || null;
        const destination =
            cellString(cell(row, 'destination')).toUpperCase() || null;

        if (date === null || (origin === null && destination === null)) {
            continue;
        }

        const type = cellString(cell(row, 'type'));

        rows.push({
            date,
            type,
            kind: criptanRowKind(type, origin, destination, currency),
            origin,
            originAmount: numberCell(cell(row, 'o amount')),
            destination,
            destinationAmount: numberCell(cell(row, 'd amount')),
            marketPrice: numberCell(cell(row, 'market price')),
            externalId: `criptan-${normalizeText(type).replace(/\s+/g, '-')}-${cellString(cell(row, 'id'))}`,
        });
    }

    return {
        rows: rows.sort((a, b) => a.date.localeCompare(b.date)),
        currency,
    };
}

/**
 * Whether the file shows the fiat that came into and left Criptan. When it
 * does not (an export that starts after the first deposit), the buys stand
 * in for it at what they cost.
 */
function hasFiatFlows(file: CriptanFile): boolean {
    return file.rows.some(
        (row) => row.kind === 'fiat_in' || row.kind === 'fiat_out',
    );
}

/** An amount of an asset in minor units of the file's currency, at a price. */
function minorValue(
    file: CriptanFile,
    asset: string,
    amount: number,
    price: number,
): number {
    return toMinorUnits(
        asset === file.currency ? amount : amount * price,
        file.currency,
    );
}

/**
 * What a row adds to what was invested, in minor units: fiat in and out of
 * Criptan, and crypto sent in or out at its price on the day. Rewards are
 * gains, not money put in, and buys and sells only swap one asset for
 * another, unless the file has no fiat rows to go by.
 */
export function investedChange(
    file: CriptanFile,
    row: CriptanRow,
    fiatFlows: boolean = hasFiatFlows(file),
): number {
    switch (row.kind) {
        case 'fiat_in':
        case 'crypto_in':
            return minorValue(
                file,
                row.destination ?? '',
                row.destinationAmount,
                row.marketPrice,
            );
        case 'fiat_out':
        case 'crypto_out':
            return -minorValue(
                file,
                row.origin ?? '',
                row.originAmount,
                row.marketPrice,
            );
        case 'trade':
            if (fiatFlows) {
                return 0;
            }

            if (row.origin === file.currency) {
                return toMinorUnits(row.originAmount, file.currency);
            }

            return row.destination === file.currency
                ? -toMinorUnits(row.destinationAmount, file.currency)
                : 0;
        default:
            return 0;
    }
}

/** Adds a row's movement to the holdings. Moves between Criptan's wallets add nothing. */
function applyRow(holdings: Holdings, row: CriptanRow): void {
    if (row.kind === 'internal' || row.kind === 'unknown') {
        return;
    }

    if (row.origin) {
        holdings.set(
            row.origin,
            (holdings.get(row.origin) ?? 0) - row.originAmount,
        );
    }

    if (row.destination) {
        holdings.set(
            row.destination,
            (holdings.get(row.destination) ?? 0) + row.destinationAmount,
        );
    }
}

/** Quantities rounded away from float noise (crypto goes to 8 decimals). */
function roundQuantity(quantity: number): number {
    return Math.round(quantity * 1e10) / 1e10;
}

/** What is held of each asset after every row of the file, empty ones left out. */
export function criptanHoldings(file: CriptanFile): Holdings {
    const holdings: Holdings = new Map();

    file.rows.forEach((row) => applyRow(holdings, row));

    return new Map(
        [...holdings]
            .map(
                ([asset, quantity]) =>
                    [asset, roundQuantity(quantity)] as const,
            )
            .filter(([, quantity]) => quantity !== 0),
    );
}

/** The last price the file gives each crypto asset, and the day it is from. */
export function lastFilePrices(
    file: CriptanFile,
): Map<string, { price: number; date: string }> {
    const prices = new Map<string, { price: number; date: string }>();

    for (const row of file.rows) {
        const asset = cryptoAssetOf(file, row);

        if (asset && row.marketPrice > 0) {
            prices.set(asset, { price: row.marketPrice, date: row.date });
        }
    }

    return prices;
}

/** The crypto asset a row moves, which its market price is the price of; null for fiat alone. */
export function cryptoAssetOf(
    file: CriptanFile,
    row: CriptanRow,
): string | null {
    const crypto = [row.destination, row.origin].find(
        (asset) => asset !== null && asset !== file.currency,
    );

    return crypto ?? null;
}

/**
 * What the holdings are worth. A holding below zero is left out: it only
 * means the file starts after the movement that brought it in (a deposit, a
 * transfer from outside), not that anything is owed.
 */
function holdingsValue(
    file: CriptanFile,
    holdings: Holdings,
    prices: Map<string, number>,
): number {
    let value = 0;

    for (const [asset, quantity] of holdings) {
        if (quantity <= 0) {
            continue;
        }

        value += minorValue(file, asset, quantity, prices.get(asset) ?? 0);
    }

    return value;
}

/**
 * The portfolio on each day from the first row up to `today` (or the last
 * row, if later): what had been invested, and what the holdings were worth
 * at the latest price the file gave by that day. Today the holdings are
 * valued at `pricesToday` where it has the asset.
 */
export function criptanDays(
    file: CriptanFile,
    today: string,
    pricesToday: Record<string, number> = {},
): CriptanDay[] {
    const first = file.rows[0]?.date;

    if (first === undefined) {
        return [];
    }

    const fiatFlows = hasFiatFlows(file);
    const last = [file.rows.at(-1)?.date ?? today, today].sort().at(-1)!;
    const holdings: Holdings = new Map();
    const prices = new Map<string, number>();
    let invested = 0;
    let next = 0;

    return daysBetween(first, last).map((date) => {
        for (
            ;
            next < file.rows.length && file.rows[next].date <= date;
            next++
        ) {
            const row = file.rows[next];
            const asset = cryptoAssetOf(file, row);

            applyRow(holdings, row);
            invested += investedChange(file, row, fiatFlows);

            if (asset && row.marketPrice > 0) {
                prices.set(asset, row.marketPrice);
            }
        }

        const dayPrices =
            date === today
                ? new Map([...prices, ...Object.entries(pricesToday)])
                : prices;

        return {
            date,
            investedMinor: invested,
            valueMinor: holdingsValue(file, holdings, dayPrices),
        };
    });
}

/** How many movements are of a type this importer does not know, and were left out. */
export function unknownMovements(file: CriptanFile): number {
    return file.rows.filter((row) => row.kind === 'unknown').length;
}
