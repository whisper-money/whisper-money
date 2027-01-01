import { createInertiaApp, type ResolvedComponent } from '@inertiajs/react';
import createServer from '@inertiajs/react/server';
import { resolvePageComponent } from 'laravel-vite-plugin/inertia-helpers';
import ReactDOMServer from 'react-dom/server';
import { PrivacyModeProvider } from './contexts/privacy-mode-context';
import { seedPageState } from './lib/page-state';
import { preloadPages } from './lib/preload-pages';
import { PostHogIdentityProvider } from './providers/posthog-identity-provider';
import type { SharedData } from './types';

const appName = import.meta.env.VITE_APP_NAME || 'Laravel';

const pages = import.meta.glob<{ default: ResolvedComponent }>([
    './pages/**/*.tsx',
    // See app.tsx: keeps the page tests out of the bundle.
    '!./pages/**/*.test.tsx',
]);

createServer((page) =>
    createInertiaApp({
        page,
        render: ReactDOMServer.renderToString,
        title: (title) => (title ? `${title} - ${appName}` : appName),
        resolve: (name) =>
            resolvePageComponent(`./pages/${name}.tsx`, pages).then(
                (module) => module.default,
            ),
        setup: ({ App, props }) => {
            const initialPageProps = props.initialPage?.props as
                Partial<SharedData> | undefined;
            const initialUser = initialPageProps?.auth?.user ?? null;
            // Without this the server-rendered pass falls back to the CLDR
            // scale and to the untranslated keys, both of which disagree with
            // the client and would swap the text on hydration.
            seedPageState(initialPageProps);

            return (
                <PrivacyModeProvider>
                    <PostHogIdentityProvider initialUser={initialUser}>
                        <App {...props} />
                    </PostHogIdentityProvider>
                </PrivacyModeProvider>
            );
        },
    }),
);

// A page's modules load on its first render, which made the first visitor to
// each page after a deploy wait for them.
void preloadPages(pages);
