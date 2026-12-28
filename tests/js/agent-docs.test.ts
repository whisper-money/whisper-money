/**
 * What the agents read points at things that exist.
 *
 * Rules outlive the code they describe: when the PHP app was removed, four of
 * them kept sending agents to its classes. A path in backticks must be a file
 * of the repository, and a rule's `paths` must match one, or it never loads.
 *
 * The commands it names must exist too, in every tracked file: there is no PHP.
 */

import { spawnSync } from 'child_process';
import { existsSync, globSync, readFileSync } from 'fs';
import { dirname, join, resolve } from 'path';
import { describe, expect, it } from 'vitest';

const root = resolve(__dirname, '../..');
const RULES = globSync('.ai/rules/*.md', { cwd: root });
const DOCS = [
    'CLAUDE.md',
    'AGENTS.md',
    'rust/AGENTS.md',
    ...RULES,
    ...globSync('docs/*.md', { cwd: root }),
];

/** Named on purpose although the repository does not hold them. */
const ELSEWHERE = [
    // In the framework's crate.
    'docs/upgrade.md',
];

const read = (file: string) => readFileSync(join(root, file), 'utf8');

/** Paths are written from the root, the doc's folder, `rust/` or `resources/js/`. */
function exists(path: string, doc: string): boolean {
    return ['', dirname(doc), 'rust', 'resources/js'].some((base) =>
        existsSync(join(root, base, path)),
    );
}

function missingPaths(doc: string): string[] {
    const paths = read(doc).matchAll(
        /`((?:[\w.-]+\/)+[\w.-]+\.(?:css|html|js|json|md|mjs|php|rs|sh|sql|toml|tsx?|txt|ya?ml))`/g,
    );

    return [...new Set([...paths].map(([, path]) => path))].filter(
        (path) => !ELSEWHERE.includes(path) && !exists(path, doc),
    );
}

function rulePaths(rule: string): string[] {
    const [, frontMatter = ''] = read(rule).split(/^---$/m);

    return [...frontMatter.matchAll(/^\s+-\s+'([^']+)'$/gm)].map(
        ([, glob]) => glob,
    );
}

/** `{a,b}` spelled out: a glob matches while any one of its files is left. */
function alternatives(glob: string): string[] {
    const braces = /\{([^}]*)\}/.exec(glob);

    return braces === null
        ? [glob]
        : braces[1]
              .split(',')
              .flatMap((name) => alternatives(glob.replace(braces[0], name)));
}

describe('agent docs', () => {
    it.each(DOCS)('%s names files that exist', (doc) => {
        expect(missingPaths(doc)).toEqual([]);
    });

    it.each(RULES)('%s applies to files that exist', (rule) => {
        const paths = rulePaths(rule);

        expect(paths).not.toEqual([]);
        expect(
            paths
                .flatMap(alternatives)
                .filter((glob) => globSync(glob, { cwd: root }).length === 0),
        ).toEqual([]);
    });
});

describe('commands the repository names', () => {
    it('no tracked file tells anyone to run artisan through PHP', () => {
        const { status, stdout, stderr } = spawnSync(
            'git',
            ['grep', '-IlE', 'php +artisan', '--', '.', ':!CHANGELOG.md'],
            { cwd: root, encoding: 'utf8' },
        );

        // `git grep` exits with 1 when nothing matches.
        expect(
            { status, stdout, stderr },
            'use `whisper-money <command>` in production, `cargo run -- <command>` in the repository',
        ).toEqual({ status: 1, stdout: '', stderr: '' });
    });
});
