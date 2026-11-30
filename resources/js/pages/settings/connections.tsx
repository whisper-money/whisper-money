import { BetaConnectorBadge } from '@/components/open-banking/beta-connector';
import { ConnectAccountDialog } from '@/components/open-banking/connect-account-dialog';
import { ConnectionStatusBadge } from '@/components/open-banking/connection-status-badge';
import { DisconnectDialog } from '@/components/open-banking/disconnect-dialog';
import { usePwaReconnectGate } from '@/components/open-banking/pwa-bank-redirect-notice';
import { UpdateCredentialsDialog } from '@/components/open-banking/update-credentials-dialog';
import {
    isBankAggregatorProvider,
    StandardPlanNotice,
    useBankAggregatorLocked,
} from '@/components/subscription/standard-plan-notice';
import { UpgradeDialog } from '@/components/subscription/upgrade-dialog';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
} from '@/components/ui/card';
import { CreateButton } from '@/components/ui/create-button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Spinner } from '@/components/ui/spinner';
import AppLayout from '@/layouts/app-layout';
import SettingsLayout from '@/layouts/settings/layout';
import {
    canSyncManually,
    isExpiringSoon,
    isFirstSyncRunning,
    isWaitingForBank,
} from '@/lib/banking-connections';
import { CONNECT_PROVIDERS } from '@/lib/connect-providers';
import { getCsrfToken } from '@/lib/csrf';
import { leavePage } from '@/lib/leave-page';
import { reconnect } from '@/routes/open-banking';
import { index as connectionsIndex } from '@/routes/settings/connections';
import type { BreadcrumbItem, SharedData } from '@/types';
import type { BankingConnection } from '@/types/banking';
import { __ } from '@/utils/i18n';
import { Head, router, usePage, usePoll } from '@inertiajs/react';
import {
    AlertCircle,
    ArrowRight,
    Clock,
    KeyRound,
    Lock,
    MoreHorizontal,
    RefreshCw,
    RotateCcw,
    Unplug,
    Wallet,
} from 'lucide-react';
import { type ReactNode, useEffect, useState } from 'react';
import { toast } from 'sonner';

const breadcrumbs: BreadcrumbItem[] = [
    {
        title: 'Connections',
        href: connectionsIndex().url,
    },
];

interface Props {
    connections: BankingConnection[];
}

/** The warning "nothing is broken, but do something" notice under a card. */
function WarningNotice({ children }: { children: ReactNode }) {
    return (
        <Alert variant="warning" className="mt-3">
            <Clock />
            <AlertDescription>{children}</AlertDescription>
        </Alert>
    );
}

/** The same button in the card header, the expiry notice and the error box. */
function ReconnectButton({
    reconnecting,
    onClick,
    variant,
    className,
}: {
    reconnecting: boolean;
    onClick: () => void;
    variant?: 'default' | 'secondary';
    className?: string;
}) {
    return (
        <Button
            size="sm"
            variant={variant}
            className={className}
            disabled={reconnecting}
            onClick={onClick}
        >
            {reconnecting ? (
                <Spinner className="mr-1.5 size-3" />
            ) : (
                <RotateCcw className="mr-1.5 h-3 w-3" />
            )}
            {__('Reconnect')}
        </Button>
    );
}

export default function ConnectionsPage({ connections }: Props) {
    const { auth, flash, subscriptionsEnabled, openBankingEnabled } =
        usePage<SharedData>().props;
    const isSharedAccount = auth?.isSharedAccount ?? false;
    const isFreePlan = subscriptionsEnabled && !auth?.hasProPlan;
    const bankAggregatorLocked = useBankAggregatorLocked();
    const [connectDialogOpen, setConnectDialogOpen] = useState(false);
    const [upgradeDialogOpen, setUpgradeDialogOpen] = useState(false);
    const [disconnectConnection, setDisconnectConnection] =
        useState<BankingConnection | null>(null);
    const [updateCredentialsConnection, setUpdateCredentialsConnection] =
        useState<BankingConnection | null>(null);
    const [reconnectingId, setReconnectingId] = useState<string | null>(null);
    const { requestReconnect, reconnectDialog } = usePwaReconnectGate();

    const hasSyncing = connections.some(isFirstSyncRunning);

    const { start, stop } = usePoll(5000, {}, { autoStart: false });

    useEffect(() => {
        if (flash?.error) {
            toast.error(flash.error);
        }
        if (flash?.success) {
            toast.success(flash.success);
        }
    }, [flash?.error, flash?.success]);

    useEffect(() => {
        if (hasSyncing) {
            start();
        } else {
            stop();
        }
    }, [hasSyncing, start, stop]);

    function handleSync(connection: BankingConnection) {
        router.post(`/settings/connections/${connection.id}/sync`);
    }

    function handleReconnect(connection: BankingConnection) {
        requestReconnect({
            bankName: connection.aspsp_name,
            browserUrl: reconnect.url(connection.id),
            beta: connection.is_beta,
            reconnectHere: () => startReconnect(connection),
        });
    }

    async function startReconnect(connection: BankingConnection) {
        setReconnectingId(connection.id);
        try {
            const response = await fetch(
                `/open-banking/connections/${connection.id}/reauthorize`,
                {
                    method: 'POST',
                    headers: {
                        'Content-Type': 'application/json',
                        Accept: 'application/json',
                        'X-XSRF-TOKEN': getCsrfToken(),
                    },
                },
            );

            if (!response.ok) {
                const data = await response.json().catch(() => ({}));

                if (typeof data.redirect === 'string') {
                    leavePage(data.redirect);
                    return;
                }

                throw new Error(
                    data.error || __('Failed to start re-authorization.'),
                );
            }

            const data = await response.json();
            leavePage(data.redirect_url);
        } catch (e) {
            toast.error(
                e instanceof Error
                    ? e.message
                    : __('Failed to reconnect. Please try again.'),
            );
            setReconnectingId(null);
        }
    }

    function isApiKeyProvider(connection: BankingConnection): boolean {
        return CONNECT_PROVIDERS.some(
            (provider) => provider.providerKey === connection.provider,
        );
    }

    function hasAuthError(connection: BankingConnection): boolean {
        return (
            connection.status === 'error' &&
            isApiKeyProvider(connection) &&
            (connection.error_message?.includes('Authentication failed') ??
                false)
        );
    }

    function isEnableBankingAuthError(connection: BankingConnection): boolean {
        return (
            connection.status === 'error' &&
            connection.provider === 'enablebanking' &&
            (connection.error_message?.includes('Authentication failed') ??
                false)
        );
    }

    /**
     * A pending connection that already has accounts is a re-authorization
     * the user left at the bank. No callback ever comes for it, so the way
     * out is starting the authorization again.
     */
    function isAbandonedReauthorization(
        connection: BankingConnection,
    ): boolean {
        return connection.status === 'pending' && connection.accounts_count > 0;
    }

    /**
     * A bank connected before moving onto the latam plan: the server neither
     * syncs nor reconnects it, so neither is offered here.
     */
    function isLockedByPlan(connection: BankingConnection): boolean {
        return (
            bankAggregatorLocked &&
            isBankAggregatorProvider(connection.provider)
        );
    }

    /**
     * A locked bank that was syncing until the plan changed. Its own status
     * ("Active", an old error) no longer means anything, so the plan is what
     * the card shows.
     */
    function isStoppedByPlan(connection: BankingConnection): boolean {
        return (
            isLockedByPlan(connection) &&
            ['active', 'error', 'expired'].includes(connection.status)
        );
    }

    function canSync(connection: BankingConnection): boolean {
        if (isLockedByPlan(connection)) {
            return false;
        }

        return (
            (connection.status === 'active' && canSyncManually(connection)) ||
            (connection.status === 'error' &&
                !isEnableBankingAuthError(connection))
        );
    }

    function canReconnect(connection: BankingConnection): boolean {
        return (
            isBankAggregatorProvider(connection.provider) &&
            !isLockedByPlan(connection) &&
            (connection.status === 'expired' ||
                isAbandonedReauthorization(connection) ||
                isExpiringSoon(connection) ||
                isEnableBankingAuthError(connection))
        );
    }

    function canManageAccounts(connection: BankingConnection): boolean {
        return (
            connection.provider === 'enablebanking' &&
            ['active', 'expired', 'error'].includes(connection.status)
        );
    }

    function formatDate(dateString: string | null): string {
        if (!dateString) return __('Never');
        return new Date(dateString).toLocaleDateString(undefined, {
            year: 'numeric',
            month: 'short',
            day: 'numeric',
            hour: '2-digit',
            minute: '2-digit',
        });
    }

    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Connections')} />

            <SettingsLayout>
                <div className="space-y-6">
                    <div className="flex items-center justify-between gap-4">
                        <div>
                            <h3 className="text-lg font-medium">
                                {openBankingEnabled
                                    ? __('Bank Connections')
                                    : __('Connections')}
                            </h3>
                            <p className="text-sm text-muted-foreground">
                                {openBankingEnabled
                                    ? __(
                                          'Manage your connected bank accounts for automatic transaction syncing.',
                                      )
                                    : __(
                                          'Manage your connected accounts for automatic transaction syncing.',
                                      )}
                            </p>
                        </div>
                        <CreateButton
                            onClick={() =>
                                isFreePlan
                                    ? setUpgradeDialogOpen(true)
                                    : setConnectDialogOpen(true)
                            }
                            disabled={isSharedAccount}
                        >
                            {openBankingEnabled
                                ? __('Connect Bank')
                                : __('Connect account')}
                        </CreateButton>
                    </div>

                    {bankAggregatorLocked && openBankingEnabled && (
                        <StandardPlanNotice
                            message={__(
                                'Bank connections are available on the standard plan. Brokers, exchanges and Wise are included in yours.',
                            )}
                        />
                    )}

                    {connections.length === 0 ? (
                        <Card>
                            <CardContent className="flex flex-col items-center justify-center py-12">
                                <p className="text-sm text-muted-foreground">
                                    {openBankingEnabled
                                        ? __(
                                              'No bank connections yet. Connect a bank to automatically sync your transactions.',
                                          )
                                        : __(
                                              'No connections yet. Connect a broker or an exchange to automatically sync your balances.',
                                          )}
                                </p>
                            </CardContent>
                        </Card>
                    ) : (
                        <div className="space-y-3">
                            {connections.map((connection) => (
                                <Card key={connection.id}>
                                    <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
                                        <div className="space-y-1">
                                            <CardTitle className="flex flex-wrap items-center gap-2 text-base">
                                                {connection.aspsp_name}
                                                {connection.is_beta && (
                                                    <BetaConnectorBadge />
                                                )}
                                            </CardTitle>
                                            <CardDescription>
                                                {connection.aspsp_country}{' '}
                                                &middot;{' '}
                                                {connection.accounts_count}{' '}
                                                {connection.accounts_count === 1
                                                    ? __('account')
                                                    : __('accounts')}
                                            </CardDescription>
                                        </div>
                                        <div className="flex items-center gap-2">
                                            {isStoppedByPlan(connection) ? (
                                                <Badge
                                                    variant="outline"
                                                    className="gap-1"
                                                >
                                                    <Lock className="size-3" />
                                                    {__('Standard plan')}
                                                </Badge>
                                            ) : (
                                                <ConnectionStatusBadge
                                                    connection={connection}
                                                />
                                            )}
                                            {(connection.status === 'expired' ||
                                                isAbandonedReauthorization(
                                                    connection,
                                                )) &&
                                                canReconnect(connection) && (
                                                    <ReconnectButton
                                                        reconnecting={
                                                            reconnectingId ===
                                                            connection.id
                                                        }
                                                        onClick={() =>
                                                            handleReconnect(
                                                                connection,
                                                            )
                                                        }
                                                    />
                                                )}
                                            <DropdownMenu>
                                                <DropdownMenuTrigger asChild>
                                                    <Button
                                                        variant="ghost"
                                                        size="icon"
                                                    >
                                                        <MoreHorizontal className="h-4 w-4" />
                                                    </Button>
                                                </DropdownMenuTrigger>
                                                <DropdownMenuContent align="end">
                                                    {connection.status ===
                                                        'awaiting_mapping' && (
                                                        <DropdownMenuItem
                                                            onClick={() =>
                                                                router.visit(
                                                                    `/open-banking/connections/${connection.id}/map-accounts`,
                                                                )
                                                            }
                                                        >
                                                            <ArrowRight className="mr-2 h-4 w-4" />
                                                            {__('Map Accounts')}
                                                        </DropdownMenuItem>
                                                    )}
                                                    {canManageAccounts(
                                                        connection,
                                                    ) && (
                                                        <DropdownMenuItem
                                                            onClick={() =>
                                                                router.visit(
                                                                    `/open-banking/connections/${connection.id}/accounts`,
                                                                )
                                                            }
                                                        >
                                                            <Wallet className="mr-2 h-4 w-4" />
                                                            {__(
                                                                'Manage Accounts',
                                                            )}
                                                        </DropdownMenuItem>
                                                    )}
                                                    {hasAuthError(
                                                        connection,
                                                    ) && (
                                                        <DropdownMenuItem
                                                            onClick={() =>
                                                                setUpdateCredentialsConnection(
                                                                    connection,
                                                                )
                                                            }
                                                        >
                                                            <KeyRound className="mr-2 h-4 w-4" />
                                                            {__(
                                                                'Update Credentials',
                                                            )}
                                                        </DropdownMenuItem>
                                                    )}
                                                    {canReconnect(
                                                        connection,
                                                    ) && (
                                                        <DropdownMenuItem
                                                            onClick={() =>
                                                                handleReconnect(
                                                                    connection,
                                                                )
                                                            }
                                                            disabled={
                                                                reconnectingId ===
                                                                connection.id
                                                            }
                                                        >
                                                            <RotateCcw className="mr-2 h-4 w-4" />
                                                            {__('Reconnect')}
                                                        </DropdownMenuItem>
                                                    )}
                                                    {canSync(connection) && (
                                                        <DropdownMenuItem
                                                            onClick={() =>
                                                                handleSync(
                                                                    connection,
                                                                )
                                                            }
                                                        >
                                                            <RefreshCw className="mr-2 h-4 w-4" />
                                                            {connection.status ===
                                                            'error'
                                                                ? __('Retry')
                                                                : __(
                                                                      'Sync Now',
                                                                  )}
                                                        </DropdownMenuItem>
                                                    )}
                                                    <DropdownMenuItem
                                                        onClick={() =>
                                                            setDisconnectConnection(
                                                                connection,
                                                            )
                                                        }
                                                        className="text-destructive"
                                                    >
                                                        <Unplug className="mr-2 h-4 w-4" />
                                                        {__('Disconnect')}
                                                    </DropdownMenuItem>
                                                </DropdownMenuContent>
                                            </DropdownMenu>
                                        </div>
                                    </CardHeader>
                                    <CardContent>
                                        <div className="flex gap-6 text-sm text-muted-foreground">
                                            {connection.status ===
                                            'awaiting_mapping' ? (
                                                <span>
                                                    {__(
                                                        'Accounts need to be mapped before syncing can begin.',
                                                    )}
                                                </span>
                                            ) : isFirstSyncRunning(
                                                  connection,
                                              ) ? (
                                                <span className="flex items-center gap-1.5">
                                                    <Spinner className="size-3" />
                                                    {[
                                                        'indexacapital',
                                                        'interactivebrokers',
                                                    ].includes(
                                                        connection.provider,
                                                    )
                                                        ? __(
                                                              'Syncing balances…',
                                                          )
                                                        : __(
                                                              'Syncing transactions and balances…',
                                                          )}
                                                </span>
                                            ) : isWaitingForBank(
                                                  connection,
                                              ) ? null : (
                                                <span>
                                                    {__('Last synced')}:{' '}
                                                    {formatDate(
                                                        connection.last_synced_at,
                                                    )}
                                                </span>
                                            )}
                                            {connection.valid_until && (
                                                <span>
                                                    {__('Expires')}:{' '}
                                                    {formatDate(
                                                        connection.valid_until,
                                                    )}
                                                </span>
                                            )}
                                        </div>
                                        {isWaitingForBank(connection) && (
                                            <WarningNotice>
                                                <p>
                                                    {__(
                                                        'Your bank limits how often we can fetch your data. We will retry automatically.',
                                                    )}
                                                </p>
                                                {connection.next_sync_attempt_at && (
                                                    <p>
                                                        {__('Next attempt')}:{' '}
                                                        {formatDate(
                                                            connection.next_sync_attempt_at,
                                                        )}
                                                    </p>
                                                )}
                                            </WarningNotice>
                                        )}
                                        {isStoppedByPlan(connection) && (
                                            <div className="mt-3">
                                                <StandardPlanNotice
                                                    message={__(
                                                        'This bank no longer syncs: bank connections are available on the standard plan.',
                                                    )}
                                                />
                                            </div>
                                        )}
                                        {isExpiringSoon(connection) &&
                                            !isLockedByPlan(connection) && (
                                                <WarningNotice>
                                                    <p>
                                                        {__(
                                                            'Your bank only grants access for a limited time, and this permission runs out shortly. Renew it now and your transactions keep arriving without a gap.',
                                                        )}
                                                    </p>
                                                    <ReconnectButton
                                                        variant="secondary"
                                                        className="h-7 text-xs"
                                                        reconnecting={
                                                            reconnectingId ===
                                                            connection.id
                                                        }
                                                        onClick={() =>
                                                            handleReconnect(
                                                                connection,
                                                            )
                                                        }
                                                    />
                                                </WarningNotice>
                                            )}
                                        {connection.status === 'error' &&
                                            !isLockedByPlan(connection) && (
                                                <div className="mt-3 rounded-lg border border-destructive/30 bg-destructive/10 p-3">
                                                    <div className="flex items-start gap-2">
                                                        <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-destructive" />
                                                        <div className="space-y-2">
                                                            <p className="text-sm text-destructive">
                                                                {connection.error_message ??
                                                                    __(
                                                                        'An unexpected error occurred during sync.',
                                                                    )}
                                                            </p>
                                                            {connection.is_beta && (
                                                                <p className="text-sm text-muted-foreground">
                                                                    {__(
                                                                        'This bank is still in beta: its connection fails more often than others. Retrying usually helps.',
                                                                    )}
                                                                </p>
                                                            )}
                                                            <div className="flex flex-wrap items-center gap-3">
                                                                {hasAuthError(
                                                                    connection,
                                                                ) && (
                                                                    <Button
                                                                        variant="secondary"
                                                                        size="sm"
                                                                        className="h-7 text-xs"
                                                                        onClick={() =>
                                                                            setUpdateCredentialsConnection(
                                                                                connection,
                                                                            )
                                                                        }
                                                                    >
                                                                        <KeyRound className="mr-1.5 h-3 w-3" />
                                                                        {__(
                                                                            'Update Credentials',
                                                                        )}
                                                                    </Button>
                                                                )}
                                                                {isEnableBankingAuthError(
                                                                    connection,
                                                                ) ? (
                                                                    <ReconnectButton
                                                                        variant="secondary"
                                                                        className="h-7 text-xs"
                                                                        reconnecting={
                                                                            reconnectingId ===
                                                                            connection.id
                                                                        }
                                                                        onClick={() =>
                                                                            handleReconnect(
                                                                                connection,
                                                                            )
                                                                        }
                                                                    />
                                                                ) : (
                                                                    <Button
                                                                        variant="secondary"
                                                                        size="sm"
                                                                        className="h-7 text-xs"
                                                                        onClick={() =>
                                                                            handleSync(
                                                                                connection,
                                                                            )
                                                                        }
                                                                    >
                                                                        <RefreshCw className="mr-1.5 h-3 w-3" />
                                                                        {__(
                                                                            'Retry',
                                                                        )}
                                                                    </Button>
                                                                )}
                                                                <a
                                                                    href="https://discord.gg/m8hUhx6D9D"
                                                                    target="_blank"
                                                                    rel="noopener noreferrer"
                                                                    className="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground"
                                                                >
                                                                    {__(
                                                                        'Need help? Join our Discord',
                                                                    )}
                                                                </a>
                                                            </div>
                                                        </div>
                                                    </div>
                                                </div>
                                            )}
                                    </CardContent>
                                </Card>
                            ))}
                        </div>
                    )}
                </div>

                <ConnectAccountDialog
                    open={connectDialogOpen}
                    onOpenChange={setConnectDialogOpen}
                    connections={connections}
                />

                <UpgradeDialog
                    open={upgradeDialogOpen}
                    onOpenChange={setUpgradeDialogOpen}
                    source="connections"
                />

                {disconnectConnection && (
                    <DisconnectDialog
                        connection={disconnectConnection}
                        open={!!disconnectConnection}
                        onOpenChange={(open) => {
                            if (!open) setDisconnectConnection(null);
                        }}
                    />
                )}

                {updateCredentialsConnection && (
                    <UpdateCredentialsDialog
                        connection={updateCredentialsConnection}
                        open={!!updateCredentialsConnection}
                        onOpenChange={(open) => {
                            if (!open) setUpdateCredentialsConnection(null);
                        }}
                    />
                )}

                {reconnectDialog}
            </SettingsLayout>
        </AppLayout>
    );
}
