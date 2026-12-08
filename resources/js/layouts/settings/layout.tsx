import { index as apiTokensIndex } from '@/actions/App/Http/Controllers/Settings/ApiTokenController';
import { index as fullImportIndex } from '@/actions/App/Http/Controllers/Settings/FullImportController';
import { index as mcpIndex } from '@/actions/App/Http/Controllers/Settings/McpTokenController';
import { index as notificationsIndex } from '@/actions/App/Http/Controllers/Settings/NotificationPreferenceController';
import { PageHeader } from '@/components/page-header';
import { SectionNav, type SectionNavEntry } from '@/components/section-nav';
import {
    settingsVisibility,
    type SettingsVisibility,
} from '@/lib/settings-visibility';
import { edit as editAccount } from '@/routes/account';
import { edit as editAppearance } from '@/routes/appearance';
import { edit as editDeleteAccount } from '@/routes/delete-account';
import { billing } from '@/routes/settings';
import { SharedData, type NavItem } from '@/types';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { type PropsWithChildren } from 'react';

const navItem = (
    title: string,
    href: NavItem['href'],
): NavItem & { type: 'nav-item' } => ({
    type: 'nav-item' as const,
    title,
    href,
    icon: null,
});

/**
 * Preferences only: what the app looks like, tells you and connects to. The
 * pages you organize your money with (categorization, monthly summaries,
 * manage accounts) live in the user menu's Organize group instead.
 */
const getNavItems = (visibility: SettingsVisibility): SectionNavEntry[] => [
    navItem('Appearance', editAppearance()),
    ...(visibility.notifications
        ? [navItem('Notifications', notificationsIndex())]
        : []),
    navItem('Connections', '/settings/connections'),
    ...(visibility.aiConnector ? [navItem('AI Connector', mcpIndex())] : []),
    ...(visibility.api ? [navItem('API', apiTokensIndex())] : []),
    ...(visibility.fullImport
        ? [navItem('Import from another app', fullImportIndex())]
        : []),
    ...(visibility.userAccount ||
    visibility.managePlan ||
    visibility.deleteAccount
        ? [
              { type: 'divider' as const },
              { type: 'section-header' as const, title: 'Account' },
          ]
        : []),
    ...(visibility.userAccount ? [navItem('Profile', editAccount())] : []),
    ...(visibility.managePlan ? [navItem('Plan and billing', billing())] : []),
    ...(visibility.deleteAccount
        ? [navItem('Delete Account', editDeleteAccount())]
        : []),
];

export default function SettingsLayout({ children }: PropsWithChildren) {
    const { subscriptionsEnabled, auth, features } =
        usePage<SharedData>().props;
    const isDemoAccount = auth?.isDemoAccount ?? false;
    const isSharedAccount = auth?.isSharedAccount ?? false;

    // When server-side rendering, we only render the layout on the client...
    if (typeof window === 'undefined') {
        return null;
    }

    const currentPath = window.location.pathname;
    const sidebarNavItems = getNavItems(
        settingsVisibility({
            subscriptionsEnabled,
            isDemoAccount,
            isSharedAccount,
            showFullImport: features?.fullImportSettings ?? false,
        }),
    );

    return (
        <div className="flex flex-col gap-8 p-6">
            <PageHeader
                title={__('Settings')}
                description={__('Manage your profile and account settings')}
            />

            <div className="flex flex-col lg:flex-row lg:space-x-12">
                <SectionNav
                    items={sidebarNavItems}
                    currentPath={currentPath}
                    testIdPrefix="settings"
                />

                <div className="flex-1 md:max-w-4xl">
                    <section className="mt-6 max-w-3xl space-y-12 lg:mt-0">
                        {children}
                    </section>
                </div>
            </div>
        </div>
    );
}
