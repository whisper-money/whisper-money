import type { SharedData } from '@/types';
import type { BankingConnectionUserAction } from '@/types/banking';
import { router } from '@inertiajs/react';
import axios from 'axios';
import { useSyncExternalStore } from 'react';
import { refreshShownPage } from './offline/install-offline-page-cache';
import { readOwnedValue, writeOwnedValue } from './safe-storage';

/**
 * By hand: rust/resources/wayfinder/routes.txt doesn't list this route, so
 * there is no generated function for it.
 */
const STATUS_URL = '/open-banking/app-open-sync/status';

const POLL_INTERVAL_MS = 2_000;

const REQUEST_TIMEOUT_MS = 10_000;

/** The server ends every round at two minutes. */
const GIVE_UP_AFTER_MS = 150_000;

/**
 * A tab that slept may wake up past the deadline: it still asks how the round
 * ended, but not so late that asking could start another one (the server's
 * cooldown is 30 minutes).
 */
const LAST_SAFE_ASK_MS = 20 * 60_000;

/** The `result_at` of the latest result the user has seen, on this device. */
const SEEN_UNTIL_KEY = 'app-open-sync-seen-until';

export interface SyncedAccount {
    id: string;
    name: string;
    currency: string;
    balance_before: number | null;
    balance_after: number | null;
}

export interface SyncedBank {
    id: string;
    name: string;
    logo: string | null;
    state: 'waiting' | 'done' | 'no_answer' | 'needs_user';
    /** False for a broker or an exchange, which only has balances. */
    brings_transactions: boolean;
    /** How the user brings it back when it needs them. */
    user_action: BankingConnectionUserAction;
    new_transactions: number;
    accounts: SyncedAccount[];
}

export interface SyncedTransaction {
    id: string;
    account_id: string;
    description: string;
    amount: number;
    currency: string;
    date: string;
}

/** A working connection the round did not ask, as its last sync left it. */
export interface OtherBank {
    id: string;
    name: string;
    logo: string | null;
    updated_at: string;
    /** What a scheduled sync brought, if that was the last. Not sent by an older server. */
    new_transactions?: number;
    accounts: SyncedAccount[];
}

export interface SyncRound {
    /** `none`: no bank was asked, and there are only `others` to show. */
    state: 'none' | 'running' | 'finished';
    id: string | null;
    started_at: string | null;
    finished_at: string | null;
    /** The ones asked, which the progress is about. */
    banks: SyncedBank[];
    others: OtherBank[];
    /**
     * When the latest result there is to see ended, of the round or of a
     * scheduled sync of `others`. Not sent by an older server.
     */
    result_at?: string | null;
    /** What `banks` and `others` brought that this device had not shown. */
    transactions: {
        count: number;
        newest: SyncedTransaction[];
        url: string | null;
    };
}

/**
 * Whether a connection without transactions gave a balance: with one there is
 * something new, though the round brought no transactions.
 */
export function hasFreshBalances({ banks }: SyncRound): boolean {
    return banks.some(
        ({ state, brings_transactions, accounts }) =>
            state === 'done' &&
            !brings_transactions &&
            accounts.some(({ balance_after }) => balance_after !== null),
    );
}

/** Not when a broker or an exchange is among them. */
export function areAllBanks({ banks }: SyncRound): boolean {
    return banks.every(({ brings_transactions }) => brings_transactions);
}

/** Whether all it takes to bring back the broken ones is to reconnect them. */
export function onlyNeedsReconnecting({ banks }: SyncRound): boolean {
    return banks.every(
        ({ state, user_action }) =>
            state !== 'needs_user' || user_action === 'reconnect',
    );
}

interface AppOpenSync {
    /** Null while there is nothing to show. */
    round: SyncRound | null;
    /** The user has already seen the latest result, or there is none. */
    isViewed: boolean;
}

const NOTHING: AppOpenSync = { round: null, isViewed: false };

/**
 * Outside React: the header remounts on every visit, and asking again could
 * start another round.
 */
let snapshot = NOTHING;

/** Whose rounds this document asks about, once per document. */
let asking: { userId: string; since: number } | null = null;

let hasUnannouncedResult = false;

let isWatchingUser = false;

const listeners = new Set<() => void>();

function resultTime({ state, result_at, finished_at }: SyncRound): string {
    return (state !== 'running' && (result_at ?? finished_at)) || '';
}

/** Never when a time is missing. */
function isSeen(resultAt: string, userId: string): boolean {
    const seenUntil = readOwnedValue(SEEN_UNTIL_KEY, userId) ?? '';

    return Date.parse(resultAt) <= Date.parse(seenUntil);
}

function show(answer: SyncRound | null): void {
    // A server from before `others` doesn't send them.
    const round = answer && { ...answer, others: answer.others ?? [] };

    snapshot =
        round === null ||
        round.banks.length + round.others.length === 0 ||
        asking === null
            ? NOTHING
            : {
                  round,
                  isViewed:
                      round.state !== 'running' &&
                      (resultTime(round) === '' ||
                          isSeen(resultTime(round), asking.userId)),
              };
    listeners.forEach((listener) => listener());
}

/**
 * Asks how syncing the user's banks on open is going, and keeps asking while it
 * runs. Only the first call in a document does anything.
 */
export function followAppOpenSync(userId: string): void {
    if (asking?.userId === userId) {
        return;
    }

    if (!isWatchingUser) {
        isWatchingUser = true;
        router.on('navigate', (event) => {
            const { auth } = event.detail.page.props as Partial<SharedData>;

            // Signed out, or someone else signed in: not theirs to see.
            if (asking !== null && auth?.user?.id !== asking.userId) {
                asking = null;
                hasUnannouncedResult = false;
                show(null);
            }
        });
    }

    asking = { userId, since: Date.now() };
    show(null);
    void ask(asking);
}

async function ask(current: NonNullable<typeof asking>): Promise<void> {
    const wasRunning = () => snapshot.round?.state === 'running';

    if (Date.now() - current.since > LAST_SAFE_ASK_MS) {
        show(null);

        return;
    }

    try {
        const { data, headers } = await axios.get(STATUS_URL, {
            timeout: REQUEST_TIMEOUT_MS,
            params: {
                seen_until: readOwnedValue(SEEN_UNTIL_KEY, current.userId),
            },
        });

        if (asking !== current) {
            return;
        }

        if (data?.state === 'finished') {
            const isNews =
                wasRunning() || endedAfterPageLoad(data, headers.date);

            hasUnannouncedResult = isNews;
            show(data);

            if (isNews) {
                refreshShownPage();
            }

            return;
        }

        if (data?.state !== 'running') {
            show(data?.state === 'none' ? data : null);

            return;
        }

        show(data);
    } catch (error) {
        if (asking !== current) {
            return;
        }

        // Refused, not out of reach: asking again would not help.
        if (
            axios.isAxiosError(error) &&
            error.response !== undefined &&
            error.response.status < 500
        ) {
            show(null);

            return;
        }
    }

    if (Date.now() - current.since > GIVE_UP_AFTER_MS) {
        show(null);

        return;
    }

    window.setTimeout(() => {
        if (asking === current) {
            void ask(current);
        }
    }, POLL_INTERVAL_MS);
}

/**
 * Whether a round already over at the first answer ended while this document
 * was loading, so its page was drawn without what the round brought. Both times
 * are the server's: the user's clock may be wrong.
 */
function endedAfterPageLoad(round: SyncRound, answeredAt: unknown): boolean {
    const sinceEnd =
        Date.parse(String(answeredAt)) - Date.parse(round.finished_at ?? '');

    // Whole seconds on the server's side.
    return sinceEnd <= performance.now() + 1_000;
}

/** The user has the result in front of them. */
export function markSyncViewed(): void {
    const { round, isViewed } = snapshot;

    if (
        round === null ||
        round.state === 'running' ||
        isViewed ||
        asking === null
    ) {
        return;
    }

    const resultAt = resultTime(round);

    // Another tab may have shown a later one.
    if (!isSeen(resultAt, asking.userId)) {
        writeOwnedValue(SEEN_UNTIL_KEY, asking.userId, resultAt);
    }

    snapshot = { round, isViewed: true };
    listeners.forEach((listener) => listener());
}

/** Whether there is a result to read out: true once per round. */
export function takeSyncAnnouncement(): boolean {
    const hadResult = hasUnannouncedResult;

    hasUnannouncedResult = false;

    return hadResult;
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);

    return () => {
        listeners.delete(listener);
    };
}

export function useAppOpenSync(): AppOpenSync {
    return useSyncExternalStore(
        subscribe,
        () => snapshot,
        () => NOTHING,
    );
}
