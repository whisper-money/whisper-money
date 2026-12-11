import { ownsBalanceUpdates } from '@/hooks/use-owns-balance-updates';
import {
    brokerBank,
    isBankConnected,
    noTransactions,
    resolveBrokerAccount,
    writeBalanceSeries,
} from '@/lib/broker-imports/broker-accounts';
import {
    type BrokerRunOptions,
    type BrokerRunResult,
} from '@/lib/broker-imports/broker-import';
import {
    myInvestorFundAccountName,
    myInvestorFundPayload,
    type MyInvestorFundImport,
} from '@/lib/broker-imports/myinvestor-fund-import';
import {
    isMyInvestorBank,
    MYINVESTOR_PORTFOLIO_NAME,
    myInvestorCashBalancePayload,
    myInvestorCashName,
    myInvestorCurrency,
    myInvestorPortfolioPayload,
    type MyInvestorCashImport,
    type MyInvestorSecuritiesImport,
} from '@/lib/broker-imports/myinvestor-import';
import { importTransactions } from '@/lib/transaction-import';

/**
 * Brings a MyInvestor current-account file in: makes the savings account
 * when chosen, the movements as transactions on it (categorised by the
 * user's rules, each with the id made from what it says), then its balance
 * for every day. An account connected to the bank already gets both from
 * the sync, so the file brings it nothing.
 */
export async function runMyInvestorCashImport(
    broker: MyInvestorCashImport,
    options: BrokerRunOptions,
): Promise<BrokerRunResult> {
    const { file, plan, today } = broker;
    const account = await resolveBrokerAccount(
        plan.cash,
        options.accounts,
        {
            name: myInvestorCashName(file),
            type: 'savings',
            currencyCode: myInvestorCurrency(file),
            bank: brokerBank(options.banks, options.accounts, isMyInvestorBank),
        },
        (created) => options.onAccountCreated?.('cash', created),
    );

    if (isBankConnected(account)) {
        return {
            outcome: noTransactions(),
            balancesFailed: false,
            accounts: { cash: account },
            balancesSent: 0,
        };
    }

    const outcome = await importTransactions({
        account,
        rows: options.rows,
        categories: options.categories,
        accounts: options.accounts,
        banks: options.banks,
        automationRules: options.automationRules,
        onProgress: options.onProgress,
        writeRowBalances: false,
    });

    const balances =
        outcome.successCount === 0 || !ownsBalanceUpdates(account)
            ? { allWritten: true, sent: 0 }
            : await writeBalanceSeries('myinvestor_cash', [
                  {
                      role: 'cash',
                      account,
                      balances: myInvestorCashBalancePayload(
                          file,
                          plan.balanceToday,
                          today,
                      ),
                  },
              ]);

    return {
        outcome,
        balancesFailed: !balances.allWritten,
        balancesSent: balances.sent,
        accounts: { cash: account },
    };
}

/**
 * Brings a MyInvestor securities file in. It holds no cash, so it makes no
 * transactions: only the portfolio account (made when chosen) and its
 * balance for every day, worth what had been invested and, today, what the
 * user typed.
 */
export async function runMyInvestorSecuritiesImport(
    broker: MyInvestorSecuritiesImport,
    options: BrokerRunOptions,
): Promise<BrokerRunResult> {
    const { file, plan, today } = broker;
    const account = await resolveBrokerAccount(
        plan.portfolio,
        options.accounts,
        {
            name: MYINVESTOR_PORTFOLIO_NAME,
            type: 'investment',
            currencyCode: myInvestorCurrency(file),
            bank: brokerBank(options.banks, options.accounts, isMyInvestorBank),
        },
        (created) => options.onAccountCreated?.('portfolio', created),
    );

    const balances = await writeBalanceSeries('myinvestor_securities', [
        {
            role: 'portfolio',
            account,
            balances: myInvestorPortfolioPayload(
                file,
                plan.currentValue,
                today,
            ),
        },
    ]);

    return {
        outcome: noTransactions(),
        balancesFailed: !balances.allWritten,
        balancesSent: balances.sent,
        accounts: { portfolio: account },
    };
}

/**
 * Brings a MyInvestor fund's gains file in. It holds no cash, so it makes
 * no transactions: only the fund's account (made when chosen, named after
 * the fund) and its balance for every day, worth what had been invested
 * and, today, what the lots are worth.
 */
export async function runMyInvestorFundImport(
    broker: MyInvestorFundImport,
    options: BrokerRunOptions,
): Promise<BrokerRunResult> {
    const { file, plan } = broker;
    const account = await resolveBrokerAccount(
        plan.portfolio,
        options.accounts,
        {
            name: myInvestorFundAccountName(plan.fund),
            type: 'investment',
            currencyCode: file.currency,
            bank: brokerBank(options.banks, options.accounts, isMyInvestorBank),
        },
        (created) => options.onAccountCreated?.('portfolio', created),
    );

    const balances = await writeBalanceSeries('myinvestor_fund', [
        {
            role: 'portfolio',
            account,
            balances: myInvestorFundPayload(broker),
        },
    ]);

    return {
        outcome: noTransactions(),
        balancesFailed: !balances.allWritten,
        balancesSent: balances.sent,
        accounts: { portfolio: account },
    };
}
