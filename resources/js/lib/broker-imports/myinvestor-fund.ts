import {
    columnIndexes,
    DEFAULT_CURRENCY,
    findHeaderRow,
    parseDay,
    parseSpanishNumber,
} from '@/lib/broker-imports/grid';
import { ISIN } from '@/lib/broker-imports/myinvestor-securities';
import { type BrokerGrid } from '@/lib/broker-imports/types';
import { toMinorUnits } from '@/utils/currency';

/*
 * MyInvestor's "Plusvalías y minusvalías" export of one investment fund: a
 * `;` CSV with one row per purchase lot still held, what it cost and what it
 * is worth on the day the file was downloaded. Which fund it is only shows in
 * the file name ("Plusvalías y minusvalías fondo ES0165185010.csv").
 */

/** The header MyInvestor writes, by normalised name. */
const FUND_HEADER = {
    date: 'fecha fiscal',
    invested: 'inversion',
    marketValue: 'valor de mercado',
    result: 'resultado fiscal',
} as const;

/** An ISIN anywhere in a text, not part of a longer run of letters and digits. */
const ISIN_IN_TEXT = new RegExp(
    `(?:^|[^A-Z0-9])(${ISIN.source.slice(1, -1)})(?![A-Z0-9])`,
);

/** One purchase lot still held, in minor units. */
export interface FundLot {
    /** The lot's fiscal date, `YYYY-MM-DD`. */
    date: string;
    /** What the lot cost. */
    invested: number;
    /** What the lot was worth when the file was downloaded. */
    marketValue: number;
}

export interface MyInvestorFundFile {
    /** The fund's ISIN, from the file name; null when the name does not carry one. */
    isin: string | null;
    lots: FundLot[];
    currency: string;
}

/** Whether a row is the export's header: all four of its columns. */
export function isMyInvestorFundHeader(names: string[]): boolean {
    return Object.values(FUND_HEADER).every((name) => names.includes(name));
}

/** The ISIN a file name carries, or null. */
export function isinFromFileName(fileName: string): string | null {
    return ISIN_IN_TEXT.exec(fileName.toUpperCase())?.[1] ?? null;
}

/**
 * Reads the lots of a fund export. Rows without a date (a blank last line,
 * a totals row) are left out; a dated row whose amounts can't be read fails
 * the file rather than leave the lot out.
 */
export function parseMyInvestorFund(
    grid: BrokerGrid,
    fileName: string,
): MyInvestorFundFile {
    const headerRow = findHeaderRow(grid, isMyInvestorFundHeader);

    if (headerRow === -1) {
        throw new Error('MyInvestor fund header not found');
    }

    const columns = columnIndexes(grid[headerRow]);
    const cell = (row: unknown[], name: string) => row[columns.get(name) ?? -1];
    const currency = DEFAULT_CURRENCY;
    const lots = grid.slice(headerRow + 1).flatMap((row): FundLot[] => {
        const date = parseDay(cell(row, FUND_HEADER.date));
        const invested = parseSpanishNumber(cell(row, FUND_HEADER.invested));
        const marketValue = parseSpanishNumber(
            cell(row, FUND_HEADER.marketValue),
        );

        if (date === null) {
            return [];
        }

        // A lot whose amounts can't be read would leave the fund short.
        if (invested === null || marketValue === null) {
            throw new Error('MyInvestor fund lot without amounts');
        }

        return [
            {
                date,
                invested: toMinorUnits(invested, currency),
                marketValue: toMinorUnits(marketValue, currency),
            },
        ];
    });

    return { isin: isinFromFileName(fileName), lots, currency };
}
