import type { SharedData } from '@/types';
import type { BankingConnectionUserAction } from '@/types/banking';
import { router } from '@inertiajs/react';
import axios from 'axios';
import { useSyncExternalStore } from 'react';
import { refreshShownPage } from './offline/install-offline-page-cache';
import {
    getOfflineStatus,
    subscribeToOfflineStatus,
} from './offline/offline-status';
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
 * Coming back after this long counts as opening the app again. Less is a look at
 * another app, or a tunnel. Whether the banks are due is for the server to say.
 */
const AWAY_MS = 60_000;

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
 * Outside React: the header remounts on every visit, and moving around the app
 * is not opening it.
 */
let snapshot = NOTHING;

interface Asking {
    userId: string;
    /** Epoch ms. */
    since: number;
    /** When the page on screen was asked for, on the clock of `performance.now()`. */
    pageAskedAt: number;
    /** Put off until the user is back. */
    isWaiting: boolean;
}

/** Whose rounds this document asks about: replaced each time the app is opened. */
let asking: Asking | null = null;

/**
 * Since when the app is out of sight or out of reach of the server, epoch ms.
 * Null while it is neither.
 */
let awaySince: number | null = null;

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
 * runs. It asks again when they come back to the app, which counts as opening
 * it; calling this again does not.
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
        watchAbsences();
    }

    asking = { userId, since: Date.now(), pageAskedAt: 0, isWaiting: false };
    show(null);
    void ask(asking);
}

/**
 * The events of coming back fire together and in any order, so each one only
 * looks at whether the user is back: the last one that was missing finds out.
 */
function watchAbsences(): void {
    noticeAbsence();
    document.addEventListener('visibilitychange', noticeAbsence);
    window.addEventListener('pagehide', () => {
        awaySince ??= Date.now();
    });
    window.addEventListener('pageshow', noticeAbsence);
    // Later: the page cache first refreshes, on the same event, what it drew
    // from the device.
    subscribeToOfflineStatus(() => queueMicrotask(noticeAbsence));
}

function noticeAbsence(): void {
    if (document.visibilityState === 'hidden' || !getOfflineStatus().isOnline) {
        awaySince ??= Date.now();
        giveUpWaiting();

        return;
    }

    if (awaySince === null) {
        return;
    }

    const wasLong = Date.now() - awaySince >= AWAY_MS;
    awaySince = null;

    if (wasLong) {
        openAgain();
    } else if (asking?.isWaiting) {
        asking = { ...asking, since: Date.now(), isWaiting: false };
        void ask(asking);
    }
}

/**
 * The user is back after a while: refreshes their page, which another device or
 * a scheduled sync may have left behind, and asks for a round. What the chip
 * shows stays until there is an answer.
 */
function openAgain(): void {
    if (asking === null) {
        return;
    }

    asking = {
        userId: asking.userId,
        since: Date.now(),
        pageAskedAt: performance.now(),
        isWaiting: false,
    };
    refreshShownPage();
    void ask(asking);
}

/** No answer is coming: a result stays, but nothing is left spinning. */
function stopSpinning(): void {
    if (snapshot.round?.state === 'running') {
        show(null);
    }
}

/** Out of sight nobody sees it spin, and it is taken up on coming back. */
function giveUpWaiting(): void {
    if (
        asking?.isWaiting &&
        document.visibilityState === 'visible' &&
        Date.now() - asking.since >= GIVE_UP_AFTER_MS
    ) {
        stopSpinning();
    }
}

async function ask(current: Asking): Promise<void> {
    const wasRunning = () => snapshot.round?.state === 'running';

    if (awaySince !== null) {
        current.isWaiting = true;
        window.setTimeout(
            giveUpWaiting,
            current.since + GIVE_UP_AFTER_MS - Date.now(),
        );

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
                wasRunning() ||
                endedAfterPageWasAsked(data, headers.date, current);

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
            stopSpinning();

            return;
        }
    }

    if (Date.now() - current.since > GIVE_UP_AFTER_MS) {
        stopSpinning();

        return;
    }

    const dueAt = Date.now() + POLL_INTERVAL_MS;

    window.setTimeout(() => {
        if (asking !== current) {
            return;
        }

        // The device slept with the app in front, which no event tells.
        if (awaySince === null && Date.now() - dueAt >= AWAY_MS) {
            openAgain();
        } else {
            void ask(current);
        }
    }, POLL_INTERVAL_MS);
}

/**
 * Whether a round already over at the first answer ended while the page was
 * loading, so it was drawn without what the round brought. Both times are the
 * server's: the user's clock may be wrong.
 */
function endedAfterPageWasAsked(
    round: SyncRound,
    answeredAt: unknown,
    { pageAskedAt }: Asking,
): boolean {
    const sinceEnd =
        Date.parse(String(answeredAt)) - Date.parse(round.finished_at ?? '');

    // Whole seconds on the server's side.
    return sinceEnd <= performance.now() - pageAskedAt + 1_000;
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
