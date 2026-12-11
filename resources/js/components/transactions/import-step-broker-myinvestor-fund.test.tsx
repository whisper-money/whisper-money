import { parseMyInvestorFund } from '@/lib/broker-imports/myinvestor-fund';
import {
    defaultMyInvestorFundPlan,
    type MyInvestorFundImport,
} from '@/lib/broker-imports/myinvestor-fund-import';
import { fixtureGrid } from '@/lib/broker-imports/testing';
import type { Account } from '@/types/account';
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { ImportStepBrokerMyInvestorFund } from './import-step-broker-myinvestor-fund';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({ props: { locale: 'en' } }),
}));

const holderA: Account = {
    id: 'holder-a',
    name: 'Index fund (mine)',
    bank: null,
    type: 'investment',
    currency_code: 'EUR',
    banking_connection_id: null,
    external_account_id: null,
    linked_at: null,
};

async function fundImport(
    fileName: string,
    overrides: Partial<MyInvestorFundImport> = {},
): Promise<MyInvestorFundImport> {
    const file = parseMyInvestorFund(
        await fixtureGrid('myinvestor-fund.csv'),
        fileName,
    );

    return {
        kind: 'myinvestor_fund',
        file,
        today: '2026-07-01',
        plan: defaultMyInvestorFundPlan(file),
        ...overrides,
    };
}

function renderStep(broker: MyInvestorFundImport, onPlanChange = vi.fn()) {
    render(
        <ImportStepBrokerMyInvestorFund
            broker={broker}
            accounts={[holderA]}
            onPlanChange={onPlanChange}
            onNext={vi.fn()}
            onBack={vi.fn()}
        />,
    );

    return onPlanChange;
}

describe('ImportStepBrokerMyInvestorFund', () => {
    it('names the new account after the ISIN in the file name', async () => {
        renderStep(await fundImport('Plusvalías fondo ES0000000009.csv'));

        expect(screen.getByText('Fund ES0000000009')).toBeTruthy();
        expect(screen.queryByLabelText('Fund name or ISIN')).toBeNull();
        expect(
            screen
                .getByRole('button', { name: 'Preview' })
                .hasAttribute('disabled'),
        ).toBe(false);
    });

    it('asks for the fund when the file name has no ISIN, and waits for it', async () => {
        const onPlanChange = renderStep(await fundImport('export.csv'));

        expect(
            screen
                .getByRole('button', { name: 'Preview' })
                .hasAttribute('disabled'),
        ).toBe(true);

        fireEvent.change(screen.getByLabelText('Fund name or ISIN'), {
            target: { value: 'My index fund' },
        });

        expect(onPlanChange).toHaveBeenCalledWith(
            expect.objectContaining({ fund: 'My index fund' }),
        );
    });

    it("asks where a file goes that doesn't continue the fund's account", async () => {
        const onPlanChange = renderStep(
            await fundImport('Plusvalías fondo ES0000000009.csv', {
                otherHolderLink: {
                    accountId: holderA.id,
                    config: {
                        broker: 'myinvestor_fund',
                        isin: 'ES0000000009',
                        lastImportedAt: '2026-01-01T00:00:00.000Z',
                    },
                },
            }),
        );

        expect(
            screen.getByText(
                /This fund already went into “Index fund \(mine\)”/,
            ),
        ).toBeTruthy();
        expect(
            screen
                .getByRole('button', { name: 'Preview' })
                .hasAttribute('disabled'),
        ).toBe(true);

        fireEvent.click(
            screen.getByRole('button', {
                name: "Another holder's: new account",
            }),
        );

        expect(onPlanChange).toHaveBeenCalledWith(
            expect.objectContaining({
                portfolio: { kind: 'create' },
                otherHolderAnswered: true,
            }),
        );
    });
});
