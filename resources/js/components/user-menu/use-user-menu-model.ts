import { index as adminIndex } from '@/actions/App/Http/Controllers/AdminController';
import { index as apiTokensIndex } from '@/actions/App/Http/Controllers/Settings/ApiTokenController';
import { index as fullImportIndex } from '@/actions/App/Http/Controllers/Settings/FullImportController';
import { index as mcpIndex } from '@/actions/App/Http/Controllers/Settings/McpTokenController';
import { index as notificationsIndex } from '@/actions/App/Http/Controllers/Settings/NotificationPreferenceController';
import DiscordIcon from '@/components/icons/DiscordIcon';
import { usePrivacyMode } from '@/contexts/privacy-mode-context';
import { useAppearance, type Appearance } from '@/hooks/use-appearance';
import {
    CHART_COLOR_SCHEMES,
    useChartColorScheme,
} from '@/hooks/use-chart-color-scheme';
import { useConnectionsNeedingAction } from '@/hooks/use-connections-needing-action';
import { useMobileNavigation } from '@/hooks/use-mobile-navigation';
import { settingsVisibility } from '@/lib/settings-visibility';
import { resolveUrl } from '@/lib/utils';
import {
    getMainNavItems,
    getMoreNavItems,
    getOrganizeNavItems,
} from '@/providers/menu-item-provider';
import { logout } from '@/routes';
import { edit as editAccount } from '@/routes/account';
import { index as progress } from '@/routes/achievements';
import { edit as editAppearance } from '@/routes/appearance';
import documentation from '@/routes/documentation';
import { billing } from '@/routes/settings';
import {
    type AchievementsProgress,
    type ChartColorScheme,
    type NavItem,
    type SharedData,
} from '@/types';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import {
    BookOpen,
    Landmark,
    LifeBuoy,
    MessageSquare,
    Shield,
    type LucideIcon,
} from 'lucide-react';
import { type ComponentType } from 'react';

type MenuIcon = LucideIcon | ComponentType<{ className?: string }>;

/** A destination: an app page, or an external page opened in a new tab. */
export interface UserMenuLink {
    kind: 'link';
    id: string;
    label: string;
    /** One line under the label, where the menu has room for it. */
    description?: string;
    icon?: MenuIcon;
    href: string;
    /** Opened in a new tab, as a plain anchor. */
    external?: boolean;
    /** Off for heavy pages nobody should load on a hover. */
    prefetch?: boolean;
    meta?: string;
    /** How many things behind it need the user, e.g. broken connections. */
    actionRequired?: string;
}

/** An entry that opens something in place (a dialog) instead of navigating. */
export interface UserMenuAction {
    kind: 'action';
    id: string;
    label: string;
    icon?: MenuIcon;
    onSelect: () => void;
    meta?: string;
}

export type UserMenuEntry = UserMenuLink | UserMenuAction;

export interface UserMenuGroup {
    id: string;
    title?: string;
    entries: UserMenuEntry[];
}

export interface UserMenuChoice<T extends string> {
    value: T;
    label: string;
}

/** A setting picked from a short list: a radio group under a title. */
export interface UserMenuChoiceSet<T extends string> {
    title: string;
    value: T;
    options: UserMenuChoice<T>[];
    select: (value: T) => void;
}

export interface UserMenuModel {
    planLabel: string | null;
    isPro: boolean;
    achievements: AchievementsProgress | null;
    progressHref: string;
    /** The main pages the phone's bottom bar leaves out (Budgets, maybe Accounts, Connections). */
    money: UserMenuGroup;
    /** The second level, the pages people set up once in a while. */
    organize: UserMenuGroup;
    /** The reader's own pages: profile, plan and billing. */
    account: UserMenuGroup;
    /** Preferences only: what the app does and its integrations. */
    settingsGroups: UserMenuGroup[];
    helpGroups: UserMenuGroup[];
    /** The theme, with the current one's label for the submenu trigger. */
    appearance: UserMenuChoiceSet<Appearance> & { label: string };
    chartScheme: UserMenuChoiceSet<ChartColorScheme>;
    moreAppearance: UserMenuLink;
    privacy: { enabled: boolean; toggle: () => void };
    /** Null for everyone but the admin. */
    admin: UserMenuLink | null;
    /** A POST: links to it must keep the route's method. */
    logoutRoute: ReturnType<typeof logout>;
    onLogout: () => void;
    version: string;
    /** Undoes the pointer lock a closing menu can leave on <body>. */
    cleanup: () => void;
}

const DISCORD_URL = 'https://discord.gg/m8hUhx6D9D';
const FEEDBACK_URL = 'https://whispermoney.userjot.com/';

function link(
    id: string,
    label: string,
    href: string,
    extra: Partial<UserMenuLink> = {},
): UserMenuLink {
    return { kind: 'link', id, label, href, ...extra };
}

/** A navigation item as a menu link, its title and description translated. */
function navLink(item: NavItem): UserMenuLink {
    return link(item.id ?? item.title, __(item.title), resolveUrl(item.href), {
        icon: item.icon as MenuIcon | undefined,
        description: item.description ? __(item.description) : undefined,
    });
}

/** Drops the groups a reader is offered nothing in. */
export function nonEmpty(groups: UserMenuGroup[]): UserMenuGroup[] {
    return groups.filter((group) => group.entries.length > 0);
}

/**
 * Everything the reorganised user menu offers, already filtered for the
 * reader: the desktop dropdown and the phone's sheet both render from it, so
 * the two never disagree about an entry.
 */
export function useUserMenuModel({
    onOpenSupport,
    onOpenIntegrationRequests,
}: {
    onOpenSupport: () => void;
    onOpenIntegrationRequests: () => void;
}): UserMenuModel {
    const cleanup = useMobileNavigation();
    const { isPrivacyModeEnabled, togglePrivacyMode } = usePrivacyMode();
    const { appearance, updateAppearance } = useAppearance();
    const { scheme, saveScheme } = useChartColorScheme();
    const connectionsNeedingAction = useConnectionsNeedingAction();
    const {
        auth,
        version,
        achievements,
        subscriptionsEnabled,
        features,
        locale,
    } = usePage<SharedData>().props;

    const visible = settingsVisibility({
        subscriptionsEnabled,
        isDemoAccount: auth.isDemoAccount ?? false,
        isSharedAccount: auth.isSharedAccount ?? false,
        // Shared on every page while the Forecast flag is on, so this is the
        // answer the settings navigation reads.
        showFullImport: features?.fullImportSettings ?? false,
    });
    const isPro = auth.hasProPlan;
    const planLabel = subscriptionsEnabled
        ? isPro
            ? __('Pro')
            : __('Free')
        : null;

    const appearanceOptions: UserMenuChoice<Appearance>[] = [
        { value: 'light', label: __('Light') },
        { value: 'dark', label: __('Dark') },
        { value: 'system', label: __('System') },
    ];

    return {
        planLabel,
        isPro,
        achievements: achievements ?? null,
        progressHref: progress.url(),
        money: {
            id: 'money',
            title: __('Money'),
            entries: getMoreNavItems(
                getMainNavItems(features, auth.user?.locale ?? locale),
            ).map((item) => ({
                ...navLink(item),
                actionRequired:
                    item.id === 'connections'
                        ? connectionsNeedingAction?.count
                        : undefined,
            })),
        },
        organize: {
            id: 'organize',
            title: __('Organize'),
            entries: getOrganizeNavItems().map(navLink),
        },
        account: {
            id: 'account',
            title: __('Account'),
            entries: [
                ...(visible.userAccount
                    ? [link('profile', __('Profile'), editAccount.url())]
                    : []),
                ...(visible.managePlan
                    ? [
                          link(
                              'billing',
                              __('Plan and billing'),
                              billing.url(),
                              {
                                  meta: planLabel ?? undefined,
                              },
                          ),
                      ]
                    : []),
            ],
        },
        settingsGroups: nonEmpty([
            {
                id: 'preferences',
                title: __('Preferences'),
                entries: [
                    ...(visible.notifications
                        ? [
                              link(
                                  'notifications',
                                  __('Notifications'),
                                  notificationsIndex.url(),
                              ),
                          ]
                        : []),
                    ...(visible.fullImport
                        ? [
                              link(
                                  'full-import',
                                  __('Import from another app'),
                                  fullImportIndex.url(),
                              ),
                          ]
                        : []),
                ],
            },
            {
                id: 'integrations',
                title: __('Integrations'),
                entries: [
                    ...(visible.aiConnector
                        ? [
                              link(
                                  'ai-connector',
                                  __('AI Connector (MCP)'),
                                  mcpIndex.url(),
                              ),
                          ]
                        : []),
                    ...(visible.api
                        ? [link('api', __('API'), apiTokensIndex.url())]
                        : []),
                ],
            },
        ]),
        helpGroups: [
            {
                id: 'help',
                entries: [
                    link(
                        'documentation',
                        __('Documentation'),
                        documentation.index.url(),
                        { icon: BookOpen, external: true },
                    ),
                    {
                        kind: 'action',
                        id: 'support',
                        label: __('Support'),
                        icon: LifeBuoy,
                        onSelect: onOpenSupport,
                    },
                    link('community', __('Community (Discord)'), DISCORD_URL, {
                        icon: DiscordIcon,
                        external: true,
                        meta: '↗',
                    }),
                ],
            },
            {
                id: 'ideas',
                title: __('Ideas'),
                entries: [
                    link('feedback', __('Send feedback'), FEEDBACK_URL, {
                        icon: MessageSquare,
                        external: true,
                        meta: '↗',
                    }),
                    {
                        kind: 'action',
                        id: 'request-integration',
                        label: __('Request integration'),
                        icon: Landmark,
                        onSelect: onOpenIntegrationRequests,
                    },
                ],
            },
        ],
        appearance: {
            title: __('Theme'),
            value: appearance,
            label:
                appearanceOptions.find((option) => option.value === appearance)
                    ?.label ?? '',
            options: appearanceOptions,
            select: updateAppearance,
        },
        chartScheme: {
            title: __('Charts'),
            value: scheme,
            options: CHART_COLOR_SCHEMES.map(({ value, label }) => ({
                value,
                label: __(label),
            })),
            select: saveScheme,
        },
        moreAppearance: link(
            'more-appearance',
            __('More appearance options…'),
            editAppearance.url(),
        ),
        privacy: {
            enabled: isPrivacyModeEnabled,
            toggle: togglePrivacyMode,
        },
        admin: auth.isAdmin
            ? link('admin', __('Admin'), adminIndex.url(), {
                  icon: Shield,
                  prefetch: false,
              })
            : null,
        logoutRoute: logout(),
        onLogout: () => {
            cleanup();
            router.flushAll();
        },
        version,
        cleanup,
    };
}
