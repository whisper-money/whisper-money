import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SyncRound } from './app-open-sync';

const refreshShownPage = vi.fn();
const get = vi.fn();
let navigate: (userId?: string) => void;
/** A document lives on between tests, listening to the events of the next ones. */
let closeDocuments: (typeof navigate)[] = [];

const NOW = new Date('2026-12-27T10:00:00Z');

function round(overrides: Partial<SyncRound> = {}): SyncRound {
    return {
        state: 'running',
        id: 'round-1',
        started_at: '2026-12-27T10:00:00Z',
        finished_at: null,
        banks: [
            {
                id: 'bank-1',
                name: 'Alpha',
                logo: null,
                state: 'waiting',
                brings_transactions: true,
                user_action: 'reconnect',
                new_transactions: 0,
                accounts: [],
            },
        ],
        others: [],
        transactions: { count: 0, newest: [], url: null },
        ...overrides,
    };
}

const finished = (finishedAt = '2026-12-27T10:00:05Z') =>
    round({ state: 'finished', finished_at: finishedAt });

const NONE = { state: 'none', id: null, banks: [] };

const answer = (data: unknown, date = NOW.toUTCString()) =>
    Promise.resolve({ data, headers: { date } });

/** A document just loaded: the module's state starts over. */
async function loadDocument() {
    vi.resetModules();
    vi.doMock('axios', () => ({
        default: {
            get,
            isAxiosError: (error: { isAxiosError?: boolean }) =>
                error.isAxiosError === true,
        },
    }));
    vi.doMock('@inertiajs/react', () => ({
        router: {
            on: (
                _: string,
                listener: (event: { detail: { page: unknown } }) => void,
            ) => {
                navigate = (userId) =>
                    listener({
                        detail: {
                            page: {
                                props: {
                                    auth: {
                                        user: userId ? { id: userId } : null,
                                    },
                                },
                            },
                        },
                    });
                closeDocuments.push(navigate);
            },
        },
    }));
    vi.doMock('./offline/install-offline-page-cache', () => ({
        refreshShownPage,
    }));

    const store = await import('./app-open-sync');
    const { setBrowserOnline } = await import('./offline/offline-status');
    const { renderHook } = await import('@testing-library/react');
    const { result } = renderHook(() => store.useAppOpenSync());

    return { ...store, shown: result, setBrowserOnline };
}

function setVisibility(state: DocumentVisibilityState) {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state);
    document.dispatchEvent(new Event('visibilitychange'));
}

async function wait(ms: number) {
    const { act } = await import('@testing-library/react');
    await act(() => vi.advanceTimersByTimeAsync(ms));
}

beforeEach(() => {
    vi.useFakeTimers({ now: NOW });
    vi.spyOn(performance, 'now').mockReturnValue(500);
    localStorage.clear();
    get.mockReset();
    refreshShownPage.mockReset();
});

afterEach(() => {
    closeDocuments.forEach((close) => close(undefined));
    closeDocuments = [];
    vi.useRealTimers();
    vi.restoreAllMocks();
});

describe('asking', () => {
    it('asks once per document, however often the header mounts', async () => {
        get.mockImplementation(() => answer(NONE));
        const { followAppOpenSync, shown } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(0);
        navigate('user-1');
        followAppOpenSync('user-1');
        await wait(60_000);

        expect(get).toHaveBeenCalledOnce();
        expect(get.mock.calls[0][0]).toBe('/open-banking/app-open-sync/status');
        expect(shown.current.round).toBeNull();
    });

    it('polls while the round runs, across visits, and stops when it ends', async () => {
        get.mockImplementationOnce(() => answer(round()));
        get.mockImplementationOnce(() => answer(round()));
        get.mockImplementation(() => answer(finished()));
        const { followAppOpenSync, shown } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(0);
        expect(shown.current.round?.state).toBe('running');

        navigate('user-1');
        followAppOpenSync('user-1');
        expect(shown.current.round?.state).toBe('running');

        await wait(60_000);
        expect(get).toHaveBeenCalledTimes(3);
        expect(shown.current.round?.state).toBe('finished');
        expect(refreshShownPage).toHaveBeenCalledOnce();
    });

    it('keeps the round on screen through failed requests', async () => {
        get.mockImplementationOnce(() => answer(round()));
        get.mockImplementationOnce(() => Promise.reject(new Error('offline')));
        get.mockImplementationOnce(() =>
            Promise.reject({ isAxiosError: true, response: { status: 503 } }),
        );
        get.mockImplementation(() => answer(finished()));
        const { followAppOpenSync, shown } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(4_000);
        expect(shown.current.round?.state).toBe('running');

        await wait(2_000);
        expect(shown.current.round?.state).toBe('finished');
    });

    it('does not insist when the server refuses', async () => {
        get.mockImplementation(() =>
            Promise.reject({ isAxiosError: true, response: { status: 404 } }),
        );
        const { followAppOpenSync } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(60_000);

        expect(get).toHaveBeenCalledOnce();
    });

    it('gives up after its deadline, leaving nothing spinning', async () => {
        get.mockImplementation(() => answer(round()));
        const { followAppOpenSync, shown } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(149_000);
        expect(shown.current.round).not.toBeNull();

        await wait(5_000);
        expect(shown.current.round).toBeNull();

        const asked = get.mock.calls.length;
        await wait(600_000);
        expect(get).toHaveBeenCalledTimes(asked);
    });

    it('asks again when the device slept in the middle of a round', async () => {
        get.mockImplementationOnce(() => answer(round()));
        get.mockImplementation(() => answer(finished()));
        const { followAppOpenSync, shown } = await loadDocument();
        followAppOpenSync('user-1');
        await wait(0);

        vi.setSystemTime(NOW.getTime() + 60 * 60_000);
        await wait(2_000);

        expect(get).toHaveBeenCalledTimes(2);
        expect(shown.current.round?.state).toBe('finished');
    });

    it('forgets the round when the user signs out', async () => {
        get.mockImplementation(() => answer(round()));
        const { followAppOpenSync, shown } = await loadDocument();
        followAppOpenSync('user-1');
        await wait(0);

        navigate(undefined);
        await wait(60_000);

        expect(shown.current.round).toBeNull();
        expect(get).toHaveBeenCalledOnce();
    });
});

describe('coming back', () => {
    const MINUTE = 60_000;
    const open = async (data: unknown) => {
        get.mockImplementation(() => answer(data));
        const store = await loadDocument();
        store.followAppOpenSync('user-1');
        await wait(0);
        get.mockClear();

        return store;
    };

    it('asks again after a while hidden, and refreshes the page without a round', async () => {
        await open(NONE);

        setVisibility('hidden');
        await wait(5 * MINUTE);
        expect(get).not.toHaveBeenCalled();

        setVisibility('visible');
        window.dispatchEvent(new Event('pageshow'));
        await wait(MINUTE);

        expect(get).toHaveBeenCalledOnce();
        expect(refreshShownPage).toHaveBeenCalledOnce();
    });

    it('asks for nothing after a few seconds', async () => {
        const { setBrowserOnline } = await open(NONE);

        setVisibility('hidden');
        await wait(20_000);
        setVisibility('visible');
        setBrowserOnline(false);
        await wait(20_000);
        setBrowserOnline(true);
        await wait(MINUTE);

        expect(get).not.toHaveBeenCalled();
        expect(refreshShownPage).not.toHaveBeenCalled();
    });

    it('keeps the last result, seen as it was, until the new round', async () => {
        const { shown, markSyncViewed } = await open(finished());
        markSyncViewed();
        refreshShownPage.mockClear();
        setVisibility('hidden');
        await wait(40 * MINUTE);

        let respond: (answer: unknown) => void = () => {};
        get.mockImplementationOnce(
            () => new Promise((resolve) => (respond = resolve)),
        );
        setVisibility('visible');
        await wait(1_000);
        expect(shown.current.round?.state).toBe('finished');
        expect(shown.current.isViewed).toBe(true);

        respond({ data: round({ id: 'round-2' }), headers: {} });
        await wait(0);
        expect(shown.current.round?.state).toBe('running');
        expect(refreshShownPage).toHaveBeenCalledOnce();

        get.mockImplementation(() =>
            answer({ ...finished('2026-12-27T10:41:00Z'), id: 'round-2' }),
        );
        await wait(2_000);
        expect(shown.current.isViewed).toBe(false);
        expect(refreshShownPage).toHaveBeenCalledTimes(2);
    });

    it('keeps the last result when the server does not answer', async () => {
        const { shown } = await open(finished());
        setVisibility('hidden');
        await wait(5 * MINUTE);
        get.mockImplementation(() => Promise.reject(new Error('down')));
        setVisibility('visible');
        await wait(5 * MINUTE);

        expect(shown.current.round?.state).toBe('finished');
    });

    it('puts off a round in progress while away, and takes it up at once', async () => {
        const { shown } = await open(round());

        setVisibility('hidden');
        await wait(30_000);
        expect(get).not.toHaveBeenCalled();

        get.mockImplementation(() => answer(finished()));
        setVisibility('visible');
        await wait(0);

        expect(get).toHaveBeenCalledOnce();
        expect(shown.current.round?.state).toBe('finished');
    });

    it('leaves no round spinning without a connection', async () => {
        const { shown, setBrowserOnline } = await open(round());
        setBrowserOnline(false);
        await wait(3 * MINUTE);

        expect(shown.current.round).toBeNull();
    });

    it('keeps the round it left running until it hears of it, unless offline', async () => {
        const { shown, setBrowserOnline } = await open(round());
        setVisibility('hidden');
        await wait(5 * MINUTE);
        expect(shown.current.round?.state).toBe('running');

        setBrowserOnline(false);
        setVisibility('visible');
        await wait(0);
        expect(shown.current.round).toBeNull();
    });

    it('asks nothing when opened offline until there is a connection', async () => {
        get.mockImplementation(() => answer(NONE));
        const { followAppOpenSync, setBrowserOnline } = await loadDocument();
        setBrowserOnline(false);
        followAppOpenSync('user-1');
        await wait(10 * MINUTE);
        expect(get).not.toHaveBeenCalled();

        setBrowserOnline(true);
        // The page cache has its turn first, or it would remount the page.
        expect(refreshShownPage).not.toHaveBeenCalled();
        await wait(MINUTE);
        expect(get).toHaveBeenCalledOnce();
        expect(refreshShownPage).toHaveBeenCalledOnce();
    });

    it('counts once when the connection comes back after the user', async () => {
        const { setBrowserOnline } = await open(NONE);

        setVisibility('hidden');
        setBrowserOnline(false);
        await wait(5 * MINUTE);
        setVisibility('visible');
        await wait(0);
        expect(get).not.toHaveBeenCalled();

        setBrowserOnline(true);
        await wait(MINUTE);
        expect(get).toHaveBeenCalledOnce();
        expect(refreshShownPage).toHaveBeenCalledOnce();
    });

    it('asks nothing for whoever signed out', async () => {
        await open(NONE);
        navigate(undefined);

        setVisibility('hidden');
        await wait(5 * MINUTE);
        setVisibility('visible');
        await wait(MINUTE);

        expect(get).not.toHaveBeenCalled();
        expect(refreshShownPage).not.toHaveBeenCalled();
    });
});

describe('the connections no round asked', () => {
    const others = [
        {
            id: 'bank-2',
            name: 'Beta',
            logo: null,
            updated_at: '2026-12-27T09:48:00Z',
            accounts: [],
        },
    ];

    it('are shown quietly without a round, asking once', async () => {
        get.mockImplementation(() => answer({ ...NONE, others }));
        const { followAppOpenSync, shown, takeSyncAnnouncement } =
            await loadDocument();

        followAppOpenSync('user-1');
        await wait(60_000);

        expect(shown.current.round?.others).toEqual(others);
        expect(shown.current.isViewed).toBe(true);
        expect(get).toHaveBeenCalledOnce();
        expect(refreshShownPage).not.toHaveBeenCalled();
        expect(takeSyncAnnouncement()).toBe(false);
    });

    it('may be missing from the answer of an older server', async () => {
        get.mockImplementation(() => answer({ ...round(), others: undefined }));
        const { followAppOpenSync, shown } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(0);

        expect(shown.current.round?.others).toEqual([]);
    });
});

describe('what scheduled syncs brought', () => {
    const others = [
        {
            id: 'bank-2',
            name: 'Beta',
            logo: null,
            updated_at: '2026-12-27T09:48:00Z',
            new_transactions: 7,
            accounts: [],
        },
    ];
    const news = (resultAt: string | null, overrides = {}) => ({
        ...NONE,
        others,
        result_at: resultAt,
        transactions: { count: 7, newest: [], url: null },
        ...overrides,
    });
    const load = async (data: unknown) => {
        get.mockImplementation(() => answer(data));
        const store = await loadDocument();
        store.followAppOpenSync('user-1');
        await wait(0);

        return store;
    };
    const lastAsked = () => get.mock.lastCall?.[1].params.seen_until;

    it('is news without a round, until seen or something newer comes', async () => {
        const first = await load(news('2026-12-27T09:48:00Z'));
        expect(lastAsked()).toBeNull();
        expect(first.shown.current.isViewed).toBe(false);
        first.markSyncViewed();

        const reloaded = await load(news('2026-12-27T09:48:00Z'));
        expect(lastAsked()).toBe('2026-12-27T09:48:00Z');
        expect(reloaded.shown.current.isViewed).toBe(true);

        const newer = await load(news('2026-12-27T09:58:00Z'));
        expect(newer.shown.current.isViewed).toBe(false);
    });

    it('is not brought back by the end of the round it was seen in', async () => {
        const first = await load(
            news('2026-12-27T09:50:00Z', {
                state: 'finished',
                id: 'round-1',
                finished_at: '2026-12-27T09:50:00Z',
            }),
        );
        first.markSyncViewed();

        const later = await load(news('2026-12-27T09:48:00Z'));
        expect(later.shown.current.isViewed).toBe(true);
    });

    it('is not brought back by a tab that shows an older one', async () => {
        const older = await load(news('2026-12-27T09:48:00Z'));
        const newer = await load(news('2026-12-27T09:58:00Z'));
        newer.markSyncViewed();
        older.markSyncViewed();
        await load(NONE);

        expect(lastAsked()).toBe('2026-12-27T09:58:00Z');
    });
});

describe('a result', () => {
    it('is read out once', async () => {
        get.mockImplementationOnce(() => answer(round()));
        get.mockImplementation(() => answer(finished()));
        const { followAppOpenSync, takeSyncAnnouncement } =
            await loadDocument();
        followAppOpenSync('user-1');
        await wait(0);
        expect(takeSyncAnnouncement()).toBe(false);

        await wait(2_000);
        expect(takeSyncAnnouncement()).toBe(true);
        expect(takeSyncAnnouncement()).toBe(false);
    });

    it('stays viewed after a reload, until another round', async () => {
        get.mockImplementation(() => answer(finished('2026-12-27T09:50:00Z')));
        const first = await loadDocument();
        first.followAppOpenSync('user-1');
        await wait(0);
        expect(first.shown.current.isViewed).toBe(false);
        first.markSyncViewed();

        const reloaded = await loadDocument();
        reloaded.followAppOpenSync('user-1');
        await wait(0);
        expect(reloaded.shown.current.isViewed).toBe(true);
        expect(reloaded.takeSyncAnnouncement()).toBe(false);
        expect(refreshShownPage).not.toHaveBeenCalled();

        get.mockImplementation(() =>
            answer({ ...finished('2026-12-27T09:55:00Z'), id: 'round-2' }),
        );
        const next = await loadDocument();
        next.followAppOpenSync('user-1');
        await wait(0);
        expect(next.shown.current.isViewed).toBe(false);
    });

    it('refreshes a page drawn before a round that was already over when asked', async () => {
        vi.spyOn(performance, 'now').mockReturnValue(4_000);
        get.mockImplementation(() => answer(finished('2026-12-27T09:59:57Z')));
        const { followAppOpenSync } = await loadDocument();

        followAppOpenSync('user-1');
        await wait(0);

        expect(refreshShownPage).toHaveBeenCalledOnce();
    });
});
