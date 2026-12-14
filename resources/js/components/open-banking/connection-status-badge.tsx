import { Badge } from '@/components/ui/badge';
import { Spinner } from '@/components/ui/spinner';
import { isExpiringSoon, isWaitingForBank } from '@/lib/banking-connections';
import type { BankingConnection } from '@/types/banking';
import { __ } from '@/utils/i18n';

const statusConfig: Record<
    BankingConnection['status'],
    {
        label: string;
        variant: 'secondary' | 'outline' | 'success' | 'warning';
        className?: string;
    }
> = {
    active: {
        label: 'Active',
        variant: 'success',
    },
    awaiting_mapping: {
        label: 'Setup Required',
        variant: 'warning',
    },
    pending: {
        label: 'Pending',
        variant: 'secondary',
    },
    expired: {
        label: 'Expired',
        variant: 'outline',
        className: 'dark:text-muted-foreground',
    },
    revoked: {
        label: 'Revoked',
        variant: 'outline',
        className: 'dark:text-muted-foreground',
    },
    error: { label: 'Retrying', variant: 'secondary' },
};

export function ConnectionStatusBadge({
    connection,
}: {
    connection: BankingConnection;
}) {
    const { status, last_synced_at: lastSyncedAt } = connection;

    // Every reason a connection needs its owner reads the same, so the user
    // learns one signal rather than one per failure mode.
    if (connection.requires_action) {
        return <Badge variant="warning">{__('Action required')}</Badge>;
    }

    // An error the scheduled retries are still working on is ours to fix, not
    // the user's: no alarm.
    if (status === 'error') {
        return <Badge variant="secondary">{__('Retrying')}</Badge>;
    }

    if (isWaitingForBank(connection)) {
        return <Badge variant="warning">{__('Waiting for the bank')}</Badge>;
    }

    if (isExpiringSoon(connection)) {
        return <Badge variant="warning">{__('Expiring soon')}</Badge>;
    }

    if (status === 'active' && !lastSyncedAt) {
        return (
            <Badge variant="secondary">
                <Spinner className="size-3" />
                {__('Syncing')}
            </Badge>
        );
    }

    const config = statusConfig[status];

    return (
        <Badge variant={config.variant} className={config.className}>
            {__(config.label)}
        </Badge>
    );
}
