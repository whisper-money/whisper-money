import { randomBytes } from 'node:crypto';
import { hook } from './app';
import { Moment, now } from './dates';
import { writesSettled } from './in-flight';
import { DATABASE_PREFIX } from './server';

/** A database row. Its columns are whatever the table has. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type Row = Record<string, any>;

/** Matches any value but `NULL` in a condition. */
export const notNull = Symbol('not null');

const tables = new WeakMap<object, string>();

function literal(value: unknown): string {
    if (value === null || value === undefined) {
        return 'NULL';
    }

    if (typeof value === 'number') {
        return String(value);
    }

    if (typeof value === 'boolean') {
        return value ? '1' : '0';
    }

    const text =
        typeof value === 'string' || value instanceof Moment
            ? String(value)
            : JSON.stringify(value);

    return `'${text.replace(/[\\']/g, '\\$&')}'`;
}

function condition(where: Row): string {
    const conditions = Object.entries(where).map(([column, value]) => {
        if (value === null) {
            return `\`${column}\` IS NULL`;
        }

        if (value === notNull) {
            return `\`${column}\` IS NOT NULL`;
        }

        if (Array.isArray(value)) {
            return `\`${column}\` IN (${value.map(literal).join(', ')})`;
        }

        return `\`${column}\` = ${literal(value)}`;
    });

    return conditions.length > 0 ? conditions.join(' AND ') : '1 = 1';
}

/** A JSON column comes back as text, and one that holds JSON as a string, as text twice over. */
function decode(value: unknown): unknown {
    if (typeof value !== 'string' || !/^"?[[{]/.test(value)) {
        return value;
    }

    try {
        return decode(JSON.parse(value));
    } catch {
        return value;
    }
}

async function run(statement: {
    execute?: string;
    select?: string;
}): Promise<Row[]> {
    await writesSettled();

    const { rows } = await hook<{ rows: Row[] }>('sql', statement);

    return rows.map((row) =>
        Object.fromEntries(
            Object.entries(row).map(([column, value]) => [
                column,
                decode(value),
            ]),
        ),
    );
}

function remember(table: string, rows: Row[]): Row[] {
    rows.forEach((row) => tables.set(row, table));

    return rows;
}

function tableOf(row: Row): string {
    const table = tables.get(row);

    if (table === undefined) {
        throw new Error('This row did not come from the database.');
    }

    return table;
}

/** The matching rows, soft-deleted ones included. */
export async function rows(
    table: string,
    where: Row = {},
    order = 'id',
): Promise<Row[]> {
    return remember(
        table,
        await run({
            select: `SELECT * FROM \`${table}\` WHERE ${condition(where)} ORDER BY ${order}`,
        }),
    );
}

/** The only matching row or, given an order, the first one. */
export async function row(
    table: string,
    where: Row,
    order?: string,
): Promise<Row> {
    const [first, second] = await rows(table, where, order);

    if (first === undefined) {
        throw new Error(`No ${table} row where ${condition(where)}`);
    }

    if (second !== undefined && order === undefined) {
        throw new Error(`Several ${table} rows where ${condition(where)}`);
    }

    return first;
}

export async function count(table: string, where: Row): Promise<number> {
    const [{ total }] = await run({
        select: `SELECT COUNT(*) AS total FROM \`${table}\` WHERE ${condition(where)}`,
    });

    return total;
}

/** The row as it is in the database now. */
export function fresh(stale: Row): Promise<Row> {
    return row(tableOf(stale), { id: stale.id });
}

/** Reads the row again, in place. */
export async function refresh(stale: Row): Promise<Row> {
    return Object.assign(stale, await fresh(stale));
}

export async function insert(table: string, values: Row[]): Promise<Row[]> {
    if (values.length === 0) {
        return [];
    }

    const columns = Object.keys(values[0]);
    const tuples = values.map(
        (value) =>
            `(${columns.map((column) => literal(value[column])).join(', ')})`,
    );
    const ids = values.map(({ id }) => literal(id)).join(', ');

    return remember(
        table,
        await run({
            execute: `INSERT INTO \`${table}\` (${columns.map((column) => `\`${column}\``).join(', ')}) VALUES ${tuples.join(', ')}`,
            select: `SELECT * FROM \`${table}\` WHERE id IN (${ids}) ORDER BY FIELD(id, ${ids})`,
        }),
    );
}

export async function updateWhere(
    table: string,
    where: Row,
    values: Row,
): Promise<void> {
    const assignments = Object.entries(values).map(
        ([column, value]) => `\`${column}\` = ${literal(value)}`,
    );

    await run({
        execute: `UPDATE \`${table}\` SET ${assignments.join(', ')} WHERE ${condition(where)}`,
    });
}

/** Writes these columns of a row, here and in the database. */
export async function update(stale: Row, values: Row): Promise<Row> {
    await updateWhere(tableOf(stale), { id: stale.id }, values);

    return refresh(stale);
}

/** Inserts a row nobody reads back: a pivot, or one whose table numbers its own ids. */
export async function link(table: string, values: Row): Promise<void> {
    await run({
        execute: `INSERT INTO \`${table}\` (${Object.keys(values).join(', ')}) VALUES (${Object.values(values).map(literal).join(', ')})`,
    });
}

let emptyTables: string | null = null;

/** Empties every table, in a database of the suite's own and no other. */
export async function truncate(): Promise<void> {
    if (emptyTables === null) {
        const [{ name: database }] = await run({
            select: 'SELECT DATABASE() AS name',
        });

        if (!database.startsWith(DATABASE_PREFIX)) {
            throw new Error(`Refusing to empty the database ${database}`);
        }

        const names = await run({
            select: "SELECT TABLE_NAME AS name FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' AND TABLE_NAME <> 'migrations'",
        });
        emptyTables = [
            'SET FOREIGN_KEY_CHECKS = 0',
            ...names.map(({ name }) => `DELETE FROM \`${name}\``),
            'SET FOREIGN_KEY_CHECKS = 1',
        ].join('; ');
    }

    await run({ execute: emptyTables });
}

let lastId = 0;

export function resetIds(): void {
    lastId = 0;
}

/** A UUIDv7, in the order they are made even within a millisecond, as Laravel's are. */
export function uuid(): string {
    lastId = Math.max(lastId + 1, now().timestamp() * 4096);
    const time = Math.floor(lastId / 4096) * 1000;
    const hex = time.toString(16).padStart(12, '0');
    const sequence = (lastId % 4096).toString(16).padStart(3, '0');
    const random = randomBytes(8).toString('hex');

    return `${hex.slice(0, 8)}-${hex.slice(8)}-7${sequence}-a${random.slice(0, 3)}-${random.slice(3, 15)}`;
}
