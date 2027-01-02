import ConvertedAmountsController from '@/actions/App/Http/Controllers/Api/ConvertedAmountsController';
import { store as markRecurringSeen } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringViewController';
import { update as updateTimezone } from '@/actions/App/Http/Controllers/Settings/TimezoneController';
import { logout } from '@/routes';
import { shown as secondOfferShown } from '@/routes/subscribe/second-offer';
import { __ } from '@/utils/i18n';
import {
    HttpNetworkError,
    type ActiveVisit,
    type VisitOptions,
} from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import axios, { AxiosError } from 'axios';
import { toast } from 'sonner';
import { getOfflineStatus } from './offline/offline-status';

/** On the visit Inertia hands to `before`, though not in its type. */
type VisitCallbacks = Pick<VisitOptions, 'onNetworkError' | 'onFinish'>;

const READ_METHODS = ['get', 'head', 'options', 'query'];

const TOAST_ID = 'offline-write-blocked';

export function offlineWriteMessage(): string {
    return __("Offline: changes can't be saved");
}

/**
 * Stops every write to our own server while offline, before it is sent, and
 * says so once: offline the app is read-only, with no queue to send later.
 *
 * Covers the three ways the app talks to the server: Inertia (visits, forms
 * and `useHttp`), axios and `fetch`. Callers get a network failure, so their
 * own cleanup runs, with our message for the ones that print the error's.
 *
 * Install it before anything else that listens to the router's `before`: a
 * stopped visit never gets a `finish`, so nobody else may start tracking it.
 */
export function installOfflineWriteGuard(): void {
    muteErrorsOfStoppedWrites();

    router.on('before', (event) => {
        const { visit } = event.detail;

        if (!stopWrite(visit.method, visit.url)) {
            return;
        }

        event.stopImmediatePropagation();

        // Inertia drops the visit without telling the caller, which may have
        // disabled its form or shown the change already.
        const { onNetworkError, onFinish } = visit as VisitCallbacks;
        onNetworkError?.(networkError(visit.url.href));
        onFinish?.(event.detail.visit as ActiveVisit);

        return false;
    });

    // `useHttp`, which sends without a visit.
    http.onRequest((config) => {
        if (stopWrite(config.method, config.url)) {
            throw networkError(config.url);
        }

        return config;
    });

    axios.interceptors.request.use((config) => {
        if (stopWrite(config.method ?? 'get', axios.getUri(config))) {
            throw new AxiosError(
                offlineWriteMessage(),
                AxiosError.ERR_NETWORK,
                config,
            );
        }

        return config;
    });

    const originalFetch = window.fetch;

    window.fetch = async (input, init) => {
        const request = input instanceof Request ? input : null;

        if (
            stopWrite(
                init?.method ?? request?.method ?? 'get',
                request?.url ?? String(input),
            )
        ) {
            throw new TypeError(offlineWriteMessage());
        }

        return originalFetch(input, init);
    };
}

function networkError(url: string): HttpNetworkError {
    return new HttpNetworkError(offlineWriteMessage(), url);
}

/** Whether this request must not go out; tells the user when it was theirs. */
function stopWrite(method: string, url: string | URL): boolean {
    if (
        getOfflineStatus().isOnline ||
        READ_METHODS.includes(method.toLowerCase())
    ) {
        return false;
    }

    const { origin, pathname } = new URL(url, window.location.href);

    if (
        origin !== window.location.origin ||
        // Signing out offline still has to forget the cached pages
        // (install-offline-page-cache.ts).
        pathname === logout.url() ||
        // Dev tooling, such as /_boost/browser-logs.
        pathname.startsWith('/_')
    ) {
        return false;
    }

    if (!isUnattended(pathname)) {
        announceStoppedWrite();
    }

    return true;
}

/** Whether a request saves something of the user's on our server. */
export function isUserWrite(method: string, url: string | URL): boolean {
    const { origin, pathname } = new URL(url, window.location.href);

    return (
        !READ_METHODS.includes(method.toLowerCase()) &&
        origin === window.location.origin &&
        !pathname.startsWith('/_') &&
        !isUnattended(pathname)
    );
}

/** Requests the app sends on its own: the user has no change to lose. */
function isUnattended(pathname: string): boolean {
    return (
        pathname === updateTimezone.url() ||
        pathname === ConvertedAmountsController.url() ||
        pathname === markRecurringSeen.url() ||
        pathname === secondOfferShown.url() ||
        /^\/widgets\/[^/]+\/errors$/.test(pathname)
    );
}

let isStopping = false;
let stoppingTimeout: number | undefined;

export function announceStoppedWrite(): void {
    toast.warning(offlineWriteMessage(), { id: TOAST_ID });

    // The caller's `catch` runs in the microtasks that follow.
    isStopping = true;
    window.clearTimeout(stoppingTimeout);
    stoppingTimeout = window.setTimeout(() => {
        isStopping = false;
    });
}

/**
 * Most callers answer a failed write with a toast of their own ("Failed to
 * save…"), which would land on top of ours and say less. Dropped here rather
 * than in each of their `catch` blocks. One meant to replace a loading toast
 * takes that one down, or it would spin forever.
 */
function muteErrorsOfStoppedWrites(): void {
    const showError = toast.error;

    toast.error = (message, data) => {
        if (!isStopping) {
            return showError(message, data);
        }

        if (data?.id !== undefined) {
            toast.dismiss(data.id);
        }

        return TOAST_ID;
    };
}
