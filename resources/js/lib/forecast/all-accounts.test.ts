import { allForecast } from '@/pages/forecast/forecast.fixture';
import { describe, expect, it } from 'vitest';
import { accountSheetForecast } from './all-accounts';

describe('accountSheetForecast', () => {
    it('opens on the account the warning points at', () => {
        expect(accountSheetForecast(allForecast(), undefined).account.id).toBe(
            'checking',
        );
    });

    it('opens on the first day-to-day account without a warning, never a projection-only one', () => {
        const forecast = allForecast();
        const [checking, savings] = forecast.accountForecasts;

        expect(
            accountSheetForecast(
                {
                    ...forecast,
                    alert: { ...forecast.alert, level: 'ok', accountId: null },
                    accountForecasts: [
                        {
                            ...checking,
                            id: 'fund',
                            type: 'investment',
                            projectionOnly: true,
                        },
                        savings,
                    ],
                },
                undefined,
            ).account.id,
        ).toBe('savings');
    });
});
