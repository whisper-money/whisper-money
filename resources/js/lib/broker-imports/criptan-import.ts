import {
    bankNamed,
    choiceOf,
    portfolioAccountOptions,
    type AccountChoice,
} from '@/lib/broker-imports/broker-accounts';
import {
    criptanDays,
    criptanHoldings,
    cryptoAssetOf,
    lastFilePrices,
    type CriptanDay,
    type CriptanFile,
    type CriptanRow,
    type Holdings,
} from '@/lib/broker-imports/criptan';
import { type BrokerLink } from '@/lib/broker-imports/types';
import { fetchJson } from '@/lib/fetch-json';
import { type BulkBalance } from '@/lib/transaction-import';
import { type Account, type Bank } from '@/types/account';
import { toMajorUnits, toMinorUnits } from '@/utils/currency';

/** What the user decided on the Criptan step. */
export interface CriptanPlan {
    portfolio: AccountChoice;
    /** A value the user typed for today, in minor units; null reads as the holdings at today's price. */
    currentValue: number | null;
}

/** A Criptan file as the drawer holds it between steps. */
export interface CriptanImport {
    kind: 'criptan';
    file: CriptanFile;
    /** The day the file was read, `YYYY-MM-DD`: the balances run up to it. */
    today: string;
    plan: CriptanPlan;
    /**
     * Today's market price of each held crypto asset, in major units of the
     * file's currency, for those the app could price. The rest are valued at
     * the file's last price.
     */
    marketPrices: Record<string, number>;
    /** The import of this broker remembered from last time, when there is one. */
    memory?: BrokerLink | null;
}

/** What the upload step tells about a recognised file. */
export interface CriptanSummary {
    movements: number;
    from: string | null;
    to: string | null;
}

/** How a held asset is valued today. */
export interface CriptanHolding {
    asset: string;
    quantity: number;
    /** In major units of the file's currency. */
    price: number;
    /**
     * Today's market price, the file's last one (and its day) when the app
     * has none, or none at all when the file never priced it either.
     */
    priceSource:
        { kind: 'market' } | { kind: 'file'; date: string } | { kind: 'none' };
    /** In minor units of the file's currency. */
    valueMinor: number;
}

/** What the preview calls a movement: a trade by its side, wallet moves and unknown types never listed. */
export type OperationKind =
    | Exclude<CriptanRow['kind'], 'trade' | 'internal' | 'unknown'>
    | 'buy'
    | 'sell';

/** A movement as the preview lists it, for reference. */
export interface CriptanOperation {
    key: string;
    date: string;
    kind: OperationKind;
    /** The crypto asset it moved, or null for fiat. */
    asset: string | null;
    /** How much of `asset`; for rewards, all of the month's together. */
    quantity: number;
    /** Signed, in minor units of the file's currency: into the crypto positive. */
    amountMinor: number;
}

export const CRIPTAN_ACCOUNT_NAME = 'Criptan';

/** Whether a bank is Criptan, by its name as the banks list writes it. */
export function isCriptanBank(bank: Pick<Bank, 'name'> | null): boolean {
    return bankNamed(bank, 'criptan');
}

function isCriptanAccount(account: Pick<Account, 'bank' | 'name'>): boolean {
    return isCriptanBank(account.bank) || account.name === CRIPTAN_ACCOUNT_NAME;
}

export function criptanSummary(file: CriptanFile): CriptanSummary {
    return {
        movements: file.rows.length,
        from: file.rows[0]?.date ?? null,
        to: file.rows.at(-1)?.date ?? null,
    };
}

/** Where the portfolio goes by default: the user's Criptan investment account, else a new one. */
export function defaultCriptanPlan(accounts: Account[]): CriptanPlan {
    return {
        portfolio: choiceOf(
            portfolioAccountOptions(accounts).find(
                (account) =>
                    account.type === 'investment' && isCriptanAccount(account),
            ),
        ),
        currentValue: null,
    };
}

/** What is held of each crypto asset, valued at today's price where the app has one. */
export function criptanHoldingsToday(broker: CriptanImport): CriptanHolding[] {
    const { file, marketPrices } = broker;
    const filePrices = lastFilePrices(file);
    const holdings: Holdings = criptanHoldings(file);

    return [...holdings]
        .filter(([asset, quantity]) => asset !== file.currency && quantity > 0)
        .map(([asset, quantity]) => {
            const market = marketPrices[asset];
            const fromFile = filePrices.get(asset);
            const price = market ?? fromFile?.price ?? 0;

            return {
                asset,
                quantity,
                price,
                priceSource: priceSourceOf(market, fromFile),
                valueMinor: toMinorUnits(quantity * price, file.currency),
            };
        });
}

function priceSourceOf(
    market: number | undefined,
    fromFile: { date: string } | undefined,
): CriptanHolding['priceSource'] {
    if (market !== undefined) {
        return { kind: 'market' };
    }

    return fromFile ? { kind: 'file', date: fromFile.date } : { kind: 'none' };
}

/**
 * Where the portfolio stands today, in minor units: what had been invested,
 * and what the holdings (fiat left at Criptan included) are worth.
 */
export function criptanToday(broker: CriptanImport): CriptanDay {
    return (
        criptanDays(broker.file, broker.today, broker.marketPrices).find(
            (day) => day.date === broker.today,
        ) ?? { date: broker.today, investedMinor: 0, valueMinor: 0 }
    );
}

/**
 * One balance per day on the investment account: what the holdings were
 * worth at the file's prices, with what had been invested. Today's is the
 * value the user typed, or the holdings at today's price.
 */
export function criptanBalancePayload(broker: CriptanImport): BulkBalance[] {
    const { currentValue } = broker.plan;

    return criptanDays(broker.file, broker.today, broker.marketPrices).map(
        (day) => ({
            balance_date: day.date,
            balance:
                day.date === broker.today && currentValue !== null
                    ? currentValue
                    : day.valueMinor,
            invested_amount: day.investedMinor,
        }),
    );
}

/** A row's asset, quantity and value, signed: into the crypto (or Criptan) positive. */
function operationOf(
    file: CriptanFile,
    row: CriptanRow,
): Omit<CriptanOperation, 'key' | 'date'> {
    const crypto = cryptoAssetOf(file, row);
    const asset = crypto ?? row.destination ?? row.origin;
    const quantity =
        asset === row.destination ? row.destinationAmount : row.originAmount;
    const value = toMinorUnits(
        crypto === null ? quantity : quantity * row.marketPrice,
        file.currency,
    );
    const isIn =
        crypto !== null ? crypto === row.destination : row.kind === 'fiat_in';
    const tradeKind = isIn ? 'buy' : 'sell';

    return {
        kind: row.kind === 'trade' ? tradeKind : (row.kind as OperationKind),
        asset: crypto,
        quantity,
        amountMinor: isIn ? value : -value,
    };
}

/**
 * The movements as the preview lists them, newest first. Rewards, paid
 * daily, are added up into one line per month and asset; moves between
 * Criptan's own wallets are left out, since they change nothing.
 */
export function criptanOperations(file: CriptanFile): CriptanOperation[] {
    const operations: CriptanOperation[] = [];
    const rewards = new Map<string, CriptanOperation>();

    for (const row of file.rows) {
        if (row.kind === 'internal' || row.kind === 'unknown') {
            continue;
        }

        const operation = operationOf(file, row);

        if (row.kind !== 'reward') {
            operations.push({
                key: row.externalId,
                date: row.date,
                ...operation,
            });
            continue;
        }

        const key = `reward-${row.date.slice(0, 7)}-${operation.asset}`;
        const month = rewards.get(key);

        rewards.set(key, {
            ...operation,
            key,
            date: row.date,
            quantity: (month?.quantity ?? 0) + operation.quantity,
            amountMinor: (month?.amountMinor ?? 0) + operation.amountMinor,
        });
    }

    return [...operations, ...rewards.values()].sort((a, b) =>
        b.date.localeCompare(a.date),
    );
}

/** How many units of an asset each price request converts, so cheap coins keep their cents. */
const PRICE_UNITS = 1000;

/** How long the upload waits for a price before going on with the file's. */
const PRICE_TIMEOUT_MS = 5000;

/** The exchange-rate endpoint takes ISO-style three-letter codes only (BTC, ETH…). */
const PRICEABLE_ASSET = /^[A-Z]{3}$/;

function withTimeout<T>(promise: Promise<T>): Promise<T> {
    return Promise.race([
        promise,
        new Promise<T>((_, reject) =>
            setTimeout(
                () => reject(new Error('Price request timed out')),
                PRICE_TIMEOUT_MS,
            ),
        ),
    ]);
}

/**
 * Today's price of each held crypto asset in the file's currency, from the
 * app's own exchange rates. An asset it cannot price, or a request that
 * fails, is left out: the file's last price stands in for it.
 */
export async function fetchCriptanMarketPrices(
    file: CriptanFile,
    today: string,
    fetcher: typeof fetchJson = fetchJson,
): Promise<Record<string, number>> {
    const assets = [...criptanHoldings(file).keys()].filter(
        (asset) => asset !== file.currency && PRICEABLE_ASSET.test(asset),
    );
    const prices = await Promise.all(
        assets.map(async (asset) => {
            const params = new URLSearchParams({
                from: asset,
                to: file.currency,
                amount: String(toMinorUnits(PRICE_UNITS, asset)),
                date: today,
            });

            try {
                const { amount } = await withTimeout(
                    fetcher<{ amount: number | null }>(
                        `/api/exchange-rate?${params}`,
                    ),
                );

                return amount !== null && amount > 0
                    ? ([
                          asset,
                          toMajorUnits(amount, file.currency) / PRICE_UNITS,
                      ] as const)
                    : null;
            } catch {
                return null;
            }
        }),
    );

    return Object.fromEntries(
        prices.filter((price) => price !== null),
    ) as Record<string, number>;
}
