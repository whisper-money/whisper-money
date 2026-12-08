import { index as integrationRequestsIndex } from '@/actions/App/Http/Controllers/Admin/IntegrationRequestController';
import { index as newslettersIndex } from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { index as usersIndex } from '@/actions/App/Http/Controllers/Admin/UserController';
import {
    commands as commandsIndex,
    index as overview,
} from '@/actions/App/Http/Controllers/AdminController';
import HeadingSmall from '@/components/heading-small';
import { PageHeader } from '@/components/page-header';
import {
    SectionNav,
    type SectionNavEntry,
    type SectionNavItem,
} from '@/components/section-nav';
import { resolveUrl } from '@/lib/utils';
import { type SharedData } from '@/types';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import {
    LayoutDashboard,
    Mail,
    Plug,
    Terminal,
    Users,
    type LucideIcon,
} from 'lucide-react';
import { type PropsWithChildren, type ReactNode } from 'react';

type AdminSharedData = SharedData & {
    /** Shared on admin routes only, by EnsureUserIsAdmin. */
    pendingIntegrationRequestCount?: number;
};

const navItem = (
    title: string,
    href: string,
    icon: LucideIcon,
    count?: number,
): SectionNavItem => ({ type: 'nav-item', title, href, icon, count });

const getNavItems = (pendingIntegrationRequests: number): SectionNavEntry[] => [
    navItem('Overview', overview().url, LayoutDashboard),
    navItem('Users', usersIndex().url, Users),
    { type: 'divider' },
    { type: 'section-header', title: 'Communication' },
    navItem('Newsletters', newslettersIndex().url, Mail),
    navItem(
        'Integration requests',
        integrationRequestsIndex().url,
        Plug,
        pendingIntegrationRequests,
    ),
    { type: 'divider' },
    { type: 'section-header', title: 'Tools' },
    navItem('Commands', commandsIndex().url, Terminal),
];

/**
 * An item is open on its own page and on every page under it, so a
 * newsletter's editor keeps Newsletters lit. The overview is the parent of
 * them all, so it is lit on `/admin` alone.
 */
export function isActiveAdminItem(
    item: SectionNavItem,
    currentPath: string,
): boolean {
    const href = resolveUrl(item.href);

    if (href === overview().url) {
        return currentPath === href;
    }

    return currentPath === href || currentPath.startsWith(`${href}/`);
}

interface AdminLayoutProps {
    /** The open page's name, as a section heading under the "Admin" title. */
    title?: string;
    description?: ReactNode;
    /** The page's actions, beside its heading. */
    actions?: ReactNode;
}

/**
 * Every admin page: the "Admin" title, the section's navigation and the open
 * page beside it. Wrap it in AppLayout, as the settings pages do.
 */
export default function AdminLayout({
    title,
    description,
    actions,
    children,
}: PropsWithChildren<AdminLayoutProps>) {
    const { url, props } = usePage<AdminSharedData>();
    const currentPath = url.split(/[?#]/)[0];

    return (
        <div className="flex flex-col gap-8 p-6">
            <PageHeader
                title={__('Admin')}
                description={__(
                    'Internal tools. Only the ADMIN_EMAIL account can open this page.',
                )}
            />

            <div className="flex flex-col gap-6 lg:flex-row lg:gap-12">
                <SectionNav
                    items={getNavItems(
                        props.pendingIntegrationRequestCount ?? 0,
                    )}
                    currentPath={currentPath}
                    testIdPrefix="admin"
                    isActive={isActiveAdminItem}
                />

                <div className="flex min-w-0 flex-1 flex-col gap-8">
                    {title && (
                        <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-3">
                            <HeadingSmall
                                title={title}
                                description={description}
                            />
                            {actions && (
                                <div className="flex flex-wrap items-center gap-2">
                                    {actions}
                                </div>
                            )}
                        </div>
                    )}
                    {children}
                </div>
            </div>
        </div>
    );
}
