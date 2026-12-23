import { index as accountsIndex } from '@/actions/App/Http/Controllers/AccountController';
import { index as budgetsIndex } from '@/actions/App/Http/Controllers/BudgetController';
import { index as forecastIndex } from '@/actions/App/Http/Controllers/ForecastController';
import { index as automationRulesIndex } from '@/actions/App/Http/Controllers/Settings/AutomationRuleController';
import { index as categoriesIndex } from '@/actions/App/Http/Controllers/Settings/CategoryController';
import { index as labelsIndex } from '@/actions/App/Http/Controllers/Settings/LabelController';
import { index as transactionsIndex } from '@/actions/App/Http/Controllers/TransactionController';
import { resolveUrl } from '@/lib/utils';
import { cashflow, dashboard } from '@/routes';
import { index as monthlySummariesIndex } from '@/routes/monthly-summaries';
import { index as connectionsIndex } from '@/routes/settings/connections';
import { Features, NavItem } from '@/types';
import {
    ChartSpline,
    CreditCard,
    FileText,
    Landmark,
    Layers,
    LayoutGrid,
    PiggyBank,
    Receipt,
    TrendingUp,
} from 'lucide-react';

/**
 * The bottom bar's labels: the sidebar's own words, shortened only where a
 * word would not fit the bar at 390px, never swapped for a different one.
 */
const mobileLabels: Record<string, Record<string, string>> = {
    en: {
        dashboard: 'Dashboard',
        cashflow: 'Cashflow',
        forecast: 'Forecast',
        accounts: 'Accounts',
        transactions: 'Transactions',
        budgets: 'Budgets',
        more: 'More',
    },
    es: {
        dashboard: 'Panel',
        cashflow: 'Flujo de Caja',
        forecast: 'Previsión',
        accounts: 'Cuentas',
        transactions: 'Movimientos',
        budgets: 'Presupuestos',
        more: 'Más',
    },
    fr: {
        dashboard: 'Tableau',
        cashflow: 'Trésorerie',
        forecast: 'Prévision',
        accounts: 'Comptes',
        transactions: 'Transactions',
        budgets: 'Budgets',
        more: 'Plus',
    },
};

/**
 * Looked up by the language subtag, so a regional tag (`es-MX`, `fr-FR`) still
 * finds its labels; an unknown language falls back to English.
 */
export function getMobileLabel(key: string, locale: string): string {
    const language = locale.split(/[-_]/)[0].toLowerCase();

    return (mobileLabels[language] ?? mobileLabels['en'])[key];
}

/** Its URL stays under /settings, where emails and bank redirects point. */
const connectionsNavItem: NavItem = {
    type: 'nav-item',
    id: 'connections',
    title: 'Connections',
    href: connectionsIndex(),
    icon: Landmark,
    description: 'Synced banks and brokers',
    // A connection's synced accounts, opened from its card.
    activePaths: ['/open-banking/connections'],
    // The bar is full: Connections opens More.
    mobile: false,
};

export function getMainNavItems(features: Features, locale: string): NavItem[] {
    const items: NavItem[] = [
        {
            type: 'nav-item',
            id: 'dashboard',
            title: 'Dashboard',
            mobileTitle: getMobileLabel('dashboard', locale),
            href: dashboard(),
            icon: LayoutGrid,
        },
    ];

    if (features.cashflow) {
        items.push({
            type: 'nav-item',
            id: 'cashflow',
            title: 'Cashflow',
            mobileTitle: getMobileLabel('cashflow', locale),
            href: cashflow(),
            icon: TrendingUp,
        });
    }

    if (features.forecast) {
        items.push({
            type: 'nav-item',
            id: 'forecast',
            title: 'Forecast',
            mobileTitle: getMobileLabel('forecast', locale),
            href: forecastIndex(),
            icon: ChartSpline,
        });
    }

    items.push(
        {
            type: 'nav-item',
            id: 'accounts',
            title: 'Accounts',
            mobileTitle: getMobileLabel('accounts', locale),
            href: accountsIndex(),
            icon: CreditCard,
            description: 'Balances and net worth',
            // Forecast takes its place in the mobile bar: the accounts move
            // into More, and stay on the dashboard's account cards.
            mobile: !features.forecast,
        },
        connectionsNavItem,
        {
            type: 'nav-item',
            id: 'transactions',
            title: 'Transactions',
            mobileTitle: getMobileLabel('transactions', locale),
            href: transactionsIndex(),
            icon: Receipt,
        },
        {
            type: 'nav-item',
            id: 'budgets',
            title: 'Budgets',
            mobileTitle: getMobileLabel('budgets', locale),
            href: budgetsIndex(),
            icon: PiggyBank,
            description: 'Spending limits and savings goals',
            // The bar keeps four tabs and More: Budgets opens More.
            mobile: false,
        },
    );

    return items;
}

/** The mobile bottom bar: the main items, less those kept off it. */
export function getMobileNavItems(items: NavItem[]): NavItem[] {
    return items.filter((item) => item.mobile !== false);
}

/**
 * The main items the bottom bar leaves out, which open More instead: Budgets
 * first, then Accounts when Forecast took its tab, then Connections.
 */
export function getMoreNavItems(items: NavItem[]): NavItem[] {
    const kept = items.filter((item) => item.mobile === false);

    return [
        ...kept.filter((item) => item.id === 'budgets'),
        ...kept.filter((item) => item.id !== 'budgets'),
    ];
}

/**
 * The second level: pages people set up once in a while rather than every
 * day. The user menu and the phone's More sheet list them under "Organize"
 * from this one list, so the two never disagree.
 * Titles are translation keys, translated where they are rendered.
 */
export function getOrganizeNavItems(): NavItem[] {
    return [
        {
            type: 'nav-item',
            id: 'categorization',
            title: 'Categories, labels & rules',
            href: categoriesIndex(),
            icon: Layers,
            description: 'How your transactions get sorted',
            children: [
                {
                    type: 'nav-item',
                    id: 'categories',
                    title: 'Categories',
                    href: categoriesIndex(),
                },
                {
                    type: 'nav-item',
                    id: 'labels',
                    title: 'Labels',
                    href: labelsIndex(),
                },
                {
                    type: 'nav-item',
                    id: 'automation-rules',
                    title: 'Rules',
                    href: automationRulesIndex(),
                },
            ],
        },
        {
            type: 'nav-item',
            id: 'monthly-summaries',
            title: 'Monthly summaries',
            href: monthlySummariesIndex(),
            icon: FileText,
            description: "Each month's figures, with a card to share",
        },
    ];
}

/** Whether the page at `url` is the item's page or one under it. */
export function isNavItemActive(url: string, item: NavItem): boolean {
    const path = url.split(/[?#]/)[0];
    const candidates = [
        ...[item, ...(item.children ?? [])].map((candidate) =>
            resolveUrl(candidate.href),
        ),
        ...(item.activePaths ?? []),
    ];

    return candidates.some(
        (href) => path === href || path.startsWith(`${href}/`),
    );
}

export const footerNavItems: NavItem[] = [];

/** A settings page, the Organize pages and Connections, which still live under /settings, aside. */
export function isSettingsPage(url: string): boolean {
    return (
        url.startsWith('/settings/') &&
        ![connectionsNavItem, ...getOrganizeNavItems()].some((item) =>
            isNavItemActive(url, item),
        )
    );
}
