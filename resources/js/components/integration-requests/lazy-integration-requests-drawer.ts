import { lazyOverlay } from '@/lib/lazy-overlay';

/** The integration requests, loaded the first time they open: they bring a Markdown renderer. */
export const IntegrationRequestsDrawer = lazyOverlay(() =>
    import('./integration-requests-drawer').then(
        (module) => module.IntegrationRequestsDrawer,
    ),
);
