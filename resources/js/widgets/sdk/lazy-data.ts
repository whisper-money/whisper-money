import { useCallback, useRef, useState } from 'react';
import { useWidgetSdk } from './context';

/** The endpoint params a `load()` reads with over the manifest's own. */
export type LazyWidgetDataParams = Readonly<Record<string, unknown>>;

/**
 * How the host reads a widget's lazy data calls: the dashboard asks the
 * server's gateway (and keeps what it read for the page's life), the MCP
 * preview answers what it was handed. It resolves the call's body, or
 * rejects with an Error whose message says why.
 */
export interface LazyWidgetDataHost {
    load: (name: string, params: LazyWidgetDataParams) => Promise<unknown>;
}

export type LazyWidgetDataStatus = 'idle' | 'loading' | 'success' | 'error';

export interface LazyWidgetData {
    status: LazyWidgetDataStatus;
    /**
     * The body of the latest load once it answers; the previous one while a
     * new load is on its way; undefined before the first and after an error.
     */
    data: unknown;
    /** Why the latest load failed, with status `error`. */
    error?: string;
    /**
     * Reads the call, with `params` over the manifest's own. Never throws:
     * a failure ends in status `error`. The same params again reuse what is
     * loading or loaded; other params replace it, and the last call wins.
     */
    load: (params?: LazyWidgetDataParams) => void;
}

export const NO_LAZY_DATA: LazyWidgetDataHost = {
    load: () => Promise.reject(new Error('Lazy data cannot be loaded here.')),
};

interface Result {
    /** The call it is the result of: a new name starts idle. */
    name: string;
    status: LazyWidgetDataStatus;
    data: unknown;
    error?: string;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
    if (typeof value !== 'object' || value === null) {
        return false;
    }

    const prototype = Object.getPrototypeOf(value);

    return prototype === Object.prototype || prototype === null;
}

/** `params` as JSON with its keys sorted, so key order never refetches. */
export function lazyParamsKey(params: LazyWidgetDataParams): string {
    return JSON.stringify(
        Object.keys(params)
            .sort()
            .map((name) => [name, params[name]]),
    );
}

/** The dedupe key of a load, or why its params cannot be read. */
function keyOf(
    name: string,
    params: LazyWidgetDataParams | undefined,
): { key: string } | { error: string } {
    if (params !== undefined && !isPlainObject(params)) {
        return {
            error: 'load(params) takes an object of the endpoint parameters, e.g. load({ from: "2026-01-01" }).',
        };
    }

    try {
        return { key: JSON.stringify([name, lazyParamsKey(params ?? {})]) };
    } catch (error) {
        return { error: messageOf(error) };
    }
}

/** The load on its way or last settled: only it may set the result. */
interface LatestLoad {
    /** Null for params that could not be read: never reused. */
    key: string | null;
    /** A new host (the dashboard read its data anew) loads again. */
    host: LazyWidgetDataHost;
    failed: boolean;
}

/**
 * `useLazyWidgetData(name)`: a data call the manifest marks `lazy`, which
 * the dashboard does not read with the rest. Nothing is read until the
 * widget calls `load()`, from a click (a detail Dialog that opens) or an
 * effect; the host reads it through the server, the widget never touches
 * the network.
 */
export function useLazyWidgetData(name: string): LazyWidgetData {
    const host = useWidgetSdk().lazyData ?? NO_LAZY_DATA;
    const [result, setResult] = useState<Result | null>(null);
    const latest = useRef<LatestLoad | null>(null);

    const load = useCallback(
        (params?: LazyWidgetDataParams) => {
            const keyed = keyOf(name, params);
            const key = 'key' in keyed ? keyed.key : null;
            const previous = latest.current;

            if (
                key !== null &&
                previous?.key === key &&
                previous.host === host &&
                !previous.failed
            ) {
                return;
            }

            const current: LatestLoad = { key, host, failed: false };
            latest.current = current;

            const fail = (error: unknown) => {
                if (latest.current !== current) {
                    return;
                }

                const message = messageOf(error);
                console.warn(`useLazyWidgetData('${name}'): ${message}`);
                current.failed = true;
                setResult({
                    name,
                    status: 'error',
                    data: undefined,
                    error: message,
                });
            };

            if ('error' in keyed) {
                fail(keyed.error);

                return;
            }

            setResult((shown) => ({
                name,
                status: 'loading',
                data: shown?.name === name ? shown.data : undefined,
            }));

            let loaded: Promise<unknown>;

            try {
                loaded = host.load(name, params ?? {});
            } catch (error) {
                loaded = Promise.reject(error);
            }

            loaded.then((data) => {
                if (latest.current === current) {
                    setResult({ name, status: 'success', data });
                }
            }, fail);
        },
        [host, name],
    );

    if (result === null || result.name !== name) {
        return { status: 'idle', data: undefined, load };
    }

    return result.error === undefined
        ? { status: result.status, data: result.data, load }
        : {
              status: result.status,
              data: result.data,
              error: result.error,
              load,
          };
}

function messageOf(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
}
