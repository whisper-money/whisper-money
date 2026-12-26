import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useJsonResources } from './use-json-resources';

const stored = vi.hoisted(() => new Map<string, unknown>());
const setRequestFailed = vi.hoisted(() => vi.fn());
const notShowing = vi.hoisted(() => vi.fn());
const showingCachedJson = vi.hoisted(() => vi.fn(() => notShowing));

vi.mock('@/lib/offline/install-offline-page-cache', () => ({
    cachedJson: (url: string) =>
        stored.has(url)
            ? { answer: stored.get(url), cachedAt: 1_000 }
            : undefined,
    storeJson: (url: string, answer: unknown) => stored.set(url, answer),
}));
vi.mock('@/lib/offline/offline-status', () => ({
    setRequestFailed,
    showingCachedJson,
}));

const answer = (body: unknown, status = 200) => ({
    ok: status === 200,
    status,
    json: async () => body,
});

describe('useJsonResources', () => {
    let fetchMock: ReturnType<typeof vi.fn>;

    beforeEach(() => {
        stored.clear();
        vi.clearAllMocks();
        fetchMock = vi.fn();
        vi.stubGlobal('fetch', fetchMock);
        vi.spyOn(console, 'error').mockImplementation(() => {});
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });

    it('has the stored answers on the first render, then the fresh ones', async () => {
        stored.set('/november', 1);
        fetchMock.mockResolvedValue(answer(2));
        const renders: unknown[] = [];

        const { result } = renderHook(() => {
            const resource = useJsonResources(['/november']);
            renders.push([resource.data, resource.isLoading]);

            return resource;
        });

        expect(renders[0]).toEqual([[1], false]);
        expect(showingCachedJson).toHaveBeenCalledWith(1_000);
        expect(notShowing).not.toHaveBeenCalled();
        await waitFor(() => expect(result.current.data).toEqual([2]));
        expect(notShowing).toHaveBeenCalledOnce();
        expect(stored.get('/november')).toBe(2);
    });

    it('waits when any of the answers is missing', () => {
        stored.set('/a', 1);
        fetchMock.mockReturnValue(new Promise(() => {}));

        const { result } = renderHook(() => useJsonResources(['/a', '/b']));

        expect(result.current.isLoading).toBe(true);
        expect(result.current.data).toBeNull();
    });

    it('loads another month rather than passing off the last one', async () => {
        fetchMock.mockResolvedValueOnce(answer(11));
        const { result, rerender } = renderHook(
            ({ url }) => useJsonResources([url]),
            { initialProps: { url: '/november' } },
        );
        await waitFor(() => expect(result.current.isLoading).toBe(false));

        fetchMock.mockReturnValue(new Promise(() => {}));
        rerender({ url: '/october' });
        expect(result.current.isLoading).toBe(true);

        rerender({ url: '/november' });
        expect(result.current).toMatchObject({ data: [11], isLoading: false });
    });

    it('keeps the stored answer out of reach, and asks again once back', async () => {
        stored.set('/november', 1);
        fetchMock.mockRejectedValueOnce(new TypeError('Failed to fetch'));
        const { result } = renderHook(() => useJsonResources(['/november']));

        await waitFor(() =>
            expect(setRequestFailed).toHaveBeenCalledWith(true),
        );
        expect(result.current).toMatchObject({ data: [1], hasError: false });

        fetchMock.mockResolvedValue(answer(2));
        act(() => void window.dispatchEvent(new Event('online')));
        await waitFor(() => expect(result.current.data).toEqual([2]));
    });

    it('does not ask forever for what keeps dying with the server up', async () => {
        stored.set('/november', 1);
        fetchMock.mockRejectedValue(new TypeError('Failed to fetch'));
        // What installConnectionRecovery() does as soon as its probe answers.
        setRequestFailed.mockImplementation(() =>
            setTimeout(() => window.dispatchEvent(new Event('online'))),
        );

        const { result } = renderHook(() => useJsonResources(['/november']));

        await waitFor(() => expect(result.current.hasError).toBe(true));
        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it('drops the stored answer when the server refuses to give a new one', async () => {
        stored.set('/november', 1);
        fetchMock.mockResolvedValue(answer({ message: 'Server Error' }, 500));

        const { result } = renderHook(() => useJsonResources(['/november']));

        await waitFor(() => expect(result.current.hasError).toBe(true));
        expect(result.current.data).toBeNull();
    });
});
