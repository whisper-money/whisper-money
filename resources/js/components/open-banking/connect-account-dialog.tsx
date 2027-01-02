import { BankLogo } from '@/components/bank-logo';
import { IntegrationRequestsDrawer } from '@/components/integration-requests/lazy-integration-requests-drawer';
import {
    BetaConnectorBadge,
    BetaConnectorNotice,
} from '@/components/open-banking/beta-connector';
import { usePwaConnectNotice } from '@/components/open-banking/pwa-bank-redirect-notice';
import { ReplaceConnectionWarning } from '@/components/open-banking/replace-connection-warning';
import {
    StandardPlanNotice,
    useBankAggregatorLocked,
} from '@/components/subscription/standard-plan-notice';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { useConnectCountries, useConnectFlow } from '@/hooks/use-connect-flow';
import {
    connectProviderForBank,
    ProviderCredentialFields,
} from '@/lib/connect-providers';
import type { SharedData } from '@/types';
import type { BankingConnection } from '@/types/banking';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { Lock } from 'lucide-react';
import { useEffect, useState } from 'react';

interface ConnectAccountDialogProps {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    connections?: BankingConnection[];
}

export function ConnectAccountDialog({
    open,
    onOpenChange,
    connections = [],
}: ConnectAccountDialogProps) {
    const {
        step,
        setStep,
        country,
        setCountry,
        filteredInstitutions,
        searchQuery,
        setSearchQuery,
        selectedBank,
        setSelectedBank,
        isLoading,
        isSubmitting,
        error,
        credentials,
        setCredential,
        provider,
        connectedBankNames,
        isAlreadyConnected,
        existingConnection,
        acknowledgedReplace,
        setAcknowledgedReplace,
        canSubmit,
        fetchInstitutions,
        handleAuthorize,
        reset,
    } = useConnectFlow(connections);

    const countries = useConnectCountries();
    const pwaNotice = usePwaConnectNotice();
    // An API-key provider connects in place; only a bank redirect can get lost.
    const warnPwa = pwaNotice.warn && !provider;

    const connect = () => {
        if (!provider) {
            pwaNotice.recordConnectHere();
        }

        handleAuthorize();
    };
    // With open banking off the list this dialog offers is only the API-key
    // providers, so promising a bank picker would be a promise it cannot keep.
    const { openBankingEnabled } = usePage<SharedData>().props;
    // On the latam plan the aggregator's banks stay listed but locked, so the
    // user sees what the standard plan adds; the direct integrations remain.
    const bankAggregatorLocked = useBankAggregatorLocked();

    const [integrationDrawerOpen, setIntegrationDrawerOpen] = useState(false);

    useEffect(() => {
        if (!open) {
            reset();
        }
    }, [open, reset]);

    return (
        <>
            <Dialog open={open} onOpenChange={onOpenChange}>
                <DialogContent className="sm:max-w-[500px]">
                    <DialogHeader>
                        <DialogTitle>
                            {openBankingEnabled
                                ? __('Connect Bank Account')
                                : __('Connect an account')}
                        </DialogTitle>
                        <DialogDescription>
                            {step === 'country' &&
                                (openBankingEnabled
                                    ? __(
                                          'Select the country where your bank is located.',
                                      )
                                    : __('Select the country you are in.'))}
                            {step === 'bank' &&
                                (openBankingEnabled
                                    ? __('Select your bank.')
                                    : __('Select a provider.'))}
                            {step === 'confirm' &&
                                (provider
                                    ? __(provider.headerDescription)
                                    : __(
                                          'You will be redirected to your bank to authorize access.',
                                      ))}
                        </DialogDescription>
                    </DialogHeader>

                    {error && (
                        <p className="text-sm text-destructive">{error}</p>
                    )}

                    {step === 'country' && (
                        <div className="space-y-4">
                            <div className="space-y-2">
                                <Label>{__('Country')}</Label>
                                <Select
                                    value={country}
                                    onValueChange={setCountry}
                                >
                                    <SelectTrigger>
                                        <SelectValue
                                            placeholder={__('Select country')}
                                        />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {countries.map((c) => (
                                            <SelectItem
                                                key={c.code}
                                                value={c.code}
                                            >
                                                {c.name}
                                            </SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                            </div>

                            <div className="flex justify-end gap-2">
                                <Button
                                    variant="outline"
                                    onClick={() => onOpenChange(false)}
                                >
                                    {__('Cancel')}
                                </Button>
                                <Button
                                    disabled={!country || isLoading}
                                    onClick={() => fetchInstitutions(country)}
                                >
                                    {isLoading
                                        ? __('Loading...')
                                        : __('Continue')}
                                </Button>
                            </div>
                        </div>
                    )}

                    {step === 'bank' && (
                        <div className="space-y-4">
                            {bankAggregatorLocked && openBankingEnabled && (
                                <StandardPlanNotice
                                    message={__(
                                        'Banks are available on the standard plan. Brokers, exchanges and Wise are included in yours.',
                                    )}
                                />
                            )}

                            <Input
                                placeholder={
                                    openBankingEnabled
                                        ? __('Search banks...')
                                        : __('Search providers...')
                                }
                                value={searchQuery}
                                onChange={(e) => setSearchQuery(e.target.value)}
                            />

                            <div className="max-h-[300px] space-y-1 overflow-y-auto">
                                {filteredInstitutions.map(
                                    (institution, index) => {
                                        const isConnected =
                                            connectedBankNames.has(
                                                institution.name,
                                            );
                                        const isLocked =
                                            bankAggregatorLocked &&
                                            !connectProviderForBank(
                                                institution.name,
                                            );

                                        return (
                                            <button
                                                key={`${institution.name}-${institution.country}-${index}`}
                                                type="button"
                                                disabled={isLocked}
                                                className={`flex w-full flex-wrap items-center gap-x-3 gap-y-1 rounded-md px-3 py-2 text-left text-sm transition-colors hover:bg-accent disabled:cursor-not-allowed disabled:opacity-60 disabled:hover:bg-transparent ${
                                                    selectedBank?.name ===
                                                    institution.name
                                                        ? 'bg-accent'
                                                        : ''
                                                }`}
                                                onClick={() =>
                                                    setSelectedBank(institution)
                                                }
                                            >
                                                <BankLogo
                                                    src={institution.logo}
                                                    className="h-6 w-6"
                                                />
                                                <span>{institution.name}</span>
                                                {institution.beta && (
                                                    <BetaConnectorBadge />
                                                )}
                                                {isLocked && (
                                                    <Badge
                                                        variant="outline"
                                                        className="ml-auto gap-1"
                                                    >
                                                        <Lock className="size-3" />
                                                        {__('Standard plan')}
                                                    </Badge>
                                                )}
                                                {!isLocked && isConnected && (
                                                    <Badge
                                                        variant="secondary"
                                                        className="ml-auto"
                                                    >
                                                        {__(
                                                            'Already connected',
                                                        )}
                                                    </Badge>
                                                )}
                                            </button>
                                        );
                                    },
                                )}
                                {filteredInstitutions.length === 0 && (
                                    <EmptyState size="inline">
                                        <EmptyStateDescription>
                                            {__('No banks found.')}
                                        </EmptyStateDescription>
                                    </EmptyState>
                                )}
                            </div>

                            <button
                                type="button"
                                className="cursor-pointer border-b border-dotted text-sm text-primary hover:border-solid"
                                onClick={() => setIntegrationDrawerOpen(true)}
                            >
                                {__(
                                    "Can't find your bank? Request or vote for it",
                                )}
                            </button>

                            <div className="flex justify-end gap-2">
                                <Button
                                    variant="outline"
                                    onClick={() => setStep('country')}
                                >
                                    {__('Back')}
                                </Button>
                                <Button
                                    disabled={!selectedBank}
                                    onClick={() => setStep('confirm')}
                                >
                                    {__('Continue')}
                                </Button>
                            </div>
                        </div>
                    )}

                    {step === 'confirm' && selectedBank && (
                        <div className="space-y-4">
                            <Card size="sm">
                                <CardContent>
                                    <div className="flex items-center gap-3">
                                        <BankLogo
                                            src={selectedBank.logo}
                                            className="size-16 p-1"
                                        />
                                        <div>
                                            <p className="font-medium">
                                                {selectedBank.name}
                                            </p>
                                            <p className="text-sm text-muted-foreground">
                                                {provider
                                                    ? __(
                                                          provider.cardDescription,
                                                      )
                                                    : __(
                                                          'You will be redirected to authorize access to your account data.',
                                                      )}
                                            </p>
                                        </div>
                                    </div>
                                </CardContent>
                            </Card>

                            {selectedBank.beta && (
                                <BetaConnectorNotice
                                    source={provider ? 'native' : 'provider'}
                                />
                            )}

                            {!provider && pwaNotice.notice}

                            {isAlreadyConnected && (
                                <ReplaceConnectionWarning
                                    existingConnectionId={
                                        existingConnection?.id
                                    }
                                    acknowledged={acknowledgedReplace}
                                    onAcknowledgedChange={
                                        setAcknowledgedReplace
                                    }
                                />
                            )}

                            {provider && (
                                <ProviderCredentialFields
                                    provider={provider}
                                    values={credentials}
                                    onChange={setCredential}
                                />
                            )}

                            <div className="flex justify-end gap-2">
                                <Button
                                    variant="outline"
                                    onClick={() => setStep('bank')}
                                    disabled={isSubmitting}
                                >
                                    {__('Back')}
                                </Button>
                                <Button onClick={connect} disabled={!canSubmit}>
                                    {isSubmitting
                                        ? __('Connecting...')
                                        : warnPwa
                                          ? __('Connect here anyway')
                                          : __('Connect')}
                                </Button>
                            </div>
                        </div>
                    )}
                </DialogContent>
            </Dialog>

            <IntegrationRequestsDrawer
                open={integrationDrawerOpen}
                onOpenChange={setIntegrationDrawerOpen}
            />
        </>
    );
}
