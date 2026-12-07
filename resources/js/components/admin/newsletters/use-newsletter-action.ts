import { type UrlMethodPair } from '@inertiajs/core';
import { router } from '@inertiajs/react';
import { useState } from 'react';
import { toastFlash } from './toast-flash';

/**
 * A one-click action on a newsletter (test send, unschedule, delete): runs
 * the visit, says whether it is in flight, and toasts the flash it returns.
 */
export function useNewsletterAction(action: UrlMethodPair) {
    const [busy, setBusy] = useState(false);

    const run = () =>
        router.visit(action, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
            onSuccess: toastFlash,
        });

    return { busy, run };
}
