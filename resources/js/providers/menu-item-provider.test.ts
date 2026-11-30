import { type Features } from '@/types';
import { describe, expect, it } from 'vitest';
import {
    footerNavItems,
    getMainNavItems,
    getMobileNavItems,
} from './menu-item-provider';

const features = (overrides: Partial<Features> = {}) =>
    ({ cashflow: true, forecast: false, ...overrides }) as Features;

const mobileBar = (flags: Partial<Features>, locale: string) =>
    getMobileNavItems(getMainNavItems(features(flags), locale)).map(
        (item) => item.mobileTitle,
    );

describe('menu item provider', () => {
    it('does not include community in sidebar footer nav items', () => {
        expect(footerNavItems).not.toContainEqual(
            expect.objectContaining({ title: 'Community' }),
        );
    });

    it('leaves Forecast out with the flag off', () => {
        expect(
            getMainNavItems(features(), 'en').map((item) => item.title),
        ).toEqual([
            'Dashboard',
            'Cashflow',
            'Accounts',
            'Transactions',
            'Budgets',
        ]);
    });

    it("labels the mobile bar with the sidebar's own words, Accounts included", () => {
        expect(mobileBar({}, 'es')).toEqual([
            'Panel',
            'Cashflow',
            'Cuentas',
            'Movimientos',
            'Presupuestos',
        ]);
        expect(mobileBar({}, 'en')).toEqual([
            'Dashboard',
            'Cashflow',
            'Accounts',
            'Transactions',
            'Budgets',
        ]);
    });

    it('reads the language from a regional locale', () => {
        expect(mobileBar({}, 'es-ES')).toEqual(mobileBar({}, 'es'));
        expect(mobileBar({}, 'es-MX')).toEqual(mobileBar({}, 'es'));
        expect(mobileBar({}, 'en-GB')).toEqual(mobileBar({}, 'en'));
    });

    it('falls back to English for a language without labels', () => {
        expect(mobileBar({}, 'de-DE')).toEqual([
            'Dashboard',
            'Cashflow',
            'Accounts',
            'Transactions',
            'Budgets',
        ]);
    });

    it('labels the mobile bar in French', () => {
        const flagOff = [
            'Tableau',
            'Trésorerie',
            'Comptes',
            'Transactions',
            'Budgets',
        ];
        const flagOn = [
            'Tableau',
            'Trésorerie',
            'Prévision',
            'Transactions',
            'Budgets',
        ];

        expect(mobileBar({}, 'fr')).toEqual(flagOff);
        expect(mobileBar({}, 'fr-FR')).toEqual(flagOff);
        expect(mobileBar({ forecast: true }, 'fr')).toEqual(flagOn);
        expect(mobileBar({ forecast: true }, 'fr-FR')).toEqual(flagOn);
    });

    it('puts Forecast after Cashflow with the flag on, in both the sidebar and the mobile bar', () => {
        const items = getMainNavItems(features({ forecast: true }), 'es');

        expect(items.map((item) => item.title)).toEqual([
            'Dashboard',
            'Cashflow',
            'Forecast',
            'Accounts',
            'Transactions',
            'Budgets',
        ]);
    });

    it('swaps Accounts for Forecast in the mobile bar with the flag on', () => {
        expect(mobileBar({ forecast: true }, 'es')).toEqual([
            'Panel',
            'Cashflow',
            'Previsión',
            'Movimientos',
            'Presupuestos',
        ]);
        expect(mobileBar({ forecast: true }, 'en')).toEqual([
            'Dashboard',
            'Cashflow',
            'Forecast',
            'Transactions',
            'Budgets',
        ]);
    });
});
