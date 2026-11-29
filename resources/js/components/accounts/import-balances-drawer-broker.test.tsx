import { fixtureFile } from '@/lib/broker-imports/testing';
import type { Account } from '@/types/account';
import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ImportBalancesDrawer } from './import-balances-drawer';

const { fetchColumnSuggestions } = vi.hoisted(() => ({
    fetchColumnSuggestions: vi.fn(),
}));

vi.mock('@/lib/ai-import-mapping', async (importOriginal) => ({
    ...(await importOriginal<typeof import('@/lib/ai-import-mapping')>()),
    fetchColumnSuggestions,
}));

vi.mock('@/lib/import-config-storage', () => ({
    loadBalanceImportConfig: vi.fn(async () => null),
    saveBalanceImportConfig: vi.fn(),
}));

vi.mock('@/lib/posthog', () => ({ captureEvent: vi.fn() }));

vi.mock('@/components/accounts/synced-balance-notice', () => ({
    SyncedBalanceNotice: () => null,
}));

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({
        props: {
            locale: 'es',
        },
    }),
}));

const portfolio = {
    id: 'portfolio-1',
    name: 'Portfolio',
    type: 'investment',
    currency_code: 'EUR',
    banking_connection_id: null,
} as Account;

function uploadOrdersList() {
    render(
        <ImportBalancesDrawer
            open
            onOpenChange={vi.fn()}
            account={portfolio}
            accountId={portfolio.id}
        />,
    );

    fireEvent.change(
        document.querySelector('input[type="file"]') as HTMLInputElement,
        { target: { files: [fixtureFile('myinvestor-orders.xlsx')] } },
    );
}

describe("ImportBalancesDrawer with MyInvestor's orders list", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        fetchColumnSuggestions.mockResolvedValue({ cached: true, fields: {} });
    });

    it('says which file to download instead of mapping balance columns', async () => {
        uploadOrdersList();

        expect(
            await screen.findByText(/This is MyInvestor's orders list/),
        ).not.toBeNull();
        expect(
            screen.getByRole('link', {
                name: 'Which MyInvestor file to download',
            }),
        ).not.toBeNull();
        expect(
            (screen.getByRole('button', { name: 'Next' }) as HTMLButtonElement)
                .disabled,
        ).toBe(true);
        expect(fetchColumnSuggestions).not.toHaveBeenCalled();
    });

    it('drops the file picked before it, so it is not imported instead', async () => {
        render(
            <ImportBalancesDrawer
                open
                onOpenChange={vi.fn()}
                account={portfolio}
                accountId={portfolio.id}
            />,
        );
        fireEvent.change(
            document.querySelector('input[type="file"]') as HTMLInputElement,
            {
                target: {
                    files: [
                        new File(
                            ['Date,Balance\n2026-01-01,10\n'],
                            'balances.csv',
                        ),
                    ],
                },
            },
        );
        const dropzone = (await screen.findByText('balances.csv')).closest(
            '.border-dashed',
        ) as HTMLElement;

        fireEvent.drop(dropzone, {
            dataTransfer: { files: [fixtureFile('myinvestor-orders.xlsx')] },
        });

        expect(
            await screen.findByText(/This is MyInvestor's orders list/),
        ).not.toBeNull();
        expect(screen.queryByText('balances.csv')).toBeNull();
        expect(
            (screen.getByRole('button', { name: 'Next' }) as HTMLButtonElement)
                .disabled,
        ).toBe(true);
    });

    it('leaves a regular balances file to the balance mapping', async () => {
        render(
            <ImportBalancesDrawer
                open
                onOpenChange={vi.fn()}
                account={portfolio}
                accountId={portfolio.id}
            />,
        );
        fireEvent.change(
            document.querySelector('input[type="file"]') as HTMLInputElement,
            {
                target: {
                    files: [
                        new File(
                            ['Date,Balance\n2026-01-01,10\n'],
                            'balances.csv',
                        ),
                    ],
                },
            },
        );

        expect(await screen.findByText('balances.csv')).not.toBeNull();
        expect(
            screen.queryByText(/This is MyInvestor's orders list/),
        ).toBeNull();
    });
});
