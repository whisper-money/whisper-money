import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    type AccountConnection,
    useAccountConnection,
} from '@/hooks/use-account-connection';
import { index as connectionsIndex } from '@/routes/settings/connections';
import type { Account } from '@/types/account';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import { Link2, TriangleAlertIcon } from 'lucide-react';

const stateBadges: Record<
    AccountConnection['state'],
    { label: string; variant: 'success' | 'warning' | 'secondary' } | null
> = {
    action_required: { label: 'Action required', variant: 'warning' },
    active: { label: 'Active', variant: 'success' },
    retrying: { label: 'Retrying', variant: 'secondary' },
    not_syncing: { label: 'Not syncing', variant: 'secondary' },
    unknown: null,
};

interface AccountConnectionProps {
    account: Pick<Account, 'banking_connection_id'>;
}

/**
 * The accounts list's sign that an account's bank stopped syncing until the
 * user acts. Nothing otherwise, so a healthy list stays quiet.
 */
export function AccountConnectionWarning({ account }: AccountConnectionProps) {
    const connection = useAccountConnection(account);

    if (connection?.state !== 'action_required') {
        return null;
    }

    return (
        <Button
            asChild
            variant="ghost"
            className="text-warning hover:bg-warning/10 hover:text-warning"
        >
            <Link href={connectionsIndex.url()}>
                <TriangleAlertIcon />
                {__('Action required')}{' '}
                <span className="sr-only">{connection.bankName}</span>
            </Link>
        </Button>
    );
}

/** Which connection feeds the account, its state and the way to it. */
export function AccountConnectionStatus({ account }: AccountConnectionProps) {
    const connection = useAccountConnection(account);

    if (!connection) {
        return null;
    }

    const badge = stateBadges[connection.state];
    const needsAction = connection.state === 'action_required';

    return (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-sm text-muted-foreground">
            <span className="flex min-w-0 items-center gap-2">
                <Link2 className="size-4 shrink-0" />
                {__('Connected to :bank', { bank: connection.bankName })}
            </span>
            {badge && <Badge variant={badge.variant}>{__(badge.label)}</Badge>}
            <Button
                asChild
                size="sm"
                variant={needsAction ? 'outline' : 'link'}
                className={needsAction ? 'text-foreground' : 'px-0'}
            >
                <Link href={connectionsIndex.url()}>
                    {needsAction
                        ? __('Review connections')
                        : `${__('View connections')} →`}
                </Link>
            </Button>
        </div>
    );
}
