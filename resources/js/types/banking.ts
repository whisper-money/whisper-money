import { UUID } from './uuid';

/** Why a connection stopped syncing until its owner acts. */
export type BankingConnectionActionReason =
    'consent_expired' | 'auth_failed' | 'sync_failing' | 'bank_rejecting';

/** What the owner does about it: renew the consent, or paste new API credentials. */
export type BankingConnectionUserAction = 'reconnect' | 'update_credentials';

export interface BankingConnection {
    id: UUID;
    provider: string;
    aspsp_name: string;
    aspsp_country: string;
    /** Whether the bank is on our curated beta list (`banking.beta_banks`). */
    is_beta?: boolean;
    status:
        | 'pending'
        | 'awaiting_mapping'
        | 'active'
        | 'expired'
        | 'revoked'
        | 'error';
    valid_until: string | null;
    last_synced_at: string | null;
    error_message: string | null;
    accounts_count: number;
    has_pending_accounts?: boolean;
    next_sync_attempt_at?: string | null;
    can_sync_manually?: boolean;
    /**
     * Whether the connection stopped syncing until the user acts. The single
     * source of truth for every "needs you" signal on the connections page;
     * only present on its payload.
     */
    requires_action?: boolean;
    action_reason?: BankingConnectionActionReason | null;
    required_action?: BankingConnectionUserAction | null;
    created_at: string;
    updated_at: string;
}

export interface PendingBankAccount {
    uid: string;
    currency: string;
    name?: string;
    account_id?: {
        iban?: string;
    };
}

export interface DiscoveredBankAccount {
    uid: string;
    name: string | null;
    currency: string | null;
    iban: string | null;
}

export interface EnableBankingInstitution {
    name: string;
    country: string;
    logo: string | null;
    maximum_consent_validity: number | null;
    /** Whether the bank is on our curated beta list (`banking.beta_banks`).
     *  Our native integrations carry their own `betaUntil` instead. */
    beta?: boolean;
}
