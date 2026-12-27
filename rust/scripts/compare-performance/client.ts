// Signs in to both backends as the seeded user, counts each page's queries in MySQL's general log and
// times the pages under a short load. Run by `run.sh` inside the comparison's network.

import { SQL } from 'bun';

const { EMAIL, PASSWORD, MYSQL_HOST } = process.env;
const ROUNDS = Number(process.env.ROUNDS);
const REQUESTS = Number(process.env.REQUESTS);
const CONCURRENCY = Number(process.env.CONCURRENCY);
const BACKENDS = ['php', 'rust'] as const;

type Backend = (typeof BACKENDS)[number];
type Kind = 'visit' | 'load' | 'json';
interface Target {
    name: string;
    kind: Kind;
    path: string;
}

const month = new Date().toISOString().slice(0, 7);
const from = `${Number(month.slice(0, 4)) - 1}${month.slice(4)}-01`;
const to = `${month}-28`;
const PAGES = {
    Dashboard: '/dashboard',
    Accounts: '/accounts',
    Transactions: '/transactions',
    Budgets: '/budgets',
    Cashflow: '/cashflow',
    'Settings: categories': '/settings/categories',
    'Settings: account': '/settings/account',
};
const TARGETS: Target[] = [
    { name: 'Landing page', kind: 'load', path: '/' },
    ...Object.entries(PAGES).map(([name, path]): Target => ({
        name,
        kind: 'load',
        path,
    })),
    ...Object.entries(PAGES).map(([name, path]): Target => ({
        name,
        kind: 'visit',
        path,
    })),
    {
        name: 'Net worth evolution',
        kind: 'json',
        path: `/api/dashboard/net-worth-evolution?from=${from}&to=${to}`,
    },
    {
        name: 'Top categories',
        kind: 'json',
        path: `/api/dashboard/top-categories?from=${month}-01&to=${to}`,
    },
    {
        name: 'Cashflow trend',
        kind: 'json',
        path: `/api/cashflow/trend?from=${from}&to=${to}`,
    },
    {
        name: 'Cashflow breakdown',
        kind: 'json',
        path: `/api/cashflow/breakdown?from=${from}&to=${to}&type=expense`,
    },
    {
        name: 'Transactions analysis',
        kind: 'json',
        path: `/api/transactions/analysis?date_from=${from}&date_to=${to}`,
    },
];

const mysql = new SQL(`mysql://root:root@${MYSQL_HOST}:3306/mysql`, { max: 1 });

class Session {
    private cookies = new Map<string, string>();
    private version = '';
    private onceKeys = '';

    constructor(readonly backend: Backend) {}

    async signIn(): Promise<void> {
        await this.send('/login');
        const token = decodeURIComponent(this.cookies.get('XSRF-TOKEN') ?? '');
        const response = await this.send('/login', {
            method: 'POST',
            headers: {
                'content-type': 'application/json',
                accept: 'application/json',
                'x-xsrf-token': token,
            },
            body: JSON.stringify({ email: EMAIL, password: PASSWORD }),
        });
        if (response.status >= 400) {
            throw new Error(
                `${this.backend}: signing in answered ${response.status}: ${await response.text()}`,
            );
        }
        // What the client holds after its first page, which a visit doesn't ask for again.
        const page = (await (await this.send('/dashboard')).text()).match(
            /<script[^>]*data-page[^>]*>(.*?)<\/script>/s,
        );
        const { version, onceProps } = JSON.parse(page?.[1] ?? '{}');
        this.version = version;
        this.onceKeys = Object.keys(onceProps).join(',');
    }

    async open({ kind, path }: Target): Promise<number> {
        const headers: Record<string, string> =
            kind === 'visit'
                ? {
                      'x-inertia': 'true',
                      'x-inertia-version': this.version,
                      'x-inertia-except-once-props': this.onceKeys,
                      'x-requested-with': 'XMLHttpRequest',
                  }
                : {
                      accept:
                          kind === 'json' ? 'application/json' : 'text/html',
                  };
        const response = await this.send(path, { headers });
        const body = await response.text();
        if (response.status !== 200) {
            throw new Error(
                `${this.backend} ${kind} ${path}: ${response.status} ${body.slice(0, 300)}`,
            );
        }

        return body.length;
    }

    private async send(
        path: string,
        init: RequestInit = {},
    ): Promise<Response> {
        const response = await fetch(`http://${this.backend}.test${path}`, {
            ...init,
            redirect: 'manual',
            headers: {
                'accept-encoding': 'gzip',
                cookie: [...this.cookies]
                    .map(([name, value]) => `${name}=${value}`)
                    .join('; '),
                ...(init.headers as Record<string, string>),
            },
        });
        for (const cookie of response.headers.getSetCookie()) {
            const [, name, value] = cookie.match(/^([^=]+)=([^;]*)/) ?? [];
            this.cookies.set(name, value);
        }

        return response;
    }
}

/** The statements MySQL ran for one request: no `SET`, transaction or connection chatter. */
async function countQueries(session: Session, target: Target): Promise<number> {
    await mysql`TRUNCATE TABLE mysql.general_log`;
    await mysql`SET GLOBAL general_log = 'ON'`;
    await session.open(target);
    await mysql`SET GLOBAL general_log = 'OFF'`;
    const rows =
        await mysql`SELECT CONVERT(argument USING utf8mb4) AS query FROM mysql.general_log
        WHERE command_type IN ('Query', 'Execute') AND thread_id <> CONNECTION_ID()`;

    return rows.filter(({ query }: { query: string }) =>
        /^\s*\(?(select|insert|update|delete|with|replace)\b/i.test(query),
    ).length;
}

/** The data endpoints share a limit of 300 requests a minute: each round keeps under it, and waits for the last one's. */
const JSON_REQUESTS = Math.min(REQUESTS, 50);
let jsonAllowedAt = 0;

async function waitForRateLimit(): Promise<void> {
    await Bun.sleep(Math.max(0, jsonAllowedAt - Date.now()));
    jsonAllowedAt = Date.now() + 61_000;
}

async function load(session: Session, target: Target): Promise<number[]> {
    const times: number[] = [];
    let left = target.kind === 'json' ? JSON_REQUESTS : REQUESTS;
    await Promise.all(
        Array.from({ length: CONCURRENCY }, async () => {
            while (left-- > 0) {
                const start = performance.now();
                try {
                    await session.open(target);
                    times.push(performance.now() - start);
                } catch (error) {
                    failures.push(String(error));
                }
            }
        }),
    );

    return times;
}

/** The median of the rounds' percentiles, so a round the machine was busy in doesn't set the figure. */
function percentile(rounds: number[][], share: number): number {
    const perRound = rounds.map((times) => {
        const sorted = times.toSorted((a, b) => a - b);

        return sorted[
            Math.min(sorted.length - 1, Math.ceil(sorted.length * share) - 1)
        ];
    });

    return perRound.toSorted((a, b) => a - b)[Math.floor(perRound.length / 2)];
}

const sessions = { php: new Session('php'), rust: new Session('rust') };
const queries = new Map<string, number>();
const times = new Map<string, number[][]>();
const bytes = new Map<string, number>();
const failures: string[] = [];
const key = (backend: Backend, target: Target): string =>
    `${backend} ${target.kind} ${target.path}`;

await mysql`SET GLOBAL log_output = 'TABLE'`;
for (const backend of BACKENDS) {
    await sessions[backend].signIn();
    for (const target of TARGETS) {
        // Twice before counting: caches, and what is done once a day per user.
        await sessions[backend].open(target);
        bytes.set(key(backend, target), await sessions[backend].open(target));
        queries.set(
            key(backend, target),
            await countQueries(sessions[backend], target),
        );
    }
}

// In turns, so what else the machine does falls on both alike.
for (let round = 0; round < ROUNDS; round++) {
    for (const target of TARGETS) {
        if (target === TARGETS.find(({ kind }) => kind === 'json')) {
            await waitForRateLimit();
        }
        for (const backend of round % 2 === 0
            ? BACKENDS
            : BACKENDS.toReversed()) {
            const measured = await load(sessions[backend], target);
            times.set(key(backend, target), [
                ...(times.get(key(backend, target)) ?? []),
                measured,
            ]);
        }
    }
    console.error(`Round ${round + 1} of ${ROUNDS} done`);
}

const titles: Record<Kind, string> = {
    load: 'Full page loads (HTML, server-rendered)',
    visit: 'Visits inside the app (Inertia JSON)',
    json: 'Data endpoints',
};
console.log(
    `${ROUNDS * REQUESTS} requests per page (${ROUNDS * JSON_REQUESTS} per data endpoint), ${CONCURRENCY} at a time. Times in milliseconds, the median of ${ROUNDS} rounds.`,
);
for (const kind of ['load', 'visit', 'json'] as const) {
    console.log(`\n**${titles[kind]}**\n`);
    console.log(
        '| Page | Queries PHP | Queries Rust | p50 PHP | p50 Rust | p95 PHP | p95 Rust | p95 ratio | KB PHP | KB Rust |',
    );
    console.log(
        '| --- | --: | --: | --: | --: | --: | --: | --: | --: | --: |',
    );
    for (const target of TARGETS.filter(
        (candidate) => candidate.kind === kind,
    )) {
        const of = <T>(values: Map<string, T>): [T, T] => [
            values.get(key('php', target))!,
            values.get(key('rust', target))!,
        ];
        const [phpTimes, rustTimes] = of(times);
        const p95 = [percentile(phpTimes, 0.95), percentile(rustTimes, 0.95)];
        const cells = [
            target.name,
            ...of(queries),
            percentile(phpTimes, 0.5).toFixed(0),
            percentile(rustTimes, 0.5).toFixed(0),
            p95[0].toFixed(0),
            p95[1].toFixed(0),
            `${(p95[0] / p95[1]).toFixed(1)}×`,
            ...of(bytes).map((size) => (size / 1024).toFixed(0)),
        ];
        console.log(`| ${cells.join(' | ')} |`);
    }
}
console.log(
    `\n**Failed requests: ${failures.length}**, left out of the times.`,
);
for (const failure of new Set(failures)) {
    console.log(
        `- ${failures.filter((other) => other === failure).length}× \`${failure.replace(/\s+/g, ' ')}\``,
    );
}
await mysql.end();
