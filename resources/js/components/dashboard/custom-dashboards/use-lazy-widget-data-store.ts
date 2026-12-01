import { lazy as lazyWidgetData } from '@/actions/App/Http/Controllers/Widgets/WidgetDataController';
import { type UserWidgetDefinition } from '@/types/dashboard';
import {
    lazyParamsKey,
    type LazyWidgetDataHost,
    type LazyWidgetDataParams,
} from '@/widgets/sdk/lazy-data';
import { useCallback, useMemo, useRef } from 'react';
import {
    callFailureMessage,
    type DashboardRange,
    type WidgetCallAnswer,
} from './use-user-widget-data';

const NOT_PLACED: LazyWidgetDataHost = {
    load: () => Promise.reject(new Error('The widget is not on this page.')),
};

/**
 * One lazy call read through the gateway for the dashboard's range: its
 * body, or an Error with the reason the server (params it refused) or the
 * API (the call's own answer) gave.
 */
async function read(
    widgetId: string,
    name: string,
    params: LazyWidgetDataParams,
    range: DashboardRange | undefined,
): Promise<unknown> {
    const query: Record<string, string> = {};

    if (Object.keys(params).length > 0) {
        query.params = JSON.stringify(params);
    }

    if (range) {
        query['range[from]'] = range.from;
        query['range[to]'] = range.to;
    }

    const response = await fetch(
        lazyWidgetData.url(
            { widget: widgetId, key: name },
            { query: Object.keys(query).length > 0 ? query : undefined },
        ),
        { headers: { Accept: 'application/json' } },
    );
    const body = (await response.json().catch(() => null)) as unknown;
    const answer = (
        response.ok ? body : { status: response.status, body }
    ) as WidgetCallAnswer | null;

    if (answer === null || answer.status >= 400) {
        throw new Error(
            callFailureMessage(answer?.body, answer?.status ?? response.status),
        );
    }

    return answer.body;
}

/**
 * The lazy data of the user widgets on the dashboard
 * (`useLazyWidgetData()`), read when a widget loads it, for the same range
 * as the rest of their data. The same call with the same params, from any
 * placement of the widget, reuses what is loading or loaded instead of
 * asking again, until the dashboard's data is read anew (another range, a
 * transaction edited from a widget, a new revision): the hosts change then,
 * and a widget's next load() reads fresh data. A failed read is forgotten,
 * so loading it again retries.
 */
export function useLazyWidgetDataStore(
    definitions: Record<string, UserWidgetDefinition> | undefined,
    {
        range,
        refreshToken = 0,
    }: { range?: DashboardRange; refreshToken?: number } = {},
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
                range ?? null,
                refreshToken,
                name,
                lazyParamsKey(params),
            ]);
            const cached = reads.current.get(key);

            if (cached !== undefined) {
                return cached;
            }

            const reading = read(widgetId, name, params, range);
            reads.current.set(key, reading);
            reading.catch(() => reads.current.delete(key));

            return reading;
        },
        [range, refreshToken],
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
