import { useWebHaptics } from '@/hooks/use-web-haptics';
import { cn } from '@/lib/utils';
import {
    getOrganizeNavItems,
    isNavItemActive,
    isSettingsPage,
} from '@/providers/menu-item-provider';
import { edit as editAppearance } from '@/routes/appearance';
import { type NavItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Link, usePage } from '@inertiajs/react';

const LINK_CLASS =
    'block rounded-md px-2 py-1 text-xs text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-sidebar-accent-foreground';

const ACTIVE_CLASS = 'bg-sidebar-accent font-medium text-sidebar-foreground';

function OrganizeLink({
    item,
    active,
    nested = false,
}: {
    item: NavItem;
    active: boolean;
    nested?: boolean;
}) {
    const { trigger } = useWebHaptics();

    return (
        <Link
            href={item.href}
            prefetch
            onClick={() => trigger('selection')}
            aria-current={active ? 'page' : undefined}
            className={cn(LINK_CLASS, nested && 'pl-5', active && ACTIVE_CLASS)}
        >
            {__(item.title)}
        </Link>
    );
}

/**
 * The sidebar's second level, beside the account at its foot: small muted
 * text without icons, so it never competes with the main pages above. A
 * hub's own pages (Categorization's tabs) only show while one is open. Not on
 * the icon rail: there the user menu carries the same items.
 */
export function NavOrganize() {
    const url = usePage().url;
    const items = getOrganizeNavItems();
    const settings: NavItem = {
        type: 'nav-item',
        id: 'settings',
        title: 'Settings',
        href: editAppearance(),
    };

    return (
        <nav
            aria-label={__('Organize')}
            className="flex flex-col gap-2 px-2 group-data-[collapsible=icon]:hidden"
            data-testid="nav-organize"
        >
            <div className="flex flex-col">
                <div className="px-2 pb-1 text-[11px] tracking-wider text-muted-foreground uppercase">
                    {__('Organize')}
                </div>
                {items.map((item) => {
                    const inside = isNavItemActive(url, item);
                    const children = inside ? (item.children ?? []) : [];
                    const activeChild = children.find((child) =>
                        isNavItemActive(url, child),
                    );

                    return (
                        <div key={item.id} className="flex flex-col">
                            <OrganizeLink
                                item={item}
                                active={inside && !activeChild}
                            />
                            {children.map((child) => (
                                <OrganizeLink
                                    key={child.id}
                                    item={child}
                                    active={child === activeChild}
                                    nested
                                />
                            ))}
                        </div>
                    );
                })}
            </div>
            <div className="flex flex-col border-t border-sidebar-border pt-2">
                <OrganizeLink item={settings} active={isSettingsPage(url)} />
            </div>
        </nav>
    );
}
