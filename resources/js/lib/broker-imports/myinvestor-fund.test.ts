import { readBrokerImport } from '@/lib/broker-imports/broker-import';
import { brokerLinkAfterImport } from '@/lib/broker-imports/broker-memory';
import { detectBrokerFile } from '@/lib/broker-imports/detect';
import {
    isinFromFileName,
    parseMyInvestorFund,
} from '@/lib/broker-imports/myinvestor-fund';
import {
    myInvestorFundAwaitsHolder,
    myInvestorFundPayload,
    type MyInvestorFundImport,
} from '@/lib/broker-imports/myinvestor-fund-import';
import { runMyInvestorFundImport } from '@/lib/broker-imports/myinvestor-run';
import { fixtureGrid } from '@/lib/broker-imports/testing';
import { type BrokerLink } from '@/lib/broker-imports/types';
import { type Account } from '@/types/account';
import { readFileSync } from 'node:fs';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));

vi.mock('axios', () => ({ default: { post } }));

vi.mock('@/lib/import-config-storage', () => ({
    saveBrokerLink: vi.fn(),
}));

const TODAY = '2026-07-01';
const ISIN = 'ES0000000009';
const FILE_NAME = `Plusvalías y minusvalías fondo ${ISIN}.csv`;

/** A fixture under the name MyInvestor gives the download, which carries the ISIN. */
function fundFile(fixture: string, name: string = FILE_NAME): File {
    return new File(
        [readFileSync(`resources/js/lib/__fixtures__/${fixture}`)],
        name,
    );
}

function anAccount(overrides: Partial<Account>): Account {
    return {
        id: 'account',
        name: 'Account',
        bank: null,
        type: 'investment',
        currency_code: 'EUR',
        banking_connection_id: null,
        external_account_id: null,
        linked_at: null,
        ...overrides,
    };
}

const holderA = anAccount({ id: 'holder-a', name: 'Index fund (mine)' });
const holderB = anAccount({ id: 'holder-b', name: 'Index fund (partner)' });

/** What the first import of the fixture into an account leaves behind. */
function fundLink(
    accountId: string,
    overrides: Partial<BrokerLink['config']> = {},
): BrokerLink {
    return {
        accountId,
        config: {
            broker: 'myinvestor_fund',
            isin: ISIN,
            lastImportedAt: '2025-04-01T10:00:00.000Z',
            lastValueDate: '2025-04-01',
            // The lots up to then: 01/08/2024 and the two of 15/03/2025.
            lastInvestedMinor: 21_050,
            lastValueMinor: 25_000,
            ...overrides,
        },
    };
}

function readFund(
    links: BrokerLink[],
    accounts: Account[] = [holderA, holderB],
    file: File = fundFile('myinvestor-fund.csv'),
): Promise<MyInvestorFundImport> {
    return readBrokerImport(
        file,
        accounts,
        null,
        async () => links,
        TODAY,
    ) as Promise<MyInvestorFundImport>;
}

describe('MyInvestor fund gains export', () => {
    it('is told apart by its header and reads one lot per row', async () => {
        const grid = await fixtureGrid('myinvestor-fund.csv');
        const file = parseMyInvestorFund(grid, FILE_NAME);

        expect(detectBrokerFile(grid)).toBe('myinvestor_fund');
        expect(file.isin).toBe(ISIN);
        expect(file.currency).toBe('EUR');
        expect(file.lots).toEqual([
            { date: '2026-02-05', invested: 150_000, marketValue: 162_075 },
            { date: '2025-03-15', invested: 10_000, marketValue: 12_140 },
            { date: '2025-03-15', invested: 5_050, marketValue: 6_130 },
            { date: '2024-08-01', invested: 6_000, marketValue: 8_742 },
            { date: '2026-06-10', invested: 9_995, marketValue: 9_810 },
        ]);
    });

    it.each([
        [FILE_NAME, ISIN],
        ['Plusvalías y minusvalías fondo IE00BYX5NX33 (1).csv', 'IE00BYX5NX33'],
        ['plusvalias fondo ie0002639668.csv', 'IE0002639668'],
        ['Plusvalías y minusvalías.csv', null],
    ])('takes the ISIN from the file name %s', (name, isin) => {
        expect(isinFromFileName(name)).toBe(isin);
    });

    it('writes what was invested each day and, today, what the lots are worth', async () => {
        const broker = await readFund([]);
        const payload = myInvestorFundPayload(broker);
        const on = (day: string) =>
            payload.find((balance) => balance.balance_date === day);

        expect(broker.plan).toEqual({
            portfolio: { kind: 'create' },
            fund: ISIN,
            currentValue: 198_897,
            otherHolderAnswered: false,
        });
        expect(payload[0]).toEqual({
            balance_date: '2024-08-01',
            balance: 6_000,
            invested_amount: 6_000,
        });
        expect(on('2025-03-15')?.invested_amount).toBe(21_050);
        expect(on('2026-06-10')?.balance).toBe(181_045);
        expect(payload.at(-1)).toEqual({
            balance_date: TODAY,
            balance: 198_897,
            invested_amount: 181_045,
        });
    });

    it('asks for the fund when the file name carries no ISIN', async () => {
        const broker = await readFund(
            [fundLink(holderA.id)],
            [holderA],
            fundFile('myinvestor-fund.csv', 'Plusvalías y minusvalías.csv'),
        );

        expect(broker.file.isin).toBeNull();
        expect(broker.plan.fund).toBe('');
        // With no ISIN to go by, no account of another fund is guessed.
        expect(broker.plan.portfolio).toEqual({ kind: 'create' });
        expect(broker.memory).toBeUndefined();
    });

    it('goes back to the account a later export of the same lots went to, writing only the days since', async () => {
        const broker = await readFund([
            fundLink(holderA.id, { isin: 'IE0000000101' }),
            fundLink(holderB.id),
        ]);
        const payload = myInvestorFundPayload(broker);

        expect(broker.plan.portfolio).toEqual({
            kind: 'existing',
            accountId: holderB.id,
        });
        expect(broker.memory?.accountId).toBe(holderB.id);
        // The value written on the last import's day stands.
        expect(payload[0].balance_date).toBe('2025-04-02');
        expect(payload.at(-1)?.balance).toBe(198_897);
    });

    it('takes a purchase that showed up after the last import, dated before it, as the same holder', async () => {
        // The last import, on 15/06/2026, did not see the lot of 10/06/2026 yet.
        const lateLot = fundLink(holderB.id, {
            lastValueDate: '2026-06-15',
            lastInvestedMinor: 181_045 - 9_995,
        });
        const broker = await readFund([lateLot]);

        expect(broker.memory?.accountId).toBe(holderB.id);
        // The days since that purchase are written again, with it.
        expect(myInvestorFundPayload(broker)[0]).toEqual({
            balance_date: '2026-06-02',
            balance: 171_050,
            invested_amount: 171_050,
        });
    });

    it('does not take a gap no recent purchase explains as the same holder', async () => {
        const broker = await readFund([
            fundLink(holderB.id, {
                lastValueDate: '2026-06-15',
                lastInvestedMinor: 181_045 - 5_000,
            }),
        ]);

        expect(broker.memory).toBeUndefined();
        expect(broker.otherHolderLink?.accountId).toBe(holderB.id);
    });

    it('picks, of the accounts a fund went to, the one whose lots the file continues', async () => {
        const broker = await readFund([
            fundLink(holderA.id, {
                lastImportedAt: '2026-01-01T10:00:00.000Z',
                lastValueDate: '2025-01-02',
                lastInvestedMinor: 20_000,
            }),
            fundLink(holderB.id),
        ]);

        expect(broker.memory?.accountId).toBe(holderB.id);
    });

    it("asks where a file goes that doesn't continue the fund's account", async () => {
        const broker = await readFund(
            [fundLink(holderA.id)],
            [holderA],
            fundFile('myinvestor-fund-other-holder.csv'),
        );

        expect(broker.plan.portfolio).toEqual({ kind: 'create' });
        expect(broker.memory).toBeUndefined();
        expect(broker.otherHolderLink?.accountId).toBe(holderA.id);
        expect(myInvestorFundAwaitsHolder(broker)).toBe(true);
        // Picked anyway, every day is written again from the file.
        expect(
            myInvestorFundPayload({
                ...broker,
                plan: {
                    ...broker.plan,
                    portfolio: { kind: 'existing', accountId: holderA.id },
                },
            })[0].balance_date,
        ).toBe('2025-01-02');
    });

    it('remembers the ISIN, what was invested and the value on the account', async () => {
        const broker = await readFund([]);

        expect(
            brokerLinkAfterImport(
                broker,
                { portfolio: holderA },
                new Date(`${TODAY}T09:00:00Z`),
            ),
        ).toEqual({
            accountId: holderA.id,
            config: {
                broker: 'myinvestor_fund',
                isin: ISIN,
                lastImportedAt: `${TODAY}T09:00:00.000Z`,
                lastInvestedMinor: 181_045,
                lastValueMinor: 198_897,
                lastValueDate: TODAY,
            },
        });
    });

    it('remembers no ISIN for a file whose name has none', async () => {
        const broker = await readFund(
            [],
            [],
            fundFile('myinvestor-fund.csv', 'export.csv'),
        );

        expect(
            brokerLinkAfterImport(
                {
                    ...broker,
                    plan: { ...broker.plan, fund: 'IE0000000101' },
                },
                { portfolio: holderA },
                new Date(),
            )?.config.isin,
        ).toBeNull();
    });

    it('fails a file with a lot whose amounts cannot be read', () => {
        expect(() =>
            parseMyInvestorFund(
                [
                    [
                        'Fecha fiscal',
                        'Inversión',
                        'Valor de mercado',
                        'Resultado fiscal',
                    ],
                    ['01/08/2024', '60', 'n/d', ''],
                ],
                FILE_NAME,
            ),
        ).toThrow();
    });
});

describe('runMyInvestorFundImport', () => {
    beforeEach(() => {
        post.mockReset();
        post.mockImplementation(async (url: string, body: unknown) =>
            String(url).includes('balances')
                ? { data: { written: 1 } }
                : {
                      data: anAccount({
                          id: 'new-fund',
                          ...(body as { name: string }),
                      }),
                  },
        );
    });

    it('creates an investment account named after the fund at MyInvestor and writes its balances', async () => {
        const bank = {
            id: 'bank-mi',
            user_id: null,
            name: 'MyInvestor',
            logo: null,
        };
        const onAccountCreated = vi.fn();
        const result = await runMyInvestorFundImport(await readFund([]), {
            rows: [],
            accounts: [],
            categories: [],
            banks: [bank],
            automationRules: [],
            onAccountCreated,
        });

        expect(post.mock.calls[0][1]).toEqual({
            name: `MyInvestor · ${ISIN}`,
            type: 'investment',
            currency_code: 'EUR',
            bank_id: bank.id,
        });
        expect(onAccountCreated).toHaveBeenCalledWith(
            'portfolio',
            expect.objectContaining({ id: 'new-fund' }),
        );
        const balances = post.mock.calls
            .filter(([url]) => String(url).includes('balances'))
            .flatMap(([, body]) => (body as { balances: unknown[] }).balances);

        expect(balances.at(-1)).toEqual({
            balance_date: TODAY,
            balance: 198_897,
            invested_amount: 181_045,
        });
        expect(result.outcome.successCount).toBe(0);
        expect(result.balancesFailed).toBe(false);
    });
});
