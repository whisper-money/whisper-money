/**
 * Every modal primitive is a shortcut layer that the browser's back closes.
 *
 * `ShortcutLayerRoot` around a modal's root owns its open state and its
 * history entry; `ShortcutLayer` inside its content keeps the page's
 * shortcuts asleep while it is open. A feature that wraps Radix's dialog or
 * vaul itself, instead of using components/ui, gets neither. `useBackCloses`
 * is only for a view opened inside a modal: for the modal's own open state it
 * would push a second history entry.
 */

import { readFileSync } from 'fs';
import { resolve } from 'path';
import { describe, expect, it } from 'vitest';
import {
    findViolations,
    missingPaths,
    type ForbiddenPattern,
} from './source-guard';

/** Relative to resources/js. */
const PRIMITIVES = [
    'components/ui/alert-dialog.tsx',
    'components/ui/dialog.tsx',
    'components/ui/drawer.tsx',
    'components/ui/sheet.tsx',
];

const BACK_CLOSES_ALLOWED: readonly string[] = [
    'hooks/use-back-closes.ts',
    // Wires every modal, once.
    'components/shortcuts/shortcut-layer.tsx',
    // Views opened inside a modal.
    'components/transactions/recurring-charges-panel.tsx',
    'components/ui/adaptive-popover.tsx',
    'components/user-menu/user-menu-sheet.tsx',
    'hooks/use-transaction-share-draft.ts',
];

const RAW_MODAL: readonly ForbiddenPattern[] = [
    {
        pattern:
            /from ['"](?:@radix-ui\/react-(?:alert-)?dialog|vaul)['"]|import\s*\{[^}]*\b(?:Alert)?Dialog\b[^}]*\}\s*from ['"]radix-ui['"]/,
        what: 'builds a modal on the library instead of components/ui',
    },
];

const BACK_CLOSES: readonly ForbiddenPattern[] = [
    { pattern: /\buseBackCloses\(/, what: 'calls useBackCloses' },
];

describe('modal guard', () => {
    it.each(PRIMITIVES)('%s is a shortcut layer', (file) => {
        const source = readFileSync(resolve(__dirname, '..', file), 'utf8');

        expect(source).toMatch(/<ShortcutLayerRoot\b/);
        expect(source).toMatch(/<ShortcutLayer>/);
    });

    it('builds modals on the primitives', () => {
        expect(findViolations(RAW_MODAL, PRIMITIVES)).toEqual([]);
    });

    it('leaves the back button of a modal to its root', () => {
        expect(
            findViolations(BACK_CLOSES, BACK_CLOSES_ALLOWED),
            'Dialog, Sheet, Drawer and AlertDialog already close on back; allow the file only for a view inside a modal',
        ).toEqual([]);
    });

    it('allows only files that exist', () => {
        expect(missingPaths([...PRIMITIVES, ...BACK_CLOSES_ALLOWED])).toEqual(
            [],
        );
    });
});
