import { resolve } from 'node:path';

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
export const chunkGroups = [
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
