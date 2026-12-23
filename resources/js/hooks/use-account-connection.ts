import { isBankAggregatorProvider } from '@/components/subscription/standard-plan-notice';
import type { SharedData } from '@/types';
import type { Account } from '@/types/account';
import type { BankingConnection } from '@/types/banking';
import { usePage } from '@inertiajs/react';

/** Mirrors `HandleInertiaRequests::BANK_CONNECTION_ISSUES_LIMIT`. */
const ISSUES_LIMIT = 10;

export interface AccountConnection {
    bankName: string;
    /**
     * `unknown` is any connection the shared props say too little about to
     * call it: `bankConnectionIssues` is capped and leaves out what the plan
     * does not sync, so missing from it is no proof of health.
     */
    state: 'action_required' | 'active' | 'unknown';
}

/** The connection behind an account and its state; null for a manual account. */
export function useAccountConnection(
    account: Pick<Account, 'banking_connection_id'>,
): AccountConnection | null {
    const { auth, bankConnectionIssues, bankingConnections } =
        usePage<SharedData>().props;

    if (!account.banking_connection_id) {
        return null;
    }

    const connection = (
        bankingConnections as
            | Pick<
                  BankingConnection,
                  'id' | 'aspsp_name' | 'provider' | 'status'
              >[]
            | undefined
    )?.find(({ id }) => id === account.banking_connection_id);

    if (!connection) {
        return null;
    }

    const issues = bankConnectionIssues ?? [];
    const syncedByPlan =
        auth.hasProPlan &&
        !(
            auth.bankAggregatorLocked &&
            isBankAggregatorProvider(connection.provider)
        );

    let state: AccountConnection['state'] = 'unknown';

    if (
        issues.some(({ id }) => id === connection.id) ||
        (syncedByPlan && connection.status === 'expired')
    ) {
        state = 'action_required';
    } else if (
        syncedByPlan &&
        connection.status === 'active' &&
        issues.length < ISSUES_LIMIT
    ) {
        state = 'active';
    }

    return { bankName: connection.aspsp_name, state };
}
