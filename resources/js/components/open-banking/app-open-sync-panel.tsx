import { BankLogo } from '@/components/bank-logo';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Spinner } from '@/components/ui/spinner';
import {
    areAllBanks,
    hasFreshBalances,
    onlyNeedsReconnecting,
    type SyncedAccount,
    type SyncedBank,
    type SyncRound,
} from '@/lib/app-open-sync';
import { cn } from '@/lib/utils';
import { index as connectionsIndex } from '@/routes/settings/connections';
import { formatMinutesAgo } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

const MINUTE_MS = 60_000;

function newTransactionsLabel(count: number): string | null {
    if (count === 0) {
        return null;
    }

    return count === 1
        ? __('1 new (transactions)')
        : __(':count new (transactions)', { count });
}

/** When the round ended or, without one, the latest sync there was. */
export function lastUpdate({ finished_at, others }: SyncRound): string {
    const [latest] = others
        .map(({ updated_at }) => updated_at)
        .sort((a, b) => Date.parse(b) - Date.parse(a));

    return finished_at ?? latest ?? '';
}

export function updatedText(time: string, now: number): string {
    const minutes = Math.floor((now - Date.parse(time)) / MINUTE_MS);

    return minutes >= 1
        ? __('Updated :time', { time: formatMinutesAgo(minutes) })
        : __('Updated just now');
}

export function panelTitle(
    round: SyncRound,
    now: number,
    isSeen: boolean,
): string {
    const { state, banks, transactions } = round;
    const { count } = transactions;

    if (state === 'running') {
        return areAllBanks(round)
            ? __('Updating your banks')
            : __('Updating your accounts');
    }

    if (count > 0 && !isSeen) {
        return count === 1
            ? __('1 new transaction')
            : __(':count new transactions', { count });
    }

    // No bank was asked, or what they brought was seen: how old it is, and no
    // claim that it is the latest.
    if (state === 'none' || count > 0) {
        return updatedText(lastUpdate(round), now);
    }

    if (banks.every((bank) => bank.state === 'done')) {
        return __('All up to date');
    }

    if (banks.some((bank) => bank.state === 'done')) {
        return hasFreshBalances(round) ? __('Updated') : __('Nothing new');
    }

    return areAllBanks(round)
        ? __('Your banks could not be updated')
        : __('Your accounts could not be updated');
}

/** What came of the round, in as many short sentences as it takes. */
function panelSummary(round: SyncRound): string {
    const { state, banks, transactions } = round;

    if (state === 'running') {
        return __('You can keep using the app meanwhile.');
    }

    const balances = banks
        .flatMap(({ accounts }) => accounts)
        .filter(({ balance_after }) => balance_after !== null).length;
    const silent = banks.filter((bank) => bank.state === 'no_answer').length;
    const broken = banks.filter((bank) => bank.state === 'needs_user').length;

    const isComplete = silent + broken === 0;

    if (transactions.count === 0 && isComplete && areAllBanks(round)) {
        return __('Your banks have no new transactions.');
    }

    if (balances === 0 && transactions.count === 0 && isComplete) {
        return __('There are no new balances.');
    }

    const sentences = [
        {
            count: balances,
            one: '1 balance updated.',
            many: ':count balances updated.',
        },
        areAllBanks(round) && onlyNeedsReconnecting(round)
            ? {
                  count: silent,
                  one: '1 bank did not answer.',
                  many: ':count banks did not answer.',
              }
            : {
                  count: silent,
                  one: '1 connection did not answer.',
                  many: ':count connections did not answer.',
              },
        onlyNeedsReconnecting(round)
            ? {
                  count: broken,
                  one: '1 bank needs to be reconnected.',
                  many: ':count banks need to be reconnected.',
              }
            : {
                  count: broken,
                  one: '1 connection to review.',
                  many: ':count connections to review.',
              },
    ];

    return sentences
        .filter(({ count }) => count > 0)
        .map(({ count, one, many }) =>
            count === 1 ? __(one) : __(many, { count }),
        )
        .join(' ');
}

function AccountBalance({ account }: { account: SyncedAccount }) {
    const { currency, balance_before, balance_after } = account;
    const balance = balance_after ?? balance_before;

    if (balance === null) {
        return null;
    }

    const change =
        balance_before !== null && balance_after !== null
            ? balance_after - balance_before
            : null;

    return (
        <span className="flex shrink-0 flex-col items-end gap-0.5 whitespace-nowrap tabular-nums">
            <AmountDisplay
                amountInCents={balance}
                currencyCode={currency}
                className="text-[13px] leading-4 font-medium"
            />
            {change !== null && (
                <span
                    className={cn(
                        'text-xs leading-4',
                        change > 0 ? 'text-success' : 'text-muted-foreground',
                    )}
                >
                    {change === 0 ? (
                        __('No changes')
                    ) : (
                        <AmountDisplay
                            amountInCents={change}
                            currencyCode={currency}
                            showSign
                        />
                    )}
                </span>
            )}
        </span>
    );
}

/** Several accounts are named one by one below their bank instead. */
function onlyAccountName({
    accounts,
}: Pick<SyncedBank, 'accounts'>): string | null {
    return accounts.length === 1 ? accounts[0].name : null;
}

/** What there is to say of a bank under its name. */
function BankDetail({
    bank,
    onNavigate,
}: {
    bank: SyncedBank;
    onNavigate: () => void;
}) {
    const news = newTransactionsLabel(bank.new_transactions);

    if (bank.state === 'waiting') {
        return bank.brings_transactions
            ? __('Asking for transactions and balance...')
            : __('Asking for the balance...');
    }

    if (bank.state === 'no_answer') {
        return [news, __('No answer. We will try again later.')]
            .filter(Boolean)
            .join(' · ');
    }

    if (bank.state === 'needs_user') {
        const needsReconnecting = bank.user_action === 'reconnect';

        return (
            <>
                {news && `${news} · `}
                {needsReconnecting
                    ? __('It needs to be reconnected.')
                    : __('It needs new credentials.')}{' '}
                <Link
                    href={connectionsIndex.url()}
                    onClick={onNavigate}
                    className="text-foreground underline underline-offset-2"
                >
                    {needsReconnecting
                        ? __('Reconnect')
                        : __('Update credentials')}
                </Link>
            </>
        );
    }

    return [onlyAccountName(bank), news].filter(Boolean).join(' · ');
}

function BankRow({
    bank,
    detail,
    isWaiting = false,
    hasBalances = true,
}: {
    bank: Pick<SyncedBank, 'name' | 'logo' | 'accounts'>;
    detail: ReactNode;
    isWaiting?: boolean;
    hasBalances?: boolean;
}) {
    return (
        <li className="flex flex-col gap-2 border-t px-4 py-2.5">
            <div className="flex items-center gap-3">
                <BankLogo
                    src={bank.logo}
                    name={bank.name}
                    fallback="letter"
                    className="size-8 shrink-0 rounded-full text-[13px]"
                />
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate text-[13px] leading-4 font-medium">
                        {bank.name}
                    </span>
                    <span className="text-xs leading-4 break-words text-muted-foreground">
                        {detail}
                    </span>
                </span>
                {isWaiting && (
                    <Spinner
                        role={undefined}
                        aria-label={undefined}
                        aria-hidden
                        className="shrink-0 motion-reduce:animate-none"
                    />
                )}
                {hasBalances && bank.accounts.length === 1 && (
                    <AccountBalance account={bank.accounts[0]} />
                )}
            </div>
            {hasBalances && bank.accounts.length > 1 && (
                <ul className="flex flex-col gap-2 pl-11">
                    {bank.accounts.map((account) => (
                        <li key={account.id} className="flex gap-3">
                            <span className="min-w-0 flex-1 truncate text-xs leading-4 text-muted-foreground">
                                {account.name}
                            </span>
                            <AccountBalance account={account} />
                        </li>
                    ))}
                </ul>
            )}
        </li>
    );
}

/** What the round of bank syncs brought, bank by bank, and the ones it did not ask. */
export function AppOpenSyncPanel({
    round,
    now,
    isSeen,
    onNavigate,
}: {
    round: SyncRound;
    now: number;
    isSeen: boolean;
    onNavigate: () => void;
}) {
    const { count, newest, url } = round.transactions;

    return (
        // The drawer scrolls by itself; the popover is as tall as the window lets it.
        <div className="flex flex-col md:max-h-(--radix-popover-content-available-height) md:overflow-y-auto">
            <div className="flex flex-col gap-0.5 px-4 pt-3.5 pb-3">
                <span className="text-sm leading-[18px] font-semibold">
                    {panelTitle(round, now, isSeen)}
                </span>
                {round.state !== 'none' && (
                    <span className="text-xs leading-4 text-pretty text-muted-foreground">
                        {panelSummary(round)}
                    </span>
                )}
            </div>
            <ul>
                {round.banks.map((bank) => (
                    <BankRow
                        key={bank.id}
                        bank={bank}
                        detail={
                            <BankDetail bank={bank} onNavigate={onNavigate} />
                        }
                        isWaiting={bank.state === 'waiting'}
                        hasBalances={bank.state === 'done'}
                    />
                ))}
            </ul>
            {newest.length > 0 && (
                <div className="flex flex-col gap-0.5 border-t px-4 pt-3 pb-1.5">
                    <span className="text-xs leading-4 text-muted-foreground">
                        {count > newest.length
                            ? __('The latest :count', { count: newest.length })
                            : __('New transactions')}
                    </span>
                    <ul>
                        {newest.map((transaction) => (
                            <li
                                key={transaction.id}
                                className="flex items-baseline gap-3 py-1.5 text-[13px] leading-[18px]"
                            >
                                <span className="min-w-0 flex-1 truncate">
                                    {transaction.description}
                                </span>
                                <AmountDisplay
                                    amountInCents={transaction.amount}
                                    currencyCode={transaction.currency}
                                    showSign
                                    className={cn(
                                        'shrink-0 font-medium whitespace-nowrap tabular-nums',
                                        transaction.amount > 0 &&
                                            'text-success',
                                    )}
                                />
                            </li>
                        ))}
                    </ul>
                </div>
            )}
            <ul>
                {round.others.map((bank) => (
                    <BankRow
                        key={bank.id}
                        bank={bank}
                        detail={[
                            onlyAccountName(bank),
                            newTransactionsLabel(bank.new_transactions ?? 0),
                            updatedText(bank.updated_at, now),
                        ]
                            .filter(Boolean)
                            .join(' · ')}
                    />
                ))}
            </ul>
            {round.state !== 'running' && url !== null && (
                <Link
                    href={url}
                    onClick={onNavigate}
                    className="flex h-11 shrink-0 items-center justify-center border-t text-[13px] font-medium hover:underline"
                >
                    {__('View transactions')}
                </Link>
            )}
        </div>
    );
}
