import { type UserWidgetDefinition } from '@/types/dashboard';
import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useWidgetStateStore } from './use-widget-state-store';

const { toastError } = vi.hoisted(() => ({ toastError: vi.fn() }));

vi.mock('sonner', () => ({ toast: { error: toastError } }));

function definitions(
    state: Record<string, unknown>,
): Record<string, UserWidgetDefinition> {
    return {
        rent: {
            id: 'rent',
            name: 'Rent',
            revision: 1,
            js: '',
            manifest: { size: { width: '1/2', height: 'm' } },
            state,
            last_error: null,
            last_error_at: null,
            revisions: [],
        },
    };
}

/** A fetch whose answers the test settles one by one. */
function deferredFetch() {
    const pending: { body: unknown; resolve: (ok: boolean) => void }[] = [];
    const fetchMock = vi.fn(
        (_url: string, init: RequestInit) =>
            new Promise<Response>((resolve) => {
                pending.push({
                    body: JSON.parse(init.body as string),
                    resolve: (ok) =>
                        resolve(
                            new Response(
                                JSON.stringify(ok ? {} : { message: 'No.' }),
                                { status: ok ? 200 : 422 },
                            ),
                        ),
                });
            }),
    );
    vi.stubGlobal('fetch', fetchMock);

    return { fetchMock, pending };
}

function write(
    host: ReturnType<ReturnType<typeof useWidgetStateStore>>,
    key: string,
    value: unknown,
): boolean {
    let took = false;
    act(() => {
        took = host.write!(key, () => value);
    });

    return took;
}

describe('useWidgetStateStore', () => {
    beforeEach(() => {
        toastError.mockClear();
        vi.spyOn(console, 'warn').mockImplementation(() => {});
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });

    it('draws a write at once and saves it with a PATCH of that key', async () => {
        const { fetchMock, pending } = deferredFetch();
        const loaded = definitions({ note: '', months: [] });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        expect(write(result.current('rent'), 'months', ['2026-08'])).toBe(true);

        expect(result.current('rent').values).toEqual({
            note: '',
            months: ['2026-08'],
        });
        await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
        expect(fetchMock.mock.calls[0][0]).toBe('/widgets/rent/state');
        expect(fetchMock.mock.calls[0][1].method).toBe('PATCH');
        expect(pending[0].body).toEqual({ key: 'months', value: ['2026-08'] });

        await act(async () => pending[0].resolve(true));

        expect(result.current('rent').values.months).toEqual(['2026-08']);
        expect(toastError).not.toHaveBeenCalled();
    });

    it('takes a refused write back and says so', async () => {
        const { pending } = deferredFetch();
        const loaded = definitions({ note: 'before' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        write(result.current('rent'), 'note', 'after');
        expect(result.current('rent').values.note).toBe('after');

        await waitFor(() => expect(pending).toHaveLength(1));
        await act(async () => pending[0].resolve(false));

        await waitFor(() =>
            expect(result.current('rent').values.note).toBe('before'),
        );
        expect(toastError).toHaveBeenCalledWith(
            'The widget could not save that change.',
        );
    });

    it('sends the writes of one key in order, so the last one is kept', async () => {
        const { fetchMock, pending } = deferredFetch();
        const loaded = definitions({ note: '' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        write(result.current('rent'), 'note', 'first');
        write(result.current('rent'), 'note', 'second');

        // The second waits for the first to be answered.
        await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
        await act(async () => pending[0].resolve(true));
        await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2));
        expect(pending[1].body).toEqual({ key: 'note', value: 'second' });
        await act(async () => pending[1].resolve(true));

        expect(result.current('rent').values.note).toBe('second');
    });

    it('does not take back a newer write when an older one fails', async () => {
        const { pending } = deferredFetch();
        const loaded = definitions({ note: '' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        write(result.current('rent'), 'note', 'first');
        write(result.current('rent'), 'note', 'second');
        await waitFor(() => expect(pending).toHaveLength(1));
        await act(async () => pending[0].resolve(false));
        await waitFor(() => expect(pending).toHaveLength(2));
        await act(async () => pending[1].resolve(true));

        expect(result.current('rent').values.note).toBe('second');
    });

    it('takes a failed write back to what the server holds, never to an unsaved value', async () => {
        const { pending } = deferredFetch();
        const loaded = definitions({ note: 'saved' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        write(result.current('rent'), 'note', 'first');
        write(result.current('rent'), 'note', 'second');
        await waitFor(() => expect(pending).toHaveLength(1));
        await act(async () => pending[0].resolve(false));
        await waitFor(() => expect(pending).toHaveLength(2));
        await act(async () => pending[1].resolve(false));

        await waitFor(() =>
            expect(result.current('rent').values.note).toBe('saved'),
        );
    });

    it('gives the update the latest value, writes of the same click included', () => {
        deferredFetch();
        const loaded = definitions({ months: ['a'] });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));
        const host = result.current('rent');

        act(() => {
            host.write!('months', (months) => [...(months as string[]), 'b']);
            host.write!('months', (months) => [...(months as string[]), 'c']);
        });

        expect(result.current('rent').values.months).toEqual(['a', 'b', 'c']);
    });

    it('takes the values of a new page load once its writes are saved', async () => {
        const { pending } = deferredFetch();
        const { result, rerender } = renderHook(
            ({ loaded }) => useWidgetStateStore(loaded, true),
            { initialProps: { loaded: definitions({ note: '' }) } },
        );

        write(result.current('rent'), 'note', 'mine');
        await waitFor(() => expect(pending).toHaveLength(1));
        await act(async () => pending[0].resolve(true));

        // The agent wrote it since: the reload brings its value.
        rerender({ loaded: definitions({ note: 'agent' }) });

        await waitFor(() =>
            expect(result.current('rent').values.note).toBe('agent'),
        );
    });

    it('gives no way to write while the dashboard only reads it', () => {
        const fetchMock = vi.fn();
        vi.stubGlobal('fetch', fetchMock);
        const loaded = definitions({ note: 'x' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, false));

        expect(result.current('rent')).toEqual({ values: { note: 'x' } });
        expect(result.current('rent').write).toBeUndefined();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it('refuses undefined, which is no value to keep', () => {
        const fetchMock = vi.fn();
        vi.stubGlobal('fetch', fetchMock);
        const loaded = definitions({ note: 'x' });
        const { result } = renderHook(() => useWidgetStateStore(loaded, true));

        expect(write(result.current('rent'), 'note', undefined)).toBe(false);
        expect(result.current('rent').values.note).toBe('x');
        expect(fetchMock).not.toHaveBeenCalled();
    });
});
