/**
 * Navigation stays with Inertia.
 *
 * - An `<a>` to a page of the app reloads the whole app: use `<Link>`.
 * - `window.location.reload()` skips the departure flag of lib/leave-page.ts,
 *   so the requests it aborts reach Sentry and raise the failed-navigation
 *   toast. In a dialog it does nothing at all: the closing modal's
 *   `history.go(-1)` (hooks/use-back-closes.ts) aborts the reload.
 */

import { describe, expect, it } from 'vitest';
import {
    findViolations,
    MARKETING_PAGES,
    missingPaths,
    type ForbiddenPattern,
} from './source-guard';

/** Relative to resources/js. A trailing slash allows a whole folder. */
const RELOAD_ALLOWED: readonly string[] = [
    'lib/leave-page.ts',
    // Reloads onto the page it has just cached.
    'lib/offline/install-offline-page-cache.ts',
];

const LINK_ALLOWED: readonly string[] = [
    ...MARKETING_PAGES,
    // Opens the documentation in a new tab.
    'components/dashboard/custom-dashboards/ai-dashboard-guide-dialog.tsx',
    // Downloads the image.
    'components/share/share-card-dialog.tsx',
    // Debt: the link to an account's loan reloads the app.
    'pages/Accounts/Show.tsx',
];

const RELOAD: readonly ForbiddenPattern[] = [
    { pattern: /\blocation\.reload\(/, what: 'reloads the page itself' },
];

const LINK: readonly ForbiddenPattern[] = [
    {
        pattern:
            /<a\s(?:[^>]|=>)*?href=(?:"\/|\{\s*['"`]\/|\{[\w.]*\([^()]*\)\.url\b|\{[\w.]*\burl\()/,
        what: 'links to a page of the app with <a>',
    },
];

describe('navigation guard', () => {
    it('reloads the page only through reloadPage', () => {
        expect(
            findViolations(RELOAD, RELOAD_ALLOWED),
            'Update the state, or use router.reload(); reloadPage() from lib/leave-page.ts is the last resort, and never from a dialog: closing it aborts the reload',
        ).toEqual([]);
    });

    it('links to pages of the app with Link', () => {
        expect(
            findViolations(LINK, LINK_ALLOWED),
            "Use <Link> from '@inertiajs/react'",
        ).toEqual([]);
    });

    it('allows only files that exist', () => {
        expect(missingPaths([...RELOAD_ALLOWED, ...LINK_ALLOWED])).toEqual([]);
    });
});
