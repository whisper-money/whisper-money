import { type ChildProcess, execFile, spawn } from 'node:child_process';
import { createHash, generateKeyPairSync } from 'node:crypto';
import {
    closeSync,
    mkdirSync,
    openSync,
    readFileSync,
    writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { join, relative, resolve } from 'node:path';
import { promisify } from 'node:util';

export const ROOT = resolve(import.meta.dirname, '../..');

/** The server binary, built with the `test-hooks` feature. CI hands over a prebuilt one. */
const BINARY = resolve(
    ROOT,
    process.env.E2E_SERVER_BINARY ?? 'rust/target/debug/whisper-money',
);

/** Signs and encrypts nothing but test data. */
export const APP_KEY = Buffer.from('e2e-e2e-e2e-e2e-e2e-e2e-e2e-e2e-');

const RUNTIME = join(ROOT, 'e2e/.runtime');

/** Every database the suite creates, and empties, starts with this. */
export const DATABASE_PREFIX = 'whisper_money_e2e_';

/** Two checkouts on one MySQL each get databases of their own. */
const CHECKOUT = createHash('sha256').update(ROOT).digest('hex').slice(0, 6);

const BOOT_TIMEOUT_MS = 30_000;

export type Server = {
    url: string;
    /** Runs one of the app's console commands against the server's database. */
    command: (...args: string[]) => Promise<void>;
    /** Stops answering while still accepting connections, as a network that is there but dead. */
    hang: () => void;
    resume: () => void;
    /** Starts again on the same address, with these variables on top. It forgets every `/_test/*` setting. */
    restart: (variables?: NodeJS.ProcessEnv) => Promise<void>;
    stop: () => Promise<void>;
};

/**
 * One server holds one clock, one cache and one set of fakes, so each Playwright worker starts its
 * own, against its own database. `run` names its log: after a failure Playwright replaces the worker,
 * and the new one must not overwrite it.
 */
export async function startServer(
    worker: number,
    run: number,
): Promise<Server> {
    mkdirSync(RUNTIME, { recursive: true });

    const port = await freePort();
    const url = `http://127.0.0.1:${port}`;
    const env = environment(worker, url, port);

    const command = async (...args: string[]) => {
        await promisify(execFile)(BINARY, args, {
            cwd: join(ROOT, 'rust'),
            env,
            maxBuffer: 64 * 1024 * 1024,
        });
    };

    // Creates the database when it is missing.
    await command('migrate', '--force');

    const log = join(RUNTIME, `server-${run}.log`);
    writeFileSync(log, '');

    let child: ChildProcess | undefined;

    const launch = async (variables: NodeJS.ProcessEnv = {}) => {
        const output = openSync(log, 'a');
        const launched = spawn(BINARY, [], {
            cwd: join(ROOT, 'rust'),
            env: { ...env, ...variables },
            stdio: ['ignore', output, output],
        });
        closeSync(output);
        child = launched;
        await waitUntilHealthy(launched, url, log);
    };

    // A worker that dies without tearing its fixtures down still takes its server along.
    const kill = () => child?.kill('SIGKILL');
    process.once('exit', kill);

    const quit = async () => {
        if (child === undefined || hasExited(child)) {
            return;
        }

        const exited = new Promise((done) => child?.once('exit', done));
        // A hung one would never see the signal to end.
        child.kill('SIGCONT');
        child.kill();
        await exited;
    };

    await launch();

    return {
        url,
        command,
        hang: () => void child?.kill('SIGSTOP'),
        resume: () => void child?.kill('SIGCONT'),
        restart: async (variables) => {
            await quit();
            await launch(variables);
        },
        stop: async () => {
            process.off('exit', kill);
            await quit();
        },
    };
}

function hasExited(child: ChildProcess): boolean {
    return child.exitCode !== null || child.signalCode !== null;
}

function environment(
    worker: number,
    url: string,
    port: number,
): NodeJS.ProcessEnv {
    return {
        PATH: process.env.PATH,
        HOME: process.env.HOME,
        PLAYWRIGHT_BROWSERS_PATH: process.env.PLAYWRIGHT_BROWSERS_PATH,
        APP_NAME: 'Whisper Money',
        APP_ENV: 'testing',
        APP_KEY: `base64:${APP_KEY.toString('base64')}`,
        APP_DEBUG: 'true',
        APP_URL: url,
        APP_BASE_PATH: '..',
        LOG_CHANNEL: 'stderr',
        LOG_LEVEL: 'warn',
        DB_HOST: process.env.E2E_DB_HOST ?? '127.0.0.1',
        DB_PORT: process.env.E2E_DB_PORT ?? '3306',
        DB_USERNAME: process.env.E2E_DB_USERNAME ?? 'root',
        DB_PASSWORD: process.env.E2E_DB_PASSWORD ?? '',
        DB_DATABASE: `${DATABASE_PREFIX}${CHECKOUT}_${worker}`,
        // Blank, or the server takes them from rust/.env and works on another database.
        DATABASE_URL: '',
        DB_READ_HOSTS: '',
        DB_WRITE_URL: '',
        PROD_DB_URL: '',
        SESSION_DRIVER: 'database',
        SESSION_SECURE_COOKIE: 'false',
        CACHE_STORE: 'memory',
        QUEUE_CONNECTION: 'sync',
        MAIL_MAILER: 'log',
        BCRYPT_ROUNDS: '4',
        INERTIA_SSR: 'false',
        EMAIL_VERIFICATION_ENABLED: 'true',
        ENABLEBANKING_APP_ID: 'test-app-id',
        ENABLEBANKING_PRIVATE_KEY_PATH: relative(ROOT, privateKey(worker)),
        ENABLEBANKING_REDIRECT_URL: `${url}/open-banking/callback`,
        SERVER_HOST: '127.0.0.1',
        SERVER_PORT: String(port),
        // As rust/.cargo/config.toml, which only cargo reads.
        RUST_MIN_STACK: '8388608',
    };
}

/** A throwaway key for the bank provider to sign with: only the faked API ever sees it. */
function privateKey(worker: number): string {
    const path = join(RUNTIME, `enablebanking-${worker}.pem`);
    const { privateKey } = generateKeyPairSync('rsa', {
        modulusLength: 2048,
        publicKeyEncoding: { type: 'spki', format: 'pem' },
        privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
    });
    writeFileSync(path, privateKey, { mode: 0o600 });

    return path;
}

async function waitUntilHealthy(
    child: ChildProcess,
    url: string,
    log: string,
): Promise<void> {
    const deadline = Date.now() + BOOT_TIMEOUT_MS;

    while (Date.now() < deadline && !hasExited(child)) {
        const response = await fetch(`${url}/_test/health`).catch(() => null);

        if (response?.ok) {
            return;
        }

        await new Promise((done) => setTimeout(done, 50));
    }

    child.kill();

    throw new Error(
        `The server didn't start:\n${readFileSync(log, 'utf8').slice(-4000)}`,
    );
}

async function freePort(): Promise<number> {
    return new Promise((done, fail) => {
        const server = createServer();
        server.once('error', fail);
        server.listen(0, '127.0.0.1', () => {
            const address = server.address();
            server.close(() =>
                done(typeof address === 'object' && address ? address.port : 0),
            );
        });
    });
}
