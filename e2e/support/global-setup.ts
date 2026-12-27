import { execFileSync } from 'node:child_process';
import { existsSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT } from './server';

/** Builds the server, unless a binary was handed over, and checks the frontend is there. */
export default function globalSetup(): void {
    rmSync(join(ROOT, 'e2e/.runtime'), { recursive: true, force: true });

    if (!process.env.E2E_SERVER_BINARY) {
        execFileSync('cargo', ['build', '--features', 'test-hooks'], {
            cwd: join(ROOT, 'rust'),
            stdio: 'inherit',
        });
    }

    if (!existsSync(join(ROOT, 'public/build/manifest.json'))) {
        throw new Error(
            'The frontend is not built: see "Browser tests (Playwright)" in rust/README.md.',
        );
    }
}
