import { type UserWidgetDefinition } from '@/types/dashboard';
import { renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useLazyWidgetDataStore } from './use-lazy-widget-data-store';

/** Only what the store reads: the widget and its revision. */
function definition(id: string, revision = 1): UserWidgetDefinition {
    return { id, revision } as UserWidgetDefinition;
}

function answering(status: number, body: unknown) {
    return {
        ok: status < 400,
        status,
        json: () => Promise.resolve(body),
    };
}

describe('useLazyWidgetDataStore', () => {
    const fetchMock = vi.fn();

    beforeEach(() => {
        fetchMock
            .mockReset()
            .mockResolvedValue(
                answering(200, { status: 200, body: { data: ['row'] } }),
            );
        vi.stubGlobal('fetch', fetchMock);
    });

    afterEach(() => vi.unstubAllGlobals());

    function hostFor(widgets: Record<string, UserWidgetDefinition>, id = 'a') {
        const { result, rerender } = renderHook(
            ({ widgets }) => useLazyWidgetDataStore(widgets),
            { initialProps: { widgets } },
        );

        return {
            host: () => result.current(id),
            rerender: (next: Record<string, UserWidgetDefinition>) =>
                rerender({ widgets: next }),
        };
    }

    it('reads the call through the gateway, with the params as JSON', async () => {
        const { host } = hostFor({ a: definition('a') });

        await expect(
            host().load('year', { from: '2025-12-01' }),
        ).resolves.toEqual({ data: ['row'] });

        const url = new URL(fetchMock.mock.calls[0][0], 'http://x');
        expect(url.pathname).toBe('/widgets/a/data/year');
        expect(JSON.parse(url.searchParams.get('params')!)).toEqual({
            from: '2025-12-01',
        });
    });

    it('sends no params when there are none', async () => {
        const { host } = hostFor({ a: definition('a') });

        await host().load('year', {});

        expect(fetchMock.mock.calls[0][0]).toBe('/widgets/a/data/year');
    });

    it('reads the same call with the same params once for the page', async () => {
        const { host } = hostFor({ a: definition('a') });

        await Promise.all([
            host().load('year', { from: 'a', to: 'b' }),
            host().load('year', { to: 'b', from: 'a' }),
        ]);
        await host().load('year', { from: 'a', to: 'b' });
        await host().load('year', { from: 'c', to: 'b' });

        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it('reads anew for a new revision of the widget', async () => {
        const { host, rerender } = hostFor({ a: definition('a') });

        await host().load('year', {});
        rerender({ a: definition('a', 2) });
        await host().load('year', {});

        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it("fails with the API's message when the call is refused, and retries it next time", async () => {
        fetchMock.mockResolvedValueOnce(
            answering(200, {
                status: 422,
                body: { message: 'The from field must be a date.' },
            }),
        );
        const { host } = hostFor({ a: definition('a') });

        await expect(host().load('year', { from: 'x' })).rejects.toThrow(
            'The from field must be a date.',
        );
        await expect(host().load('year', { from: 'x' })).resolves.toEqual({
            data: ['row'],
        });
    });

    it("fails with the server's message when it refuses the params", async () => {
        fetchMock.mockResolvedValueOnce(
            answering(422, {
                message: 'GET /transactions has no parameter "endpoint".',
            }),
        );
        const { host } = hostFor({ a: definition('a') });

        await expect(
            host().load('year', { endpoint: 'GET /spaces' }),
        ).rejects.toThrow('GET /transactions has no parameter "endpoint".');
    });

    it('fails for a widget that is not on the page', async () => {
        const { host } = hostFor({ a: definition('a') }, 'b');

        await expect(host().load('year', {})).rejects.toThrow();
        expect(fetchMock).not.toHaveBeenCalled();
    });
});
