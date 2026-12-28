import { BankLogo } from '@/components/bank-logo';
import { FullImportWizard } from '@/components/full-import/full-import-wizard';
import { StepButton } from '@/components/onboarding/step-button';
import { StepConnectFailed } from '@/components/onboarding/step-connect-failed';
import { StepGate } from '@/components/onboarding/step-gate';
import {
    StepCheck,
    StepChevron,
    StepList,
    StepRow,
    StepSectionLabel,
} from '@/components/onboarding/step-list';
import { StepManualAccount } from '@/components/onboarding/step-manual-account';
import {
    StepMapAccounts,
    type PendingMapping,
} from '@/components/onboarding/step-map-accounts';
import {
    StepCallout,
    StepEmphasis,
    StepNote,
    StepScreen,
} from '@/components/onboarding/step-screen';
import {
    ConnectAccountInline,
    type RetryBank,
} from '@/components/open-banking/connect-account-inline';
import { ConnectBrokerInline } from '@/components/open-banking/connect-broker-inline';
import { useBankAggregatorLocked } from '@/components/subscription/standard-plan-notice';
import { useBankOffer } from '@/hooks/use-bank-offer';
import { useCheapestMonthlyPrice } from '@/hooks/use-cheapest-monthly-price';
import { CreatedAccount } from '@/hooks/use-onboarding-state';
import { captureEvent } from '@/lib/posthog';
import { billing } from '@/routes/settings';
import { type SharedData } from '@/types';
import { formatAccountType, type AccountType } from '@/types/account';
import { type SignupPlan } from '@/types/pricing';
import { formatCurrency } from '@/utils/currency';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import {
    ChartLine,
    FileSpreadsheet,
    FileUp,
    House,
    Landmark,
    Lock,
    Plus,
    type LucideIcon,
} from 'lucide-react';
import { useCallback, useEffect, useMemo, useState } from 'react';

/**
 * The hub, and the two ways out of it. Neither way out is a step of its own:
 * they are modes of this one, which is what keeps the progress bar on 6 of 11
 * for everything hanging off the hub — the same arrangement `SUB_STEPS` gives
 * `import-transactions` and `import-balances`.
 */
type HubMode =
    | 'hub'
    | 'manual'
    | 'connected'
    | 'broker'
    | 'failed'
    | 'gate'
    | 'full-import'
    | 'bank-file';

/**
 * The bank a failed authorization named, off the URL
 * `finish_with_error()` (open_banking/callback.rs) sends the user back with.
 * The connection row is deleted by then, so the URL is the only place left that
 * knows which bank refused.
 */
function readFailedBank(): RetryBank | null {
    if (typeof window === 'undefined') {
        return null;
    }

    const params = new URLSearchParams(window.location.search);
    const name = params.get('connect_error');
    const country = params.get('connect_country');

    // Both or neither: without the country there is no retry to offer, and the
    // country is half of what identifies a bank to the provider.
    return name && country ? { name, country } : null;
}

/**
 * Which picker to open for a user arriving from a checkout they started at the
 * gate in front of this screen, or null when they came from anywhere else.
 * Paying for the connection was the whole errand, so it opens itself rather
 * than asking them to press the same row again.
 */
function cameBackToConnect(): HubMode | null {
    if (typeof window === 'undefined') {
        return null;
    }

    // Paying at the broker gate and landing on the bank one puts a country list
    // in front of someone who asked for Indexa.
    const connect = new URLSearchParams(window.location.search).get('connect');

    return connect === 'bank'
        ? 'connected'
        : connect === 'broker'
          ? 'broker'
          : null;
}

/**
 * The line under the hub's title once accounts are in: where each of the
 * missing kinds comes from, naming only the ways in this user is offered. A
 * free signup who typed their accounts in was being told cards "come from the
 * bank" and brokers "need their own key", neither of which they can have.
 */
function missingAccountsHint(
    bankOffered: boolean,
    isFreePlan: boolean,
): string {
    if (bankOffered) {
        return __(
            'Current accounts and cards come from the bank. Pensions and brokers need their own key, and mortgages nobody shares at all — but that is where most of your money sits.',
        );
    }

    if (isFreePlan) {
        return __(
            'Add the rest by hand or from a file. Mortgages and pensions are the ones people skip — and that is where most of your money sits.',
        );
    }

    return __(
        'Brokers connect with their own key; the rest you add by hand or from a file. Mortgages and pensions are the ones people skip — and that is where most of your money sits.',
    );
}

/** Drop a dealt-with parameter off the URL so a reload does not replay it. */
function clearUrlParams(...names: string[]): void {
    if (typeof window === 'undefined') {
        return;
    }

    const url = new URL(window.location.href);
    names.forEach((name) => url.searchParams.delete(name));
    window.history.replaceState(window.history.state, '', url.toString());
}

/**
 * The line under an account's name. Spanish banks routinely return the holder's
 * name for every account, so BBVA's seven came back as seven identical rows
 * reading "Checking · EUR" — the IBAN tail is what the mapping screen tells them
 * apart with, and it is the only thing here that can.
 */
function accountMeta(
    type: string,
    currency: string,
    ibanTail: string | null,
): string {
    return [type, currency, ibanTail && `•••• ${ibanTail}`]
        .filter(Boolean)
        .join(' · ');
}

/** One account row, however it reached the screen. */
interface AccountLine {
    id: string;
    name: string;
    bankName: string;
    bankLogo: string | null;
    meta: string;
    connected: boolean;
}

interface AccountGroup {
    bankName: string;
    bankLogo: string | null;
    /** Said once for the group: only a connected bank keeps itself current. */
    connected: boolean;
    accounts: AccountLine[];
}

/** Where a row of the hub leads. Only 'manual' asks the user to type. */
type HubRoute = 'manual' | 'bank-file' | 'connected' | 'broker' | 'full-import';

/** One row of the section that asks for what open banking never returns. */
interface HubSuggestion {
    key: string;
    icon: LucideIcon;
    title: string;
    description: string;
    route: HubRoute;
}

export interface ExistingAccount {
    id: string;
    name: string;
    type: AccountType;
    currency_code: string;
    /** Last four of the IBAN, when the bank gave one. */
    iban_tail: string | null;
    bank_id: string;
    banking_connection_id: string | null;
    bank?: {
        id: string;
        name: string;
        logo: string | null;
    };
}

interface StepAccountsHubProps {
    banks: { id: string; name: string; logo: string | null }[];
    isFirstAccount: boolean;
    existingAccounts?: ExistingAccount[];
    createdAccounts?: CreatedAccount[];
    hasSelectedConnectedAccount?: boolean;
    signupPlan?: SignupPlan | null;
    /** The country of the user's timezone, null when it names none. */
    timezoneCountry?: string | null;
    /** A connection waiting for the user to say which of its accounts to keep. */
    pendingMapping?: PendingMapping | null;
    onAccountCreated: (account: CreatedAccount) => void;
    onConnectedAccountSelected?: () => void;
    onContinue?: () => void;
}

/**
 * Step 6: the hub the whole of account setup returns to.
 *
 * Open banking returns current accounts and cards, and nothing else — no
 * pension, no broker, no mortgage. So this is not a fork picked once, it is a
 * place the user comes back to: both ways out land here again, and the step
 * ends when they say they are done rather than when they have done one thing.
 *
 * With accounts already in, the screen spends itself asking for what is
 * missing. That is the step's real work: nobody adds a mortgage unprompted, and
 * it is where most of their money is.
 */
export function StepAccountsHub({
    banks,
    isFirstAccount,
    existingAccounts = [],
    createdAccounts = [],
    hasSelectedConnectedAccount = false,
    signupPlan = null,
    timezoneCountry = null,
    pendingMapping = null,
    onAccountCreated,
    onConnectedAccountSelected,
    onContinue,
}: StepAccountsHubProps) {
    const {
        auth,
        pricing,
        subscriptionsEnabled,
        openBankingEnabled,
        locale,
        flash,
        features,
    } = usePage<SharedData>().props;
    // Moving in from another app, all of it in one file: open while the user
    // is onboarding unless the account is one of the shared ones.
    const canFullImport = features?.fullImport ?? false;
    const hasProPlan = auth.hasProPlan;
    // A latam subscriber: banks are shown, locked behind the standard plan, and
    // lead to billing; the brokers their plan includes are offered up front.
    const bankLocked = useBankAggregatorLocked();
    const cheapestMonthlyPrice = useCheapestMonthlyPrice();
    // With no bank to offer, the "Another bank" row would promise a bank
    // picker that never comes, so it opens the manual form and says so. The
    // reasons part ways over the broker, which is an API key rather than open
    // banking: the free plan still cannot have one, the other two keep the "A
    // pension or a broker" suggestion once an account is in.
    const { isFreePlan, bankHiddenByCountry, bankOffered } = useBankOffer(
        signupPlan,
        timezoneCountry,
    );
    const hasAccounts =
        createdAccounts.length > 0 || existingAccounts.length > 0;
    const [failedBank] = useState(readFailedBank);
    const [mode, setMode] = useState<HubMode>(() => {
        if (failedBank) {
            return 'failed';
        }

        const returnedTo = cameBackToConnect();

        if (returnedTo) {
            clearUrlParams('connect');

            return returnedTo;
        }

        return 'hub';
    });

    const [retryBank, setRetryBank] = useState<RetryBank | null>(null);
    /** Which connection the gate is standing in front of, for its wording. */
    const [gateKind, setGateKind] = useState<'bank' | 'broker'>('bank');

    /** Every exit from the failure screen, so none of them leaves it on the URL. */
    const leaveFailure = useCallback((next: HubMode) => {
        clearUrlParams('connect_error', 'connect_country');
        setMode(next);
    }, []);

    // Shown until the user has committed to a connected account once; after
    // that repeating the price on every extra account is just noise. It no
    // longer says a plan is chosen at the end, because it is not: the row leads
    // to the gate, and the gate is where the plan starts. Someone who already
    // has one is told nothing at all — there is nothing left to warn them of.
    const connectedPlanNotice = useMemo(() => {
        if (
            !subscriptionsEnabled ||
            hasProPlan ||
            hasSelectedConnectedAccount ||
            cheapestMonthlyPrice === null
        ) {
            return undefined;
        }

        return __('Standard plan, from :price/month.', {
            price: formatCurrency(
                cheapestMonthlyPrice * 100,
                pricing.currency,
                locale,
            ),
        });
    }, [
        subscriptionsEnabled,
        hasProPlan,
        hasSelectedConnectedAccount,
        cheapestMonthlyPrice,
        pricing.currency,
        locale,
    ]);

    // Created and existing accounts render as one grouped list. They overlap
    // rather than exclude each other — the step polls for accounts finalized in
    // another browser while the user adds more here — so the id decides which
    // rows there are, not which of the two arrays happens to be non-empty.
    const accountGroups = useMemo((): AccountGroup[] => {
        const lines = new Map<string, AccountLine>();

        for (const account of existingAccounts) {
            lines.set(account.id, {
                id: account.id,
                name: account.name || __('Account'),
                bankName: account.bank?.name ?? __('No bank'),
                bankLogo: account.bank?.logo ?? null,
                meta: accountMeta(
                    formatAccountType(account.type),
                    account.currency_code,
                    account.iban_tail,
                ),
                connected: account.banking_connection_id !== null,
            });
        }

        for (const account of createdAccounts) {
            lines.set(account.id, {
                id: account.id,
                name: account.name,
                bankName: account.bankName ?? __('No bank'),
                bankLogo: account.bankLogo ?? null,
                meta: accountMeta(
                    formatAccountType(account.type),
                    account.currencyCode,
                    null,
                ),
                connected: account.connected ?? false,
            });
        }

        const groups = new Map<string, AccountGroup>();

        for (const line of lines.values()) {
            const group = groups.get(line.bankName) ?? {
                bankName: line.bankName,
                bankLogo: line.bankLogo,
                connected: false,
                accounts: [],
            };
            group.accounts.push(line);
            group.connected = group.connected || line.connected;
            groups.set(line.bankName, group);
        }

        return Array.from(groups.values());
    }, [createdAccounts, existingAccounts]);

    const accountCount = accountGroups.reduce(
        (total, group) => total + group.accounts.length,
        0,
    );

    // The bank gate's own event never fires for these users any more, so this
    // is what tells "chose not to connect" apart from "was never offered". Only
    // on the empty hub, where the bank would have been the first thing offered:
    // the hub remounts after every account, and counting each of those would
    // inflate it.
    useEffect(() => {
        if (bankHiddenByCountry && !hasAccounts) {
            captureEvent('onboarding_bank_option_hidden', {
                reason: 'no_banks_in_country',
                country: timezoneCountry,
            });
        }
    }, [bankHiddenByCountry, hasAccounts, timezoneCountry]);

    /**
     * Which way out was taken is the one thing `onboarding_step_viewed` cannot
     * say — the hub and everything behind it are a single step — and it is the
     * question this screen exists to ask. `accounts` tells the two states apart.
     */
    const openRoute = useCallback(
        (route: HubRoute, option: string) => {
            captureEvent('onboarding_accounts_hub_route', {
                option,
                accounts: accountCount,
                ...(bankHiddenByCountry && { bank_hidden: true }),
            });

            // Neither needs a plan: both stay on this device.
            if (route === 'full-import' || route === 'bank-file') {
                setMode(route);

                return;
            }

            if (route === 'connected' && bankLocked) {
                router.visit(billing.url());

                return;
            }

            if (route !== 'manual') {
                onConnectedAccountSelected?.();
            }

            // A connection is billable from the moment it is authorized, so the
            // plan comes first and the picker after — never the other way round.
            // The endpoints behind both pickers refuse an unsubscribed user
            // anyway; this is where that refusal is turned into an offer.
            const needsPlan =
                route !== 'manual' && subscriptionsEnabled && !hasProPlan;

            setGateKind(route === 'broker' ? 'broker' : 'bank');
            setMode(needsPlan ? 'gate' : route);
        },
        [
            accountCount,
            bankHiddenByCountry,
            onConnectedAccountSelected,
            subscriptionsEnabled,
            hasProPlan,
            bankLocked,
        ],
    );

    const suggestions = useMemo((): HubSuggestion[] => {
        const all: HubSuggestion[] = [
            {
                key: 'mortgage',
                icon: House,
                title: __('A mortgage or a loan'),
                description: __('By hand — no bank shares these'),
                route: 'manual',
            },
            {
                key: 'investment',
                icon: ChartLine,
                title: __('A pension or a broker'),
                description: __('Indexa and Coinbase connect with a token'),
                // A broker is connected, not typed: it has its own list and its
                // own form, because open banking is not what any of them speak.
                route: 'broker',
            },
            {
                key: 'bank',
                // The one row that survives having no bank to offer, so it is
                // also the one that has to say what it does instead: it opens
                // the manual form, and a row titled "Another bank" was
                // promising a bank picker that never came.
                icon: Landmark,
                title: bankOffered
                    ? __('Another bank')
                    : __('Another bank, by hand'),
                description:
                    bankLocked && bankOffered
                        ? __('Available on the standard plan')
                        : __('A second account, a joint one, one abroad'),
                route: bankOffered ? 'connected' : 'manual',
            },
        ];

        return all.filter(
            (suggestion) => !isFreePlan || suggestion.route === 'manual',
        );
    }, [isFreePlan, bankOffered, bankLocked]);

    /** The plan disclosure belongs above the first commitment, and only there. */
    const firstConnectKey = suggestions.find(
        (suggestion) => suggestion.route !== 'manual',
    )?.key;

    // Only from the hub itself. The step polls for connections finished in
    // another browser, so a mapping can arrive at any moment — and swapping the
    // screen out from under a half-filled manual form would throw the form away.
    // It is still there when they come back.
    if (pendingMapping && mode === 'hub') {
        return <StepMapAccounts pending={pendingMapping} />;
    }

    if (mode === 'gate') {
        return <StepGate kind={gateKind} onDecline={() => setMode('manual')} />;
    }

    // Comes back to the hub like the other flows, with whatever accounts the
    // import created already on the list. Closing reloads them too: the user
    // may leave mid-import, and a free signup has no accounts poll to catch
    // them later.
    if (mode === 'full-import') {
        const backToHub = () => {
            router.reload({ only: ['accounts'] });
            setMode('hub');
        };

        return (
            <FullImportWizard
                variant="embedded"
                onClose={backToHub}
                onFinished={backToHub}
            />
        );
    }

    // The bank flow renders its own StepScreen so each of its sub-steps gets
    // the pinned action footer. It comes back to the hub, not out of the step.
    if (mode === 'connected') {
        // The retry target belongs to this visit to the flow only. Leaving it
        // set would send the next plain "Connect a bank" straight back to the
        // bank that failed, with no list in between.
        const leaveConnect = (next: HubMode) => {
            setRetryBank(null);
            setMode(next);
        };

        return (
            <ConnectAccountInline
                onBack={() => leaveConnect('hub')}
                onManual={() => leaveConnect('manual')}
                retryBank={retryBank}
            />
        );
    }

    if (mode === 'broker') {
        return (
            <ConnectBrokerInline
                onBack={() => setMode('hub')}
                onManual={() => setMode('manual')}
            />
        );
    }

    if (mode === 'failed' && failedBank) {
        return (
            <StepConnectFailed
                bankName={failedBank.name}
                message={flash?.error}
                onRetry={() => {
                    setRetryBank(failedBank);
                    leaveFailure('connected');
                }}
                onDifferentBank={() => leaveFailure('connected')}
                onManual={() => leaveFailure('manual')}
            />
        );
    }

    // The bank's own export goes through the same form, asked only what a
    // file cannot say (which account, in which currency), and then straight
    // into the file import the account step already leads to.
    if (mode === 'manual' || mode === 'bank-file') {
        return (
            <StepManualAccount
                key={mode}
                banks={banks}
                isFirstAccount={isFirstAccount}
                fromFile={mode === 'bank-file'}
                onAccountCreated={onAccountCreated}
                onBack={() => setMode('hub')}
            />
        );
    }

    // Nothing in yet: the two ways in, and why most people need both.
    if (accountGroups.length === 0) {
        // A free signup gets no connection of any kind: its empty hub is the
        // two ways to type or import an account in.
        const offersBank = bankOffered;
        // Only an install with no open banking at all leads with the broker:
        // where the bank is hidden by country, the broker is behind the same
        // plan gate, and the point is to stop selling a plan up front. A latam
        // subscriber is the exception: the broker is what their plan includes.
        const offersBroker = !isFreePlan && (!openBankingEnabled || bankLocked);
        const leadsWithBank = offersBank && !bankLocked;

        return (
            <StepScreen
                title={__("Let's build the picture")}
                description={
                    leadsWithBank
                        ? __(
                              "Start with the bank your salary lands in. You'll add the rest right after — you can mix as many as you like.",
                          )
                        : __(
                              'Add what you want to follow, one at a time — you can mix as many as you like.',
                          )
                }
            >
                <div className="flex flex-col gap-6">
                    <StepList>
                        {leadsWithBank && (
                            <StepRow
                                icon={Landmark}
                                title={__('Connect a bank')}
                                description={__(
                                    'Twelve months of transactions, read-only, about forty seconds. Keeps itself current afterwards.',
                                )}
                                meta={connectedPlanNotice}
                                trailing={<StepChevron />}
                                onClick={() =>
                                    openRoute('connected', 'connect')
                                }
                            />
                        )}
                        {offersBroker && (
                            <StepRow
                                icon={ChartLine}
                                title={__('Connect a broker')}
                                description={__(
                                    'Indexa and Coinbase connect with a token — no bank needed.',
                                )}
                                meta={connectedPlanNotice}
                                trailing={<StepChevron />}
                                onClick={() => openRoute('broker', 'broker')}
                            />
                        )}
                        {/* Below what their plan includes: it leaves the
                            wizard for billing, where the plan is changed. */}
                        {offersBank && bankLocked && (
                            <StepRow
                                icon={Landmark}
                                title={__('Connect a bank')}
                                description={__(
                                    'Available on the standard plan',
                                )}
                                meta={__('Change plan')}
                                trailing={
                                    <Lock className="size-4 shrink-0 text-muted-foreground" />
                                }
                                onClick={() =>
                                    openRoute('connected', 'connect')
                                }
                            />
                        )}
                        <BankFileRow onOpen={openRoute} />
                        <StepRow
                            icon={Plus}
                            title={__('Add one myself')}
                            description={__(
                                "Just what it's worth today. For anything a bank won't hand over.",
                            )}
                            trailing={<StepChevron />}
                            onClick={() => openRoute('manual', 'manual')}
                        />
                        {canFullImport && <FullImportRow onOpen={openRoute} />}
                    </StepList>

                    {/* Out of reach is a guess from the timezone, so it is
                        never a wall: someone abroad whose bank is at home
                        still gets to the picker, gate and all. */}
                    {bankHiddenByCountry && (
                        <button
                            type="button"
                            onClick={() =>
                                openRoute('connected', 'connect-elsewhere')
                            }
                            className="cursor-pointer self-center rounded-sm text-sm text-muted-foreground underline-offset-4 outline-none hover:text-foreground hover:underline focus-visible:ring-[3px] focus-visible:ring-ring/50"
                        >
                            {bankLocked
                                ? __(
                                      'Is your bank in Europe or the UK? See the standard plan',
                                  )
                                : __(
                                      'Is your bank in Europe or the UK? Connect it',
                                  )}
                        </button>
                    )}

                    {leadsWithBank && (
                        <StepCallout>
                            <StepEmphasis
                                sentence={__(
                                    'Most people end up with :both: a bank for the day-to-day, and a couple added by hand for the mortgage and the pension. Open banking almost never returns those.',
                                )}
                                word={__('both')}
                            />
                        </StepCallout>
                    )}
                </div>
            </StepScreen>
        );
    }

    // Accounts in: the list is the receipt, and the section under it is the
    // screen's real work. This is also what a resumed signup and a return from
    // the bank land on, so it is the ordinary state, not the exception.
    return (
        <StepScreen
            title={__(":count in. What's missing?", { count: accountCount })}
            description={missingAccountsHint(bankOffered, isFreePlan)}
            footer={
                <>
                    <StepButton
                        text={__("That's everything — continue")}
                        onClick={onContinue}
                    />
                    <StepNote>
                        {__('You can add more at any time from Accounts.')}
                    </StepNote>
                </>
            }
        >
            <div className="flex flex-col gap-1">
                {accountGroups.map((group) => (
                    <div key={group.bankName}>
                        <StepSectionLabel>
                            <BankLogo
                                src={group.bankLogo}
                                name={group.bankName}
                                fallback="letter"
                                className="size-5 rounded-sm text-[9.5px]"
                            />
                            {group.connected
                                ? __(':bank · syncing daily', {
                                      bank: group.bankName,
                                  })
                                : group.bankName}
                        </StepSectionLabel>
                        <StepList>
                            {group.accounts.map((account) => (
                                <StepRow
                                    key={account.id}
                                    title={account.name}
                                    description={account.meta}
                                    trailing={<StepCheck muted />}
                                />
                            ))}
                        </StepList>
                    </div>
                ))}

                <StepSectionLabel>{__('Usually missed')}</StepSectionLabel>
                <StepList>
                    {suggestions.map((suggestion) => (
                        <StepRow
                            key={suggestion.key}
                            icon={suggestion.icon}
                            title={suggestion.title}
                            description={suggestion.description}
                            meta={
                                suggestion.key === firstConnectKey
                                    ? connectedPlanNotice
                                    : undefined
                            }
                            trailing={<StepChevron />}
                            onClick={() =>
                                openRoute(suggestion.route, suggestion.key)
                            }
                        />
                    ))}
                </StepList>

                {/* The empty state offers this outright; once an account is in,
                    the suggestions replaced it and the only way to the plain
                    form was through the row labelled "A mortgage or a loan".
                    Someone adding a second current account by hand had to click
                    a mortgage to get there. */}
                <StepSectionLabel>{__('Anything else')}</StepSectionLabel>
                <StepList>
                    <BankFileRow onOpen={openRoute} />
                    <StepRow
                        icon={Plus}
                        title={__('Add one myself')}
                        description={__("Just what it's worth today.")}
                        trailing={<StepChevron />}
                        onClick={() => openRoute('manual', 'manual')}
                    />
                    {canFullImport && <FullImportRow onOpen={openRoute} />}
                </StepList>
            </div>
        </StepScreen>
    );
}

/**
 * The way in for someone holding their bank's CSV or Excel export, in both
 * states of the hub. It used to hide behind "Add one myself", which only the
 * people who guessed it led to a file ever found.
 */
function BankFileRow({
    onOpen,
}: {
    onOpen: (route: HubRoute, option: string) => void;
}) {
    return (
        <StepRow
            icon={FileSpreadsheet}
            title={__('Import a CSV or Excel from my bank')}
            description={__(
                'Transactions and balance, straight from the export your bank gives you.',
            )}
            trailing={<StepChevron />}
            onClick={() => onOpen('bank-file', 'bank-file')}
        />
    );
}

/** The way into the full import, in both states of the hub. */
function FullImportRow({
    onOpen,
}: {
    onOpen: (route: HubRoute, option: string) => void;
}) {
    return (
        <StepRow
            icon={FileUp}
            title={__('Coming from another app?')}
            description={__(
                'Banktrack or a spreadsheet: bring your accounts, categories and transactions in one go.',
            )}
            trailing={<StepChevron />}
            onClick={() => onOpen('full-import', 'full-import')}
        />
    );
}
