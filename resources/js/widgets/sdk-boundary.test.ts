/**
 * The widget SDK never pulls in the app's transactions table.
 *
 * The chat client's widget preview builds the SDK without Inertia
 * (vite.widget-preview.config.ts), so the dashboard hands the table in through
 * WidgetTransactionTableProvider. An import that reaches it from the SDK, at
 * any depth, breaks that build.
 */

import { existsSync, readFileSync, readdirSync } from 'fs';
import { dirname, join, relative, resolve } from 'path';
import { describe, expect, it } from 'vitest';

const jsRoot = resolve(__dirname, '..');

const APP_ONLY = [
    'components/transactions/transaction-table.tsx',
    'components/transactions/transaction-columns.tsx',
    'components/transactions/transaction-row-dialogs.tsx',
];

function resolveImport(from: string, specifier: string): string | null {
    const base = specifier.startsWith('@/')
        ? join(jsRoot, specifier.slice(2))
        : specifier.startsWith('.')
          ? resolve(dirname(from), specifier)
          : null;

    return (
        ['.ts', '.tsx', '/index.ts', '/index.tsx']
            .map((suffix) => `${base}${suffix}`)
            .find((path) => base !== null && existsSync(path)) ?? null
    );
}

/** The files `path` loads at run time: type-only imports are erased. */
function importsOf(path: string): string[] {
    const source = readFileSync(path, 'utf8');
    const pattern =
        /(?:^|\n)\s*(?:import|export)\s+(?!type\b|\{\s*type\s[^,}]*(?:,\s*type\s[^,}]*)*,?\s*\})(?:[^'";]*?\sfrom\s+)?['"]([^'"]+)['"]/g;
    const dynamic = /\bimport\(\s*['"]([^'"]+)['"]/g;

    return [...source.matchAll(pattern), ...source.matchAll(dynamic)]
        .map(([, specifier]) => resolveImport(path, specifier))
        .filter((found) => found !== null);
}

describe('widget SDK boundary', () => {
    it('never reaches the transactions table', () => {
        const sdk = join(__dirname, 'sdk');
        const pending = readdirSync(sdk)
            .filter((file) => /(?<!\.test)\.tsx?$/.test(file))
            .map((file) => join(sdk, file));
        const seen = new Set(pending);

        for (const path of pending) {
            for (const imported of importsOf(path)) {
                if (!seen.has(imported)) {
                    seen.add(imported);
                    pending.push(imported);
                }
            }
        }

        const reached = [...seen].map((path) => relative(jsRoot, path));

        expect(APP_ONLY.every((file) => existsSync(join(jsRoot, file)))).toBe(
            true,
        );
        // The walk follows imports: the SDK does share the base columns.
        expect(reached).toContain(
            'components/transactions/transaction-base-columns.tsx',
        );
        expect(reached.filter((file) => APP_ONLY.includes(file))).toEqual([]);
    });
});
