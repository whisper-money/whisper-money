import {
    choiceOf,
    chosenAccountId,
    investedBalancePayload,
    type AccountChoice,
} from '@/lib/broker-imports/broker-accounts';
import {
    isIsin,
    type MyInvestorFundFile,
} from '@/lib/broker-imports/myinvestor-fund';
import { MYINVESTOR_CASH_NAME } from '@/lib/broker-imports/myinvestor-import';
import {
    type BrokerLink,
    type BrokerLinkConfig,
    type Trade,
} from '@/lib/broker-imports/types';
import { type BulkBalance } from '@/lib/transaction-import';

/*
 * A MyInvestor fund's "Plusvalías y minusvalías" export: one investment
 * account per fund, which keeps what was invested day by day and, today,
 * what the lots are worth.
 */

/** What the user decided on the fund step. */
export interface MyInvestorFundPlan {
    portfolio: AccountChoice;
    /** The fund's ISIN, from the file name, or the name the user typed when it has none. */
    fund: string;
    /** What the fund is worth today, in minor units: the file's, unless the user changed it. */
    currentValue: number | null;
}

/** A fund file as the drawer holds it between steps. */
export interface MyInvestorFundImport {
    kind: 'myinvestor_fund';
    file: MyInvestorFundFile;
    today: string;
    plan: MyInvestorFundPlan;
    /** The import of this fund remembered from last time, when there is one. */
    memory?: BrokerLink | null;
    /**
     * An account this fund was imported into before, whose figures this file
     * does not continue (another holder's file, most likely), so the file
     * does not go there unless the user picks it.
     */
    otherHolderLink?: BrokerLink | null;
}

/** "MyInvestor · ES0165185010": the name a fund's new account gets. */
export function myInvestorFundAccountName(fund: string): string {
    return `${MYINVESTOR_CASH_NAME} · ${fund.trim()}`;
}

/** The lots as buys, for the invested series and the preview. */
export function fundLotTrades(file: MyInvestorFundFile, fund: string): Trade[] {
    return file.lots.map((lot, index) => ({
        date: lot.date,
        side: 'buy',
        symbol: file.isin ?? fund,
        name: fund,
        assetClass: 'FUND',
        shares: 0,
        amount: lot.invested,
        currency: file.currency,
        externalId: `myinvestor-fund-${lot.date}-${index}`,
        isTransfer: false,
    }));
}

/** What the lots cost, in minor units. */
export function fundInvested(file: MyInvestorFundFile): number {
    return file.lots.reduce((sum, lot) => sum + lot.invested, 0);
}

/** What the lots are worth on the day the file was downloaded, in minor units. */
export function fundMarketValue(file: MyInvestorFundFile): number {
    return file.lots.reduce((sum, lot) => sum + lot.marketValue, 0);
}

/** What the lots had cost by the end of a day, in minor units. */
function fundInvestedOn(file: MyInvestorFundFile, day: string): number {
    return file.lots
        .filter((lot) => lot.date <= day)
        .reduce((sum, lot) => sum + lot.invested, 0);
}

/**
 * Whether a file continues what an earlier import of the same fund left: the
 * lots it has up to that import's day cost what had been invested then. A
 * file of another holder of the fund does not, and neither does one after a
 * redemption, which takes cost out of the oldest lots.
 */
export function fundFileContinues(
    file: MyInvestorFundFile,
    config: BrokerLinkConfig,
): boolean {
    const day = config.lastValueDate ?? null;
    const invested = config.lastInvestedMinor ?? null;

    return (
        day === null ||
        invested === null ||
        fundInvestedOn(file, day) === invested
    );
}

/** Where a fund goes before the user changes anything: a new account, worth the file's value. */
export function defaultMyInvestorFundPlan(
    file: MyInvestorFundFile,
): MyInvestorFundPlan {
    return {
        portfolio: choiceOf(undefined),
        fund: file.isin ?? '',
        currentValue: fundMarketValue(file),
    };
}

/** The ISIN the plan names, to remember the fund by: null for a typed name. */
export function myInvestorFundIsin(
    broker: MyInvestorFundImport,
): string | null {
    const fund = broker.plan.fund.trim().toUpperCase();

    return broker.file.isin ?? (isIsin(fund) ? fund : null);
}

/**
 * The day of the import this one goes on from: the last one into the same
 * account, when the file continues its lots. Null otherwise.
 */
export function fundContinuesFrom(broker: MyInvestorFundImport): string | null {
    const memory = broker.memory ?? null;

    if (
        memory === null ||
        memory.accountId !== chosenAccountId(broker.plan.portfolio) ||
        !fundFileContinues(broker.file, memory.config)
    ) {
        return null;
    }

    return memory.config.lastValueDate ?? null;
}

/**
 * One balance per day on the fund's account: what had been invested, and
 * today what the fund is worth. Going on from an earlier import of the same
 * lots, the days up to it keep the balances it wrote (the fund's value on
 * those days included) and only the days since are written.
 */
export function myInvestorFundPayload(
    broker: MyInvestorFundImport,
): BulkBalance[] {
    const { file, plan, today } = broker;
    const continuesFrom = fundContinuesFrom(broker);
    const balances = investedBalancePayload(
        fundLotTrades(file, plan.fund),
        plan.currentValue,
        today,
    );

    return continuesFrom === null
        ? balances
        : balances.filter(
              (balance) =>
                  balance.balance_date > continuesFrom ||
                  balance.balance_date === today,
          );
}
