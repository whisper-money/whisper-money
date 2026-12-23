import { index as apiTokensIndex } from '@/actions/App/Http/Controllers/Settings/ApiTokenController';
import { index as fullImportIndex } from '@/actions/App/Http/Controllers/Settings/FullImportController';
import { index as mcpIndex } from '@/actions/App/Http/Controllers/Settings/McpTokenController';
import { index as notificationsIndex } from '@/actions/App/Http/Controllers/Settings/NotificationPreferenceController';
import {
    settingsVisibility,
    type SettingsVisibility,
} from '@/lib/settings-visibility';
import { edit as editAccount } from '@/routes/account';
import { edit as editAppearance } from '@/routes/appearance';
import { edit as editDeleteAccount } from '@/routes/delete-account';
import { billing } from '@/routes/settings';
import { type NavItem, type SharedData } from '@/types';
import { usePage } from '@inertiajs/react';

export interface SettingsNavGroup {
    id: string;
    title: string;
    items: (NavItem & { id: string })[];
}

type SettingsPage = SettingsNavGroup['items'][number] & {
    /** Offered only when this is on; to everyone when it is left out. */
    needs?: keyof SettingsVisibility;
};

const page = (
    id: string,
    title: string,
    href: NavItem['href'],
    needs?: keyof SettingsVisibility,
): SettingsPage => ({ type: 'nav-item', id, title, href, needs });

/**
 * Every settings page, once: the Settings page's navigation and the user
 * menu's Settings level both render this list. The pages you organize your
 * money with (categorization, monthly summaries) live in the user menu's
 * Organize group instead, and Connections in the main navigation.
 * Titles are translation keys, translated where they are rendered.
 */
const SETTINGS_PAGES: { id: string; title: string; pages: SettingsPage[] }[] = [
    {
        id: 'preferences',
        title: 'Preferences',
        pages: [
            page('appearance', 'Appearance', editAppearance()),
            page(
                'notifications',
                'Notifications',
                notificationsIndex(),
                'notifications',
            ),
            page(
                'full-import',
                'Import from another app',
                fullImportIndex(),
                'fullImport',
            ),
        ],
    },
    {
        id: 'integrations',
        title: 'Integrations',
        pages: [
            page('ai-connector', 'AI Connector', mcpIndex(), 'aiConnector'),
            page('api', 'API', apiTokensIndex(), 'api'),
        ],
    },
    {
        id: 'profile',
        title: 'Your profile',
        pages: [
            page('profile', 'Profile', editAccount(), 'userAccount'),
            page('billing', 'Plan and billing', billing(), 'managePlan'),
            page(
                'delete-account',
                'Delete account',
                editDeleteAccount(),
                'deleteAccount',
            ),
        ],
    },
];

/** The settings the reader is offered, without the groups left empty. */
export function useSettingsNav(): SettingsNavGroup[] {
    const { subscriptionsEnabled, auth, features } =
        usePage<SharedData>().props;
    const visible = settingsVisibility({
        subscriptionsEnabled,
        isDemoAccount: auth?.isDemoAccount ?? false,
        isSharedAccount: auth?.isSharedAccount ?? false,
        showFullImport: features?.fullImportSettings ?? false,
    });

    return SETTINGS_PAGES.map(({ id, title, pages }) => ({
        id,
        title,
        items: pages.filter(({ needs }) => !needs || visible[needs]),
    })).filter((group) => group.items.length > 0);
}
