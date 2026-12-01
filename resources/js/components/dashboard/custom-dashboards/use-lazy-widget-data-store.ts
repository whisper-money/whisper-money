import { lazy as lazyWidgetData } from '@/actions/App/Http/Controllers/Widgets/WidgetDataController';
import { type UserWidgetDefinition } from '@/types/dashboard';
import {
    lazyParamsKey,
    type LazyWidgetDataHost,
    type LazyWidgetDataParams,
} from '@/widgets/sdk/lazy-data';
import { useCallback, useMemo, useRef } from 'react';
import { type WidgetCallAnswer } from './use-user-widget-data';

const NOT_PLACED: LazyWidgetDataHost = {
    load: () => Promise.reject(new Error('The widget is not on this page.')),
};

function messageOf(body: unknown, status: number): string {
    return typeof body === 'object' &&
        body !== null &&
        'message' in body &&
        typeof body.message === 'string'
        ? body.message
        : `The call failed with status ${status}.`;
}

/**
 * One lazy call read through the gateway: its body, or an Error with the
 * reason the server (params it refused) or the API (the call's own answer)
 * gave.
 */
async function read(
    widgetId: string,
    name: string,
    params: LazyWidgetDataParams,
): Promise<unknown> {
    const url = lazyWidgetData.url(
        { widget: widgetId, key: name },
        {
            query:
                Object.keys(params).length > 0
                    ? { params: JSON.stringify(params) }
                    : undefined,
        },
    );
    const response = await fetch(url, {
        headers: { Accept: 'application/json' },
    });
    const body = (await response.json().catch(() => null)) as unknown;

    if (!response.ok) {
        throw new Error(messageOf(body, response.status));
    }

    const answer = body as WidgetCallAnswer;

    if (answer.status >= 400) {
        throw new Error(messageOf(answer.body, answer.status));
    }

    return answer.body;
}

/**
 * The lazy data of the user widgets on the dashboard
 * (`useLazyWidgetData()`), read when a widget loads it and kept for the
 * page's life: the same call with the same params, from any placement of the
 * widget, reuses what is loading or loaded instead of asking again. A
 * failed read is forgotten, so loading it again retries. A new revision of
 * the widget reads anew.
 */
export function useLazyWidgetDataStore(
    definitions: Record<string, UserWidgetDefinition> | undefined,
): (widgetId: string) => LazyWidgetDataHost {
    const reads = useRef(new Map<string, Promise<unknown>>());

    const load = useCallback(
        (
            widgetId: string,
            revision: number,
            name: string,
            params: LazyWidgetDataParams,
        ): Promise<unknown> => {
            const key = JSON.stringify([
                widgetId,
                revision,
                name,
                lazyParamsKey(params),
            ]);
            const cached = reads.current.get(key);

            if (cached !== undefined) {
                return cached;
            }

            const reading = read(widgetId, name, params);
            reads.current.set(key, reading);
            reading.catch(() => reads.current.delete(key));

            return reading;
        },
        [],
    );

    const hosts = useMemo(
        () =>
            Object.fromEntries(
                Object.values(definitions ?? {}).map(({ id, revision }) => [
                    id,
                    {
                        load: (name, params) =>
                            load(id, revision, name, params),
                    } satisfies LazyWidgetDataHost,
                ]),
            ),
        [definitions, load],
    );

    return useCallback(
        (widgetId: string) => hosts[widgetId] ?? NOT_PLACED,
        [hosts],
    );
}
