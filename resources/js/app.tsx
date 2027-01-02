import '../css/app.css';

import { getInitialPageFromDOM, type Page } from '@inertiajs/core';
import {
    createInertiaApp,
    router,
    type ResolvedComponent,
} from '@inertiajs/react';
import * as Sentry from '@sentry/react';
import axios from 'axios';
import { resolvePageComponent } from 'laravel-vite-plugin/inertia-helpers';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { update as updateTimezone } from './actions/App/Http/Controllers/Settings/TimezoneController';
import { MedalUnlockedToast } from './components/achievements/medal-unlocked-toast';
import { UncategorizedToast } from './components/achievements/uncategorized-toast';
import { AppErrorBoundary } from './components/app-error-boundary';
import { AppToaster } from './components/app-toaster';
import { OpeningEnd } from './components/below-the-fold';
import { PrivacyModeProvider } from './contexts/privacy-mode-context';
import { initializeTheme } from './hooks/use-appearance';
import { installBackClosesOverlays } from './hooks/use-back-closes';
import { initializeChartColorScheme } from './hooks/use-chart-color-scheme';
import { installChunkLoadRecovery } from './lib/chunk-load-recovery';
import { installConnectionRecovery } from './lib/connection-recovery';
import { installDeferredPropsRecovery } from './lib/deferred-props-recovery';
import { installFailedNavigationToast } from './lib/failed-navigation-toast';
import { trackInertiaLocationDepartures } from './lib/leave-page';
import { installOfflineWriteGuard } from './lib/offline-write-guard';
import {
    fillInitialPage,
    installOfflinePageCache,
    openFromDevice,
    warmOfflinePageCache,
} from './lib/offline/install-offline-page-cache';
import { seedPageState } from './lib/page-state';
import {
    initializePostHog,
    installOnboardingSessionRecording,
} from './lib/posthog';
import {
    isBrowserExtensionNoise,
    isChunkLoadErrorEvent,
    isFacebookInAppBrowserJavaBridgeNoise,
    isLocalHostname,
    isOutlookSafeLinksNoise,
    isPageLeaveAbortNoise,
    isPostMessageDataCloneNoise,
    isSafariCashbackExtensionNoise,
    isUnattendedRequestNoise,
} from './lib/sentry';
import { installSessionExpiryRecovery } from './lib/session-expiry-recovery';
import { trackUnattendedRequests } from './lib/unattended-requests';
import { PostHogIdentityProvider } from './providers/posthog-identity-provider';
import type { SharedData } from './types';

// First: a visit it stops must not reach the other `before` listeners.
installOfflineWriteGuard();
installChunkLoadRecovery();
installDeferredPropsRecovery();
installSessionExpiryRecovery();
trackUnattendedRequests();
trackInertiaLocationDepartures();
installFailedNavigationToast();
installOfflinePageCache();
installConnectionRecovery();

Sentry.init({
    dsn: import.meta.env.SENTRY_LARAVEL_DSN,
    environment: import.meta.env.MODE,
    integrations: [],
    tracesSampleRate: 0,
    // v11 replaced `sendDefaultPii: true` with `dataCollection`, whose default
    // (unset) collects the same data, IP inference included. It also started
    // attaching a synthetic stack trace to captureMessage() and non-Error
    // captures, which regroups those issues; false keeps v10's behaviour.
    attachStacktrace: false,
    beforeSend(event) {
        if (
            isChunkLoadErrorEvent(event) ||
            isPageLeaveAbortNoise(event) ||
            isUnattendedRequestNoise(event) ||
            isBrowserExtensionNoise(event) ||
            isPostMessageDataCloneNoise(event) ||
            isFacebookInAppBrowserJavaBridgeNoise(event) ||
            isSafariCashbackExtensionNoise(event) ||
            isOutlookSafeLinksNoise(event)
        ) {
            return null;
        }

        return event;
    },
    enabled:
        import.meta.env.MODE === 'production' &&
        Boolean(import.meta.env.SENTRY_LARAVEL_DSN) &&
        !isLocalHostname(window.location.hostname),
});

initializePostHog();
installOnboardingSessionRecording();
installBackClosesOverlays();

// Initialize theme before creating the app so progress bar color is correct
initializeTheme();
initializeChartColorScheme();

const appName = import.meta.env.VITE_APP_NAME || 'Laravel';
let hasAttemptedTimezoneBackfill = false;

// Determine progress bar color based on current theme
const getProgressBarColor = () => {
    const isDark = document.documentElement.classList.contains('dark');
    return isDark ? '#EEE' : '#4B5563'; // gray-400 for dark mode, gray-600 for light mode
};

/**
 * Waits only when the service worker opened the app shell. Not at the top level
 * of the module: WebKit may run what imports a module that is still waiting.
 */
async function startApp(): Promise<void> {
    const initialPage = (await openFromDevice(
        getInitialPageFromDOM<Page<SharedData>>('app'),
    )) as Page<SharedData> | null;

    warmOfflinePageCache(initialPage);

    await createInertiaApp({
        page: initialPage ?? undefined,
        title: (title) => (title ? `${title} - ${appName}` : appName),
        resolve: (name) =>
            resolvePageComponent(
                `./pages/${name}.tsx`,
                // Excluding the tests that live next to their pages: without it Vite
                // treats each one as a page entry and bundles what it imports, which
                // pulls vitest into the production build.
                import.meta.glob<{ default: ResolvedComponent }>([
                    './pages/**/*.tsx',
                    '!./pages/**/*.test.tsx',
                ]),
            ).then((module) => module.default),
        async setup({ el, App, props }) {
            await fillInitialPage(props.initialPage);

            const root = createRoot(el);
            const initialPageProps = props.initialPage?.props as
                Partial<SharedData> | undefined;
            const initialUser = initialPageProps?.auth?.user ?? null;
            const initialChallenges = initialPageProps?.challenges ?? null;

            const syncUserTimezone = async (
                pageProps?: Partial<SharedData>,
            ) => {
                const user = pageProps?.auth?.user ?? null;
                const detectedTimezone =
                    Intl.DateTimeFormat().resolvedOptions().timeZone;

                if (
                    hasAttemptedTimezoneBackfill ||
                    !user ||
                    user.timezone ||
                    !detectedTimezone
                ) {
                    return;
                }

                hasAttemptedTimezoneBackfill = true;

                try {
                    await axios.patch(updateTimezone.url(), {
                        timezone: detectedTimezone,
                    });
                } catch {
                    hasAttemptedTimezoneBackfill = false;
                }
            };

            // Translations and the currency scale, both read before the first
            // paint. Seeded from the server-rendered page data, then kept in sync on
            // every Inertia navigation.
            seedPageState(initialPageProps);

            router.on('navigate', (event) => {
                const pageProps = event.detail.page
                    .props as unknown as SharedData;

                seedPageState(pageProps);
                void syncUserTimezone(pageProps);
            });

            void syncUserTimezone(initialPageProps);

            root.render(
                <StrictMode>
                    <AppErrorBoundary>
                        <PrivacyModeProvider>
                            <PostHogIdentityProvider initialUser={initialUser}>
                                <App {...props} />
                                <OpeningEnd />
                                <UncategorizedToast
                                    initialChallenges={initialChallenges}
                                />
                                <MedalUnlockedToast
                                    initialChallenges={initialChallenges}
                                    userId={initialUser?.id}
                                />
                                <AppToaster />
                            </PostHogIdentityProvider>
                        </PrivacyModeProvider>
                    </AppErrorBoundary>
                </StrictMode>,
            );
        },
        progress: {
            color: getProgressBarColor(),
        },
    });
}

void startApp();
