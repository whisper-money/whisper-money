import {
    createCipheriv,
    createDecipheriv,
    createHash,
    createHmac,
    randomBytes,
} from 'node:crypto';
import {
    insert,
    link,
    resetIds,
    type Row,
    rows,
    update,
    uuid,
} from './database';
import { now } from './dates';
import { APP_KEY } from './server';

/** `password`, hashed with bcrypt. */
export const PASSWORD = 'password';
const PASSWORD_HASH =
    '$2y$04$QeIdcUM3Xx9g4t9LjoLeau7IN8YyL8elMG/S9eBn1noGXA0dJk9rK';

/** A variation of what a factory makes by default. */
type State = {
    attributes?: Row;
    /** Runs once the row is there, for the rows that hang from it. */
    after?: (row: Row) => Promise<unknown>;
};

type Factory<Name extends string> = {
    (attributes?: Row, ...states: (Name | State)[]): Promise<Row>;
    many: (
        total: number,
        attributes: (index: number) => Row,
        ...states: (Name | State)[]
    ) => Promise<Row[]>;
};

let sequence = 0;

/**
 * Rows of one table: its defaults, then the states, then the test's own attributes. The defaults
 * are plain and predictable on purpose, because most of them end up on screen.
 */
function factory<Name extends string = never>(
    table: string,
    defaults: (index: number) => Row,
    states: Record<Name, State | (() => State)> = {} as Record<
        Name,
        State | (() => State)
    >,
    complete: (row: Row) => Promise<Row> | Row = (row) => row,
): Factory<Name> {
    const many: Factory<Name>['many'] = async (total, attributes, ...names) => {
        const applied = names.map((name) => {
            const state: State | (() => State) =
                typeof name === 'object' ? name : states[name];

            return typeof state === 'function' ? state() : state;
        });
        const values: Row[] = [];

        for (let index = 0; index < total; index++) {
            values.push(
                await complete({
                    id: uuid(),
                    created_at: now(),
                    updated_at: now(),
                    ...defaults(++sequence),
                    ...Object.assign(
                        {},
                        ...applied.map((state) => state.attributes),
                    ),
                    ...attributes(index),
                }),
            );
        }

        const created = await insert(table, values);

        for (const row of created) {
            for (const state of applied) {
                await state.after?.(row);
            }
        }

        return created;
    };

    return Object.assign(
        async (attributes: Row = {}, ...names: (Name | State)[]) => {
            const [row] = await many(1, () => attributes, ...names);

            return row;
        },
        { many },
    );
}

const spaces = new Map<string, string>();

/** A row lives in its owner's current space unless it says otherwise. */
async function inSpaceOfUser(row: Row): Promise<Row> {
    if (row.space_id !== undefined) {
        return row;
    }

    let space = spaces.get(row.user_id);

    if (space === undefined) {
        const [user] = await rows('users', { id: row.user_id });
        space = user.current_space_id as string;
        spaces.set(row.user_id, space);
    }

    return { ...row, space_id: space };
}

function subscription(attributes: Row): State {
    return {
        after: (user) =>
            link('subscriptions', {
                user_id: user.id,
                type: 'default',
                stripe_id: `sub_factory_${user.id}`,
                stripe_price: 'price_factory',
                created_at: now(),
                updated_at: now(),
                ...attributes,
            }),
    };
}

const createUserRow = factory(
    'users',
    (index) => ({
        name: `Test User ${index}`,
        email: `user-${index}@example.com`,
        currency_code: 'USD',
        email_verified_at: now(),
        password: PASSWORD_HASH,
        two_factor_secret: 'unreadable',
        two_factor_recovery_codes: 'unreadable',
        two_factor_confirmed_at: now(),
    }),
    {
        unverified: { attributes: { email_verified_at: null } },
        withoutTwoFactor: {
            attributes: {
                two_factor_secret: null,
                two_factor_recovery_codes: null,
                two_factor_confirmed_at: null,
            },
        },
        // Settled alongside the language: a user who has been through onboarding has made
        // requests, and the first one pins the region.
        onboarded: () => ({
            attributes: {
                onboarded_at: now(),
                locale: 'en',
                format_locale: 'en-US',
            },
        }),
        notOnboarded: { attributes: { onboarded_at: null } },
        paywallSeen: () => ({ attributes: { paywall_seen_at: now() } }),
        subscribed: () => subscription({ stripe_status: 'active' }),
        formerSubscriber: () =>
            subscription({
                stripe_status: 'canceled',
                ends_at: now().subDay(),
            }),
    },
);

/** A user with the personal space every account gets on creation. */
export const createUser: typeof createUserRow = Object.assign(
    async (...parameters: Parameters<typeof createUserRow>) => {
        const [attributes = {}, ...states] = parameters;
        const space = uuid();

        return createUserRow(
            { current_space_id: null, ...attributes },
            ...states,
            {
                after: async (user) => {
                    await insert('spaces', [
                        {
                            id: space,
                            owner_id: user.id,
                            name: 'Personal',
                            personal: true,
                            created_at: now(),
                            updated_at: now(),
                        },
                    ]);
                    await update(user, { current_space_id: space });
                },
            },
        );
    },
    { many: createUserRow.many },
);

export const createBank = factory('banks', (index) => ({
    name: `Test Bank ${index}`,
}));

export const createAccount = factory(
    'accounts',
    (index) => ({
        name: `Test Account ${index}`,
        currency_code: 'USD',
        type: 'checking',
    }),
    {
        realEstate: { attributes: { type: 'real_estate', bank_id: null } },
    },
    async (account) => ({
        ...(await inSpaceOfUser(account)),
        bank_id:
            account.bank_id === undefined
                ? (await createBank()).id
                : account.bank_id,
    }),
);

export const createTransaction = factory(
    'transactions',
    (index) => ({
        description: `Test movement ${index}`,
        transaction_date: now().subDays((index % 300) + 1),
        amount: -1000 - index,
        currency_code: 'USD',
        notes: null,
        source: 'manually_created',
    }),
    {},
    async (transaction) => ({
        ...(await inSpaceOfUser(transaction)),
        source_description:
            transaction.source_description ?? transaction.description,
    }),
);

/** The label on the transaction, which has to be both of the same user's. */
export async function attachLabel(transaction: Row, label: Row): Promise<void> {
    await link('label_transaction', {
        id: uuid(),
        label_id: label.id,
        transaction_id: transaction.id,
    });
}

export async function labelsOf(transaction: Row): Promise<Row[]> {
    const links = await rows('label_transaction', {
        transaction_id: transaction.id,
    });

    return links.length > 0
        ? rows('labels', { id: links.map(({ label_id }) => label_id) })
        : [];
}

export const createCategory = factory(
    'categories',
    (index) => ({
        name: `Test Category ${index}`,
        icon: 'ShoppingBag',
        color: 'blue',
        type: 'expense',
        cashflow_direction: 'hidden',
        parent_id: null,
    }),
    {},
    inSpaceOfUser,
);

export const childOf = (parent: Row): State => ({
    attributes: {
        parent_id: parent.id,
        user_id: parent.user_id,
        type: parent.type,
        cashflow_direction: parent.cashflow_direction,
    },
});

export const createLabel = factory(
    'labels',
    (index) => ({ name: `test-label-${index}`, color: 'blue' }),
    {},
    inSpaceOfUser,
);

const apiKeyConnection = (attributes: Row): State => ({
    attributes: {
        authorization_id: null,
        session_id: null,
        valid_until: null,
        ...attributes,
    },
});

export const createBankingConnection = factory(
    'banking_connections',
    (index) => ({
        provider: 'enablebanking',
        authorization_id: uuid(),
        session_id: uuid(),
        aspsp_name: `Connected Bank ${index}`,
        aspsp_country: 'ES',
        status: 'active',
        valid_until: now().addDays(90),
        last_synced_at: now(),
        error_message: null,
    }),
    {
        pending: {
            attributes: {
                status: 'pending',
                session_id: null,
                last_synced_at: null,
            },
        },
        expired: () => ({
            attributes: {
                status: 'expired',
                action_required_reason: 'consent_expired',
                valid_until: now().subDay(),
            },
        }),
        awaitingMapping: {
            attributes: { status: 'awaiting_mapping', last_synced_at: null },
        },
        rateLimited: () => ({
            attributes: {
                status: 'active',
                last_synced_at: null,
                rate_limited_until: now().addHour(),
                error_message:
                    'Rate limit exceeded. Please wait a few minutes and try again.',
            },
        }),
        wise: () =>
            apiKeyConnection({
                provider: 'wise',
                api_token: encrypt('test-wise-api-token'),
                aspsp_name: 'Wise',
                aspsp_country: 'BE',
            }),
        binance: () =>
            apiKeyConnection({
                provider: 'binance',
                api_token: encrypt('test-binance-api-key'),
                api_secret: encrypt('test-binance-api-secret'),
                aspsp_name: 'Binance',
            }),
    },
    async (connection) => ({
        broken_at: ['expired', 'error'].includes(connection.status)
            ? now()
            : null,
        ...(await inSpaceOfUser(connection)),
    }),
);

/** The bank refused the connection's credentials, and only the user can fix it. */
export const credentialsRejected: State = {
    attributes: {
        status: 'error',
        action_required_reason: 'auth_failed',
        consecutive_sync_failures: 4,
    },
};

export const createAccountBalance = factory('account_balances', () => ({
    balance_date: now(),
    balance: 100000,
}));

export const createAutomationRule = factory(
    'automation_rules',
    (index) => ({
        title: `Test Rule ${index}`,
        priority: 0,
        rules_json: { in: ['grocery', { var: 'description' }] },
        origin: 'user',
    }),
    {},
    inSpaceOfUser,
);

export const createBudget = factory(
    'budgets',
    (index) => ({
        name: `Test Budget ${index}`,
        period_type: 'monthly',
        period_start_day: 1,
    }),
    {
        monthly: { attributes: { period_type: 'monthly' } },
        catchAll: { attributes: { is_catch_all: true } },
    },
    inSpaceOfUser,
);

export const forCategories = (categories: Row | Row[]): State => ({
    after: async (budget) => {
        for (const category of [categories].flat()) {
            await link('budget_category', {
                budget_id: budget.id,
                category_id: category.id,
            });
        }
    },
});

export const createBudgetPeriod = factory('budget_periods', () => ({
    start_date: now().startOfMonth(),
    end_date: now().endOfMonth(),
    carried_over_amount: 0,
}));

export const createSavingsGoal = factory(
    'savings_goals',
    (index) => ({
        name: `Test Goal ${index}`,
        target_amount: 100000,
        initial_amount: 0,
    }),
    {
        monthly: {
            attributes: {
                kind: 'monthly',
                target_amount: 0,
                monthly_target_type: 'amount',
                monthly_target_amount: 30000,
            },
        },
    },
    async (goal) => ({
        ...(await inSpaceOfUser(goal)),
        // A goal tracks its contributions through a label of its own.
        label_id:
            goal.label_id ??
            (
                await createLabel({
                    user_id: goal.user_id,
                    name: goal.name,
                    source: 'saving_goal',
                })
            ).id,
    }),
);

export const createRealEstateDetail = factory('real_estate_details', () => ({
    property_type: 'residential',
    purchase_price: 20000000,
    purchase_date: now().subMonths(24),
}));

export const createLoanDetail = factory('loan_details', () => ({
    annual_interest_rate: 3,
    loan_term_months: 240,
    start_date: now().subMonths(24),
    original_amount: 10000000,
}));

export async function createExchangeRate(attributes: Row): Promise<void> {
    await link('exchange_rates', {
        created_at: now(),
        updated_at: now(),
        ...attributes,
    });
}

export const createDashboard = factory('dashboards', (index) => ({
    name: `Test Dashboard ${index}`,
    position: 0,
}));

export const createDashboardWidget = factory('dashboard_widgets', () => ({
    position: 0,
    width: '1/1',
    height: 'm',
}));

/** One of the app's own widgets, at the size it is added with. */
export const systemWidget = (name: string): State => ({
    attributes: {
        system_widget: name,
        width: '1/1',
        height: ['net-worth', 'account-balances', 'top-categories'].includes(
            name,
        )
            ? 'l'
            : 'm',
    },
});

/** A widget as if already compiled: `createCompiledWidget()` makes a real one. */
export const createWidgetDefinition = factory('widget_definitions', (index) => {
    const name = `Test Widget ${index}`;

    return {
        name,
        manifest: {
            name,
            size: {
                width: '1/2',
                height: 'm',
                allowed_widths: ['1/2', '1/1'],
            },
            data: { accounts: { endpoint: 'GET /accounts' } },
        },
        source: 'export default function Widget() { return <div />; }',
        compiled_js:
            'import{jsx as e}from"react/jsx-runtime";function t(){return e("div",{})}export{t as default};',
        revision: 1,
        created_via: 'mcp',
    };
});

export const createAchievement = factory(
    'achievements',
    () => ({
        key: 'net_worth.2',
        achieved_on: now().subMonths(6).startOfMonth(),
        value: 2590000,
        currency_code: 'EUR',
    }),
    {},
    inSpaceOfUser,
);

export const createSuggestionRun = factory('suggestion_runs', () => ({
    status: 'completed',
    transactions_considered: 100,
    suggestions_count: 5,
}));

export const createRuleSuggestion = factory('rule_suggestions', (index) => ({
    group_key: `merchant ${index}`,
    match_field: 'description',
    match_operator: 'contains',
    match_token: `merchant ${index}`,
    confidence: 0.9,
    group_size: 10,
    sample_descriptions: [`Merchant ${index} 0001`],
    status: 'pending',
}));

export const createMonthlySummary = factory(
    'monthly_summaries',
    () => ({
        period: now().subMonth().toMonthString(),
        payload: monthlySummaryPayload(),
        card: 'savings_rate',
        complete: true,
    }),
    { sent: () => ({ attributes: { sent_at: now() } }) },
    inSpaceOfUser,
);

/** The figures of a month a report froze: the euro amounts the summary tests read back. */
function monthlySummaryPayload(): Row {
    const savingsRates = [
        11.2, 18.4, 9.6, 4.1, 12.0, 21.5, 16.8, 24.0, 27.2, 30.4, 32.8, 35.5,
    ];

    return {
        period: now().subMonth().toMonthString(),
        currency: 'EUR',
        complete: true,
        has_history: true,
        net_worth: {
            current: 16022305,
            previous: 15705805,
            diff: 316500,
            diff_percent: 2.0,
            year_percent: 18.4,
            history: Array.from({ length: 13 }, (_, index) => ({
                month: now()
                    .subMonths(13 - index)
                    .toMonthString(),
                value: 13500000 + index * 210000,
            })),
        },
        cashflow: {
            income: 385000,
            expense: 248195,
            net: 136805,
            savings_rate: 35.5,
            previous: {
                income: 385000,
                expense: 258800,
                net: 126200,
                savings_rate: 32.8,
            },
            expense_change_percent: -4.1,
        },
        savings_rate_history: savingsRates.map((rate, index) => ({
            month: now()
                .subMonths(12 - index)
                .toMonthString(),
            rate,
        })),
        streak_months: 5,
        best_savings_rate_in_year: true,
        categories: {
            total: 248195,
            count: 14,
            top_share: 69.9,
            top: [
                {
                    name: 'Housing',
                    amount: 89000,
                    share: 35.9,
                    previous_amount: 81200,
                    change_percent: 9.6,
                },
                {
                    name: 'Groceries',
                    amount: 50240,
                    share: 20.2,
                    previous_amount: 42000,
                    change_percent: 19.6,
                },
                {
                    name: 'Restaurants',
                    amount: 34115,
                    share: 13.8,
                    previous_amount: 38944,
                    change_percent: -12.4,
                },
            ],
        },
        biggest_drop: {
            name: 'Restaurants',
            amount: 34115,
            previous_amount: 38944,
            change_percent: -12.4,
        },
        invested: {
            contributed: 3874025,
            value: 4698025,
            gain: 824000,
            currency: 'EUR',
        },
        budgets: {
            total: 6,
            met: 4,
            overspent: [
                { name: 'Groceries', over_by: 8240 },
                { name: 'Leisure', over_by: 3110 },
            ],
        },
        goal: {
            name: 'Trip to Japan',
            saved: 310000,
            target: 500000,
            percent: 62.0,
            monthly_pace: 40000,
            eta_month: now().addMonths(5).toMonthString(),
        },
        todos: {
            uncategorised: { count: 12, amount: 21480 },
            rule_suggestions: { count: 3, transactions: 41 },
            expiring_connections: [{ bank: 'BBVA', days: 6 }],
        },
        account_names: ['BBVA · Salary account', 'MyInvestor · Funds'],
    };
}

/** The user said yes to the AI reading their movements. */
export async function recordAiConsent(user: Row): Promise<void> {
    await insert('ai_consents', [
        {
            id: uuid(),
            user_id: user.id,
            scope: 'finance',
            version: '1',
            accepted_at: now(),
            created_at: now(),
            updated_at: now(),
        },
    ]);
}

export async function hasActiveAiConsent(user: Row): Promise<boolean> {
    const consents = await rows('ai_consents', {
        user_id: user.id,
        revoked_at: null,
    });

    return consents.length > 0;
}

/** Stores a feature flag's value for a user, or for guests: its global switch. */
export async function setFeature(
    name: string,
    user: Row | null,
    value: unknown,
): Promise<void> {
    await link('features', {
        name: `App\\Features\\${name}`,
        scope:
            user === null ? '__laravel_null' : `App\\Models\\User|${user.id}`,
        value: JSON.stringify(value),
        created_at: now(),
        updated_at: now(),
    });
}

/** Encrypts as Laravel's `Crypt::encryptString()`, for the columns the app decrypts. */
export function encrypt(value: string): string {
    const iv = randomBytes(16);
    const cipher = createCipheriv('aes-256-cbc', APP_KEY, iv);
    const payload = {
        iv: iv.toString('base64'),
        value: cipher.update(value, 'utf8', 'base64') + cipher.final('base64'),
    };
    const mac = createHmac('sha256', APP_KEY)
        .update(payload.iv + payload.value)
        .digest('hex');

    return Buffer.from(JSON.stringify({ ...payload, mac, tag: '' })).toString(
        'base64',
    );
}

export function decrypt(encrypted: string): string {
    const { iv, value } = JSON.parse(
        Buffer.from(encrypted, 'base64').toString(),
    );
    const decipher = createDecipheriv(
        'aes-256-cbc',
        APP_KEY,
        Buffer.from(iv, 'base64'),
    );

    return decipher.update(value, 'base64', 'utf8') + decipher.final('utf8');
}

/** A personal access token of the user's, as their settings screen would hand it out. */
export async function createToken(
    user: Row,
    abilities: string[],
): Promise<string> {
    const secret = randomBytes(20).toString('hex');
    const hash = createHash('sha256').update(secret).digest('hex');

    await link('personal_access_tokens', {
        tokenable_type: 'App\\Models\\User',
        tokenable_id: user.id,
        name: 'mcp',
        token: hash,
        abilities: JSON.stringify(abilities),
        created_at: now(),
        updated_at: now(),
    });

    const [{ id }] = await rows('personal_access_tokens', { token: hash });

    return `${id}|${secret}`;
}

/** So a test gets the same rows whatever ran before it. */
export function resetFactories(): void {
    spaces.clear();
    sequence = 0;
    resetIds();
}
