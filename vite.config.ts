import { wayfinder } from '@laravel/vite-plugin-wayfinder';
import babel from '@rolldown/plugin-babel';
import { sentryVitePlugin } from '@sentry/vite-plugin';
import tailwindcss from '@tailwindcss/vite';
import react, { reactCompilerPreset } from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { resolve } from 'node:path';
import { defineConfig } from 'vite';

// Only upload source maps when the build has a Sentry auth token (production
// CI). The same flag gates map generation, so a build without the token never
// emits .js.map files there is nothing to leak into public/build/assets/.
const sentryAuthToken = process.env.SENTRY_AUTH_TOKEN;

// The plugin only logs a failed upload and lets the build pass, which ships
// bundles with debug IDs Sentry has never seen. The CI image build opts into
// failing instead; other builds (local, self-hosted) keep the lenient default.
const sentryUploadRequired = process.env.SENTRY_UPLOAD_REQUIRED === 'true';

if (sentryUploadRequired && !sentryAuthToken) {
    throw new Error(
        'SENTRY_UPLOAD_REQUIRED is set but SENTRY_AUTH_TOKEN is empty: source maps would not be uploaded.',
    );
}

interface ModuleGraph {
    getModuleInfo: (id: string) => { importedIds: string[] } | null;
}

const SCRIPT = /\.[cm]?[jt]sx?($|\?)/;
const ICON = /lucide-react[\\/]dist[\\/]esm[\\/]icons/;
// The whole icon set. Followed or grouped, it would take every icon along.
const ICON_SET =
    /lucide-react[\\/]dist[\\/]esm[\\/]lucide-react|lib[\\/]lucide-icons/;

const source = (path: string) =>
    resolve(import.meta.dirname, 'resources/js', path);

const APP = source('app.tsx');
const PUBLIC_PAGES = [
    'pages/auth/login.tsx',
    'pages/auth/register.tsx',
    'pages/welcome.tsx',
].map(source);
const MAIN_VIEWS = [
    'pages/dashboard.tsx',
    'pages/transactions/index.tsx',
    'pages/cashflow/index.tsx',
    'pages/Accounts/Index.tsx',
].map(source);
const CHARTS = /recharts[\\/]es6[\\/]index\.js$/;

/** Everything `entry` loads before it runs, but what only `except` brings. */
function staticImports(
    entry: string,
    graph: ModuleGraph,
    except?: RegExp,
): Set<string> {
    const found = new Set<string>();
    const pending = [entry];

    for (let id = pending.pop(); id; id = pending.pop()) {
        if (!found.has(id) && !ICON_SET.test(id) && !except?.test(id)) {
            found.add(id);
            pending.push(...(graph.getModuleInfo(id)?.importedIds ?? []));
        }
    }

    return found;
}

function commonParts(graph: ModuleGraph) {
    const views = MAIN_VIEWS.map((view) => staticImports(view, graph));
    const shared = new Set(
        [...views[0]].filter((id) => views.every((view) => view.has(id))),
    );
    const charts = [...shared].find((id) => CHARTS.test(id));
    // Tables use a few of the packages the charts do, on pages without charts.
    const withoutCharts = MAIN_VIEWS.map((view) =>
        staticImports(view, graph, CHARTS),
    );

    return {
        app: staticImports(APP, graph),
        publicPages: PUBLIC_PAGES.map((page) => staticImports(page, graph)),
        charts: new Set(
            [...(charts ? staticImports(charts, graph) : [])].filter(
                (id) => !withoutCharts.some((view) => view.has(id)),
            ),
        ),
        shared,
    };
}

let parts: ReturnType<typeof commonParts> | undefined;

/** The file for a module that every page, or every main view, needs. */
function commonChunk(id: string, graph: ModuleGraph): string | null {
    parts ??= commonParts(graph);

    if (id === APP || MAIN_VIEWS.includes(id)) {
        return null;
    }
    if (parts.app.has(id)) {
        return 'app-core';
    }
    if (!parts.shared.has(id)) {
        return null;
    }
    // What a visitor's pages share with the app, without the rest of it.
    if (parts.publicPages.some((page) => page.has(id))) {
        return 'ui-core';
    }
    return parts.charts.has(id) ? 'charts-core' : 'main-views';
}

/**
 * Left alone, whatever two lazy parts share becomes a file of its own: 250 of
 * them on the dashboard, each a trip through the service worker.
 */
const chunkGroups = [
    {
        // The icons that pages import. The whole set has its own three lazy
        // users, so an icon with more is one of these, and the rest stays out.
        name: 'icons',
        test: ICON,
        minShareCount: 4,
        priority: 3,
    },
    {
        name: commonChunk,
        test: (id: string) =>
            SCRIPT.test(id) && !ICON.test(id) && !ICON_SET.test(id),
        includeDependenciesRecursively: false,
        priority: 2,
    },
];

export default defineConfig({
    envPrefix: ['VITE_', 'SENTRY_LARAVEL_DSN'],
    build: {
        // 'hidden' emits maps for upload but omits the sourceMappingURL comment,
        // so browsers never fetch them even in the window before they're deleted.
        sourcemap: sentryAuthToken ? 'hidden' : false,
        // Vite 7's default ('baseline-widely-available' at the time). Vite 8
        // raised it to Chrome 111 / Safari 16.4, which would stop lowering the
        // syntax iOS 16.0-16.3 still needs: keep the floor we shipped with.
        target: ['chrome107', 'edge107', 'firefox104', 'safari16'],
        rolldownOptions: {
            output: {
                codeSplitting: { groups: chunkGroups },
            },
        },
    },
    plugins: [
        laravel({
            // widgets.css is the precompiled stylesheet for user widgets, loaded
            // only where they render (see resources/css/widgets.css).
            input: [
                'resources/css/app.css',
                'resources/css/widgets.css',
                'resources/js/app.tsx',
            ],
            ssr: 'resources/js/ssr.tsx',
            refresh: true,
        }),
        react(),
        // plugin-react 6 no longer runs Babel: React Compiler goes through
        // @rolldown/plugin-babel with the preset it exports.
        babel({ presets: [reactCompilerPreset()] }),
        tailwindcss(),
        wayfinder({
            // The Rust backend's `wayfinder:generate` (package.json), unless
            // this names another command, such as an already built binary.
            command:
                process.env.WAYFINDER_COMMAND || 'bun run --silent wayfinder',
            patterns: ['rust/resources/wayfinder/routes.txt'],
            formVariants: true,
        }),
        ...(sentryAuthToken
            ? [
                  sentryVitePlugin({
                      url: 'https://de.sentry.io/',
                      authToken: sentryAuthToken,
                      org: 'whisper-money',
                      // Frontend JS errors are captured into the php-laravel
                      // project (see app.tsx Sentry.init using SENTRY_LARAVEL_DSN),
                      // so maps must be uploaded there to symbolicate them.
                      project: 'php-laravel',
                      // CI creates and finalizes the release with the Sentry CLI;
                      // naming it here ties the uploaded maps to the same
                      // release instead of a git SHA the Docker build can't see
                      // (`|| undefined` so an empty ARG falls back to the default).
                      release: {
                          name: process.env.SENTRY_RELEASE || undefined,
                          create: false,
                          finalize: false,
                          setCommits: false,
                      },
                      errorHandler: sentryUploadRequired
                          ? (error: Error): never => {
                                throw error;
                            }
                          : undefined,
                      sourcemaps: {
                          filesToDeleteAfterUpload: ['**/*.js.map'],
                      },
                  }),
              ]
            : []),
    ],
    oxc: {
        jsx: { runtime: 'automatic' },
    },
});
