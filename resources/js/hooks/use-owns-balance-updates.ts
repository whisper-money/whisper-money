import { type Account } from '@/types/account';
import { useMemo } from 'react';

type BalanceAccount = Pick<Account, 'type' | 'banking_connection_id'>;
type IdentifiedBalanceAccount = BalanceAccount & Pick<Account, 'id'>;

/**
 * Whether an account of this type has a balance at all. A credit card has a
 * limit and what is in use of it instead. Mirrors AccountType::has_balance()
 * on the server.
 */
export function accountHasBalance(account: Pick<Account, 'type'>): boolean {
    return account.type !== 'credit_card';
}

/**
 * Whether a transaction may move this account's balance. A connected
 * account's balance is the bank's to report, and a credit card has a limit
 * and what is in use of it, never a balance. Mirrors
 * owned_amount() in rust/src/services/manual_balance.rs.
 */
export function ownsBalanceUpdates(account: BalanceAccount): boolean {
    return !account.banking_connection_id && accountHasBalance(account);
}

/**
 * The ids of the accounts among $accounts whose balance a transaction may
 * move, for the delete flows that offer to update it.
 */
export function useBalanceOwningAccountIds(
    accounts: IdentifiedBalanceAccount[],
): Set<string> {
    return useMemo(
        () =>
            new Set(
                accounts
                    .filter((account) => ownsBalanceUpdates(account))
                    .map((account) => account.id),
            ),
        [accounts],
    );
}
