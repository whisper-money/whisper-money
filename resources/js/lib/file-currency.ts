import { collectBalancesToImport, parseCurrencyCode } from '@/lib/file-parser';
import {
    type ColumnMapping,
    type ParsedRow,
    type ParsedTransaction,
} from '@/types/import';

/**
 * Money signs a bank export writes next to its amounts, most specific first:
 * "US$" and "C$" both end in "$", and only the bare sign means dollars.
 */
const CURRENCY_SIGNS: ReadonlyArray<[RegExp, string]> = [
    [/US\$/i, 'USD'],
    [/(?:CA|C)\$/i, 'CAD'],
    [/(?:AU|A)\$/i, 'AUD'],
    [/MX\$/i, 'MXN'],
    [/R\$/, 'BRL'],
    [/€/, 'EUR'],
    [/£/, 'GBP'],
    [/\$/, 'USD'],
];

/**
 * Currencies written with a bare "$" at home: a Mexican or Colombian export
 * says "$" too, and reading it as dollars would offer a wrong switch.
 */
const DOLLAR_SIGN_CURRENCIES = new Set([
    'USD',
    'CAD',
    'AUD',
    'NZD',
    'SGD',
    'HKD',
    'MXN',
    'ARS',
    'CLP',
    'COP',
    'UYU',
]);

/** A three-letter code written next to the figure: "USD 12.00", "12,00 EUR". */
const CODE_IN_CELL = /(?:^|[^A-Z])([A-Z]{3})(?:[^A-Z]|$)/;

/** No more rows than this are read: a currency shows on the first few. */
const SAMPLE_SIZE = 200;

function mostCommon(counts: Map<string, number>): string | null {
    let best: string | null = null;
    let bestCount = 0;

    for (const [code, count] of counts) {
        if (count > bestCount) {
            best = code;
            bestCount = count;
        }
    }

    return best;
}

interface DetectionContext {
    supportedCurrencies: readonly string[];
    /** The account's own currency, which a bare "$" is read as when it fits. */
    accountCurrency?: string;
}

/** The currency a piece of text names by sign or by code, or null. */
function currencyInText(
    text: string,
    { supportedCurrencies, accountCurrency }: DetectionContext,
): string | null {
    const sign = CURRENCY_SIGNS.find(([pattern]) => pattern.test(text));

    if (sign) {
        const isBareDollar = sign === CURRENCY_SIGNS.at(-1);
        const code =
            isBareDollar &&
            accountCurrency &&
            DOLLAR_SIGN_CURRENCIES.has(accountCurrency)
                ? accountCurrency
                : sign[1];

        return supportedCurrencies.includes(code) ? code : null;
    }

    const code = CODE_IN_CELL.exec(text)?.[1];

    return code ? parseCurrencyCode(code, supportedCurrencies) : null;
}

/** The currency one amount cell is written in, or null when it does not say. */
function currencyOfCell(
    cell: string | number | null | undefined,
    context: DetectionContext,
): string | null {
    return typeof cell === 'string' && /\d/.test(cell)
        ? currencyInText(cell, context)
        : null;
}

/** The single-column fields whose cells may carry a currency sign. */
function amountColumns(mapping: ColumnMapping): string[] {
    return [mapping.amount, mapping.balance].filter(
        (column): column is string => typeof column === 'string',
    );
}

/**
 * The currency a bank export is written in, as far as the file itself says:
 * the mapped currency column first, then signs or codes on the amounts and
 * balances ("$1,204.50", "-12,00 EUR"), then a sign or code in their header
 * ("Amount (USD)", "IMPORTE (€)"). A bare "$" is the account's own currency
 * when that is one written with it, and dollars otherwise. Null when the file never says, which most do not.
 */
export function detectFileCurrency(
    rows: ParsedRow[],
    mapping: ColumnMapping,
    supportedCurrencies: readonly string[],
    accountCurrency?: string,
): string | null {
    const context = { supportedCurrencies, accountCurrency };
    const sample = rows.slice(0, SAMPLE_SIZE);
    const counts = new Map<string, number>();
    const count = (code: string | null) => {
        if (code) {
            counts.set(code, (counts.get(code) ?? 0) + 1);
        }
    };

    if (mapping.currency) {
        for (const row of sample) {
            count(
                parseCurrencyCode(row[mapping.currency], supportedCurrencies),
            );
        }
    }

    if (counts.size === 0) {
        for (const column of amountColumns(mapping)) {
            for (const row of sample) {
                count(currencyOfCell(row[column], context));
            }
        }
    }

    if (counts.size === 0) {
        for (const column of amountColumns(mapping)) {
            count(currencyInText(column, context));
        }
    }

    return mostCommon(counts);
}

/**
 * The balance on the newest day the rows carry one, in minor units, or null
 * when none of them does. What the account holds by the end of the export.
 */
export function newestFileBalance(
    rows: ParsedTransaction[],
): { date: string; balance: number } | null {
    let newest: { date: string; balance: number } | null = null;

    for (const [date, balance] of collectBalancesToImport(rows)) {
        if (newest === null || date > newest.date) {
            newest = { date, balance };
        }
    }

    return newest;
}
