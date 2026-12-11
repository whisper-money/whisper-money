import {
    brokerBank,
    noTransactions,
    resolveBrokerAccount,
    writeBalanceSeries,
} from '@/lib/broker-imports/broker-accounts';
import {
    type BrokerRunOptions,
    type BrokerRunResult,
} from '@/lib/broker-imports/broker-import';
import {
    CRIPTAN_ACCOUNT_NAME,
    criptanBalancePayload,
    isCriptanBank,
    type CriptanImport,
} from '@/lib/broker-imports/criptan-import';

/**
 * Brings a Criptan file in. Its movements are crypto, not cash, so it makes
 * no transactions: only the investment account (made when chosen) and its
 * balance for every day, the holdings at that day's price, with what had
 * been invested. The balances are rewritten whole each time, so importing
 * the same file again leaves the account as it was.
 */
export async function runCriptanImport(
    broker: CriptanImport,
    options: BrokerRunOptions,
): Promise<BrokerRunResult> {
    const account = await resolveBrokerAccount(
        broker.plan.portfolio,
        options.accounts,
        {
            name: CRIPTAN_ACCOUNT_NAME,
            type: 'investment',
            currencyCode: broker.file.currency,
            bank: brokerBank(options.banks, options.accounts, isCriptanBank),
        },
        (created) => options.onAccountCreated?.('portfolio', created),
    );

    const balances = await writeBalanceSeries('criptan', [
        {
            role: 'portfolio',
            account,
            balances: criptanBalancePayload(broker),
        },
    ]);

    return {
        outcome: noTransactions(),
        balancesFailed: !balances.allWritten,
        balancesSent: balances.sent,
        accounts: { portfolio: account },
    };
}
