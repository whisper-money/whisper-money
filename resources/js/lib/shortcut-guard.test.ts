/**
 * Keyboard shortcuts go through the shortcut system.
 *
 * A shortcut is an entry in SHORTCUTS (lib/shortcut-catalog.ts), handled with
 * `useShortcut` or `<Shortcut>` and shown with `<ShortcutKbd>`. The registry
 * owns the only keydown listener, so it knows which modal is on top, which
 * keys the browser keeps and which two shortcuts collide. A listener of one's
 * own knows none of that.
 */

import { describe, expect, it } from 'vitest';
import {
    findViolations,
    missingPaths,
    type ForbiddenPattern,
} from './source-guard';

/** Relative to resources/js. */
const ALLOWED: readonly string[] = [
    // The registry itself.
    'lib/shortcut-registry.ts',
    // Must run before Radix, in the capture phase: the registry can't.
    'components/sortable-grid.tsx',
    // These three predate the registry.
    'components/documentation/doc-search.tsx',
    'components/ui/sidebar.tsx',
    'pages/transactions/categorize.tsx',
];

const FORBIDDEN: readonly ForbiddenPattern[] = [
    {
        pattern: /addEventListener\(\s*['"`]key(?:down|up|press)['"`]/,
        what: 'listens for keys on its own',
    },
];

describe('shortcut guard', () => {
    it('handles every shortcut through the registry', () => {
        expect(
            findViolations(FORBIDDEN, ALLOWED),
            'Declare the shortcut in lib/shortcut-catalog.ts and handle it with useShortcut (inside a dialog: <Shortcut> within its content)',
        ).toEqual([]);
    });

    it('allows only files that exist', () => {
        expect(missingPaths(ALLOWED)).toEqual([]);
    });
});
