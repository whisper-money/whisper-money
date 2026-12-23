import {
    SidebarGroup,
    SidebarGroupLabel,
    SidebarMenu,
    SidebarMenuBadge,
    SidebarMenuButton,
    SidebarMenuItem,
} from '@/components/ui/sidebar';
import { useConnectionsNeedingAction } from '@/hooks/use-connections-needing-action';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { resolveUrl } from '@/lib/utils';
import { type NavItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Link, usePage } from '@inertiajs/react';

export function NavMain({ items = [] }: { items: NavItem[] }) {
    const page = usePage();
    const { trigger } = useWebHaptics();
    const connectionsNeedingAction = useConnectionsNeedingAction();
    return (
        <SidebarGroup className="px-2 py-0">
            <SidebarGroupLabel>{__('Platform')}</SidebarGroupLabel>
            <SidebarMenu>
                {items.map((item) => {
                    const actionRequired =
                        item.id === 'connections'
                            ? connectionsNeedingAction
                            : null;

                    return (
                        <SidebarMenuItem key={item.title}>
                            <SidebarMenuButton
                                asChild
                                isActive={page.url.startsWith(
                                    resolveUrl(item.href),
                                )}
                                tooltip={{
                                    children: actionRequired
                                        ? `${__(item.title)} · ${actionRequired.label}`
                                        : __(item.title),
                                }}
                            >
                                <Link
                                    href={item.href}
                                    prefetch
                                    onClick={() => trigger('selection')}
                                >
                                    {item.icon && <item.icon />}
                                    <span>
                                        {__(item.title)}
                                        {actionRequired && (
                                            <>
                                                {' '}
                                                <span className="sr-only">
                                                    {actionRequired.label}
                                                </span>
                                            </>
                                        )}
                                    </span>
                                </Link>
                            </SidebarMenuButton>
                            {actionRequired && (
                                // On the icon rail it shrinks onto the icon's
                                // corner instead of hiding with the title.
                                <SidebarMenuBadge
                                    aria-hidden="true"
                                    className="rounded-full bg-warning text-warning-foreground group-data-[collapsible=icon]:-top-1! group-data-[collapsible=icon]:-right-1 group-data-[collapsible=icon]:flex group-data-[collapsible=icon]:h-4 group-data-[collapsible=icon]:min-w-4 group-data-[collapsible=icon]:text-[10px] peer-hover/menu-button:text-warning-foreground peer-data-[active=true]/menu-button:text-warning-foreground"
                                    data-test="connections-action-required"
                                >
                                    {actionRequired.count}
                                </SidebarMenuBadge>
                            )}
                        </SidebarMenuItem>
                    );
                })}
            </SidebarMenu>
        </SidebarGroup>
    );
}
