import { update as updateWidgetState } from '@/actions/App/Http/Controllers/Widgets/WidgetStateController';
import { getCsrfToken } from '@/lib/csrf';
import { type UserWidgetDefinition } from '@/types/dashboard';
import { __ } from '@/utils/i18n';
import { type WidgetStateHost } from '@/widgets/sdk/state';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';

/** A value written on this page, drawn over the one the page loaded with. */
interface LocalValue {
    value: unknown;
    /** Bumped on every write of the key: only the latest one may settle it. */
    write: number;
    /** The server has it, or it was taken back: the next page load may replace it. */
    settled: boolean;
}

type LocalState = Record<string, Record<string, LocalValue>>;

const NO_STATE: WidgetStateHost = { values: {} };

async function save(widgetId: string, key: string, value: unknown) {
    const response = await fetch(updateWidgetState.url(widgetId), {
        method: 'PATCH',
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
            'X-XSRF-TOKEN': getCsrfToken(),
        },
        body: JSON.stringify({ key, value }),
    });

    if (!response.ok) {
        const body = (await response.json().catch(() => null)) as {
            message?: string;
        } | null;

        // For whoever debugs the widget: why its value was refused.
        console.warn(
            `useWidgetState('${key}') was not saved: ${body?.message ?? response.status}`,
        );

        throw new Error('The widget state was not saved.');
    }
}

/**
 * The state of the user widgets on the dashboard, one per widget however
 * many times it is placed: what the page loaded with, under the values
 * written since. A write is drawn at once and saved in the background, one
 * request at a time per key so the last write is the one kept; a refused
 * save takes the value back and says so in a toast. With `canWrite` off
 * (the dashboard is edited, a shared account) the widgets only read it.
 */
export function useWidgetStateStore(
    definitions: Record<string, UserWidgetDefinition> | undefined,
    canWrite: boolean,
): (widgetId: string) => WidgetStateHost {
    const [local, setLocal] = useState<LocalState>({});
    const latest = useRef<LocalState>({});
    const queues = useRef(new Map<string, Promise<unknown>>());
    /** The last value the server took for each key since the page loaded. */
    const confirmed = useRef(new Map<string, unknown>());
    const writes = useRef(0);

    const commit = useCallback((next: (previous: LocalState) => LocalState) => {
        latest.current = next(latest.current);
        setLocal(latest.current);
    }, []);

    // A new page load has the saved values: drop the ones it now holds.
    useEffect(() => {
        confirmed.current.clear();
        commit((previous) =>
            Object.fromEntries(
                Object.entries(previous).map(([id, values]) => [
                    id,
                    Object.fromEntries(
                        Object.entries(values).filter(
                            ([, entry]) => !entry.settled,
                        ),
                    ),
                ]),
            ),
        );
    }, [definitions, commit]);

    const valuesOf = useCallback(
        (widgetId: string, from: LocalState): Record<string, unknown> => ({
            ...definitions?.[widgetId]?.state,
            ...Object.fromEntries(
                Object.entries(from[widgetId] ?? {}).map(([key, entry]) => [
                    key,
                    entry.value,
                ]),
            ),
        }),
        [definitions],
    );

    const set = useCallback(
        (widgetId: string, key: string, entry: LocalValue) =>
            commit((previous) => ({
                ...previous,
                [widgetId]: { ...previous[widgetId], [key]: entry },
            })),
        [commit],
    );

    const forget = useCallback(
        (widgetId: string, key: string) =>
            commit((previous) => {
                const values = { ...previous[widgetId] };
                delete values[key];

                return { ...previous, [widgetId]: values };
            }),
        [commit],
    );

    const write = useCallback(
        (
            widgetId: string,
            key: string,
            update: (previous: unknown) => unknown,
        ): boolean => {
            const value = update(valuesOf(widgetId, latest.current)[key]);

            if (value === undefined) {
                console.warn(
                    `useWidgetState('${key}'): undefined is not a value to keep; nothing was saved.`,
                );

                return false;
            }

            const id = ++writes.current;
            const isLatest = () =>
                latest.current[widgetId]?.[key]?.write === id;
            set(widgetId, key, { value, write: id, settled: false });

            const queueKey = `${widgetId}:${key}`;
            const sent = (queues.current.get(queueKey) ?? Promise.resolve())
                .catch(() => undefined)
                .then(() => save(widgetId, key, value))
                .then(
                    () => {
                        confirmed.current.set(queueKey, value);
                        if (isLatest()) {
                            set(widgetId, key, {
                                value,
                                write: id,
                                settled: true,
                            });
                        }
                    },
                    () => {
                        // Back to what the server holds: the last write it
                        // took, else what the page loaded with.
                        if (isLatest()) {
                            if (confirmed.current.has(queueKey)) {
                                set(widgetId, key, {
                                    value: confirmed.current.get(queueKey),
                                    write: id,
                                    settled: true,
                                });
                            } else {
                                forget(widgetId, key);
                            }
                        }
                        toast.error(
                            __('The widget could not save that change.'),
                        );
                    },
                );
            queues.current.set(queueKey, sent);

            return true;
        },
        [valuesOf, set, forget],
    );

    // One host per widget, rebuilt when what it draws or may do changes.
    const hosts = useMemo(
        () =>
            Object.fromEntries(
                Object.keys(definitions ?? {}).map((widgetId) => [
                    widgetId,
                    {
                        values: valuesOf(widgetId, local),
                        write: canWrite
                            ? (key, update) => write(widgetId, key, update)
                            : undefined,
                    } satisfies WidgetStateHost,
                ]),
            ),
        [definitions, valuesOf, local, canWrite, write],
    );

    return useCallback(
        (widgetId: string) => hosts[widgetId] ?? NO_STATE,
        [hosts],
    );
}
