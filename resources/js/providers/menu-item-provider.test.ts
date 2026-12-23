import { type Features } from '@/types';
import { describe, expect, it } from 'vitest';
import {
    footerNavItems,
    getMainNavItems,
    getMobileLabel,
    getMobileNavItems,
    getMoreNavItems,
    getOrganizeNavItems,
    isNavItemActive,
    isSettingsPage,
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
            'Connections',
            'Transactions',
            'Budgets',
        ]);
    });

    it("labels the mobile bar with the sidebar's own words, Accounts included", () => {
        expect(mobileBar({}, 'es')).toEqual([
            'Panel',
            'Flujo de Caja',
            'Cuentas',
            'Movimientos',
        ]);
        expect(mobileBar({}, 'en')).toEqual([
            'Dashboard',
            'Cashflow',
            'Accounts',
            'Transactions',
        ]);
    });

    it('reads the language from a regional locale', () => {
        expect(mobileBar({}, 'es-ES')).toEqual(mobileBar({}, 'es'));
        expect(mobileBar({}, 'es-MX')).toEqual(mobileBar({}, 'es'));
        expect(mobileBar({}, 'en-GB')).toEqual(mobileBar({}, 'en'));
        expect(getMobileLabel('more', 'es-MX')).toBe('Más');
    });

    it('falls back to English for a language without labels', () => {
        expect(mobileBar({}, 'de-DE')).toEqual([
            'Dashboard',
            'Cashflow',
            'Accounts',
            'Transactions',
        ]);
        expect(getMobileLabel('more', 'de-DE')).toBe('More');
    });

    it('labels the mobile bar in French', () => {
        const flagOff = ['Tableau', 'Trésorerie', 'Comptes', 'Transactions'];
        const flagOn = ['Tableau', 'Trésorerie', 'Prévision', 'Transactions'];

        expect(mobileBar({}, 'fr')).toEqual(flagOff);
        expect(mobileBar({}, 'fr-FR')).toEqual(flagOff);
        expect(mobileBar({ forecast: true }, 'fr')).toEqual(flagOn);
        expect(mobileBar({ forecast: true }, 'fr-FR')).toEqual(flagOn);
        expect(getMobileLabel('more', 'fr')).toBe('Plus');
    });

    it('puts Forecast after Cashflow with the flag on, in both the sidebar and the mobile bar', () => {
        const items = getMainNavItems(features({ forecast: true }), 'es');

        expect(items.map((item) => item.title)).toEqual([
            'Dashboard',
            'Cashflow',
            'Forecast',
            'Accounts',
            'Connections',
            'Transactions',
            'Budgets',
        ]);
    });

    it('swaps Accounts for Forecast in the mobile bar with the flag on', () => {
        expect(mobileBar({ forecast: true }, 'es')).toEqual([
            'Panel',
            'Flujo de Caja',
            'Previsión',
            'Movimientos',
        ]);
        expect(mobileBar({ forecast: true }, 'en')).toEqual([
            'Dashboard',
            'Cashflow',
            'Forecast',
            'Transactions',
        ]);
    });

    it('moves Budgets and Connections into More, with Accounts between them once Forecast takes its tab', () => {
        const more = (flags: Partial<Features>) =>
            getMoreNavItems(getMainNavItems(features(flags), 'en')).map(
                (item) => item.id,
            );

        expect(more({})).toEqual(['budgets', 'connections']);
        expect(more({ forecast: true })).toEqual([
            'budgets',
            'accounts',
            'connections',
        ]);
    });

    it('keeps the bar at four tabs plus More in every flag state', () => {
        for (const flags of [{}, { forecast: true }, { cashflow: false }]) {
            expect(
                getMobileNavItems(getMainNavItems(features(flags), 'en'))
                    .length,
            ).toBeLessThanOrEqual(4);
        }
    });

    it('lists the Organize pages, the categorization hub holding its three tabs', () => {
        const organize = getOrganizeNavItems();

        expect(organize.map((item) => item.title)).toEqual([
            'Categories, labels & rules',
            'Monthly summaries',
        ]);
        expect(organize[0].children?.map((item) => item.title)).toEqual([
            'Categories',
            'Labels',
            'Rules',
        ]);
    });

    it('marks a hub active on any of its pages, and nothing else', () => {
        const [categorization, summaries] = getOrganizeNavItems();

        expect(
            isNavItemActive('/settings/automation-rules?x=1', categorization),
        ).toBe(true);
        expect(isNavItemActive('/settings/labels', categorization)).toBe(true);
        expect(isNavItemActive('/summaries/abc', summaries)).toBe(true);
        expect(isNavItemActive('/settings/appearance', categorization)).toBe(
            false,
        );
        expect(isNavItemActive('/settings/labelsx', categorization)).toBe(
            false,
        );
    });

    it('lights Connections on its page, which no longer counts as a settings page', () => {
        const connections = getMainNavItems(features(), 'en').find(
            (item) => item.id === 'connections',
        )!;

        expect(isNavItemActive('/settings/connections?x=1', connections)).toBe(
            true,
        );
        expect(
            isNavItemActive(
                '/open-banking/connections/1/accounts',
                connections,
            ),
        ).toBe(true);
        expect(isNavItemActive('/settings/appearance', connections)).toBe(
            false,
        );
        expect(isSettingsPage('/settings/connections?x=1')).toBe(false);
    });

    it('tells settings pages from the Organize pages that share /settings', () => {
        expect(isSettingsPage('/settings/appearance')).toBe(true);
        expect(isSettingsPage('/settings/billing')).toBe(true);
        expect(isSettingsPage('/settings/categories')).toBe(false);
        expect(isSettingsPage('/transactions')).toBe(false);
    });
});
