import { isBankAggregatorProvider } from '@/components/subscription/standard-plan-notice';
import type { Auth, BankConnectionIssue, SharedData } from '@/types';
import type { Account } from '@/types/account';
import { usePage } from '@inertiajs/react';

/**
 * Mirrors `BANK_CONNECTION_ISSUES_LIMIT` in
 * rust/src/http/middleware/shared_collections.rs.
 */
const ISSUES_LIMIT = 10;

export interface AccountConnection {
    bankName: string;
    /**
     * `unknown` is any connection the shared props say too little about to
     * call it: `bankConnectionIssues` is capped and leaves out what the plan
     * does not sync, so missing from it is no proof of health.
     */
    state:
        'action_required' | 'active' | 'retrying' | 'not_syncing' | 'unknown';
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

    const connection = bankingConnections?.find(
        ({ id }) => id === account.banking_connection_id,
    );

    if (!connection) {
        return null;
    }

    return {
        bankName: connection.aspsp_name,
        state: connectionState(connection, bankConnectionIssues ?? [], auth),
    };
}

function connectionState(
    connection: SharedData['bankingConnections'][number],
    issues: BankConnectionIssue[],
    auth: Auth,
): AccountConnection['state'] {
    if (issues.some(({ id }) => id === connection.id)) {
        return 'action_required';
    }

    const lockedByPlan =
        !auth.hasProPlan ||
        (auth.bankAggregatorLocked &&
            isBankAggregatorProvider(connection.provider));

    if (lockedByPlan) {
        return 'not_syncing';
    }

    if (connection.status === 'expired') {
        return 'action_required';
    }

    if (issues.length >= ISSUES_LIMIT) {
        return 'unknown';
    }

    if (connection.status === 'error') {
        return 'retrying';
    }

    return connection.status === 'active' ? 'active' : 'unknown';
}
