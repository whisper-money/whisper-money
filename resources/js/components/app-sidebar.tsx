import {
    MOBILE_TAB_LABEL_CLASS,
    MobileMoreTab,
    mobileTabClass,
} from '@/components/mobile-more-tab';
import { NavFooter } from '@/components/nav-footer';
import { NavMain } from '@/components/nav-main';
import { NavOrganize } from '@/components/nav-organize';
import { NavUser } from '@/components/nav-user';
import { NotificationBell } from '@/components/notifications/notification-bell';
import {
    Sidebar,
    SidebarContent,
    SidebarFooter,
    SidebarHeader,
    SidebarMenu,
    SidebarMenuButton,
    SidebarMenuItem,
    useSidebar,
} from '@/components/ui/sidebar';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { resolveUrl } from '@/lib/utils';
import {
    footerNavItems,
    getMainNavItems,
    getMobileLabel,
    getMobileNavItems,
    getMoreNavItems,
    getOrganizeNavItems,
    isNavItemActive,
    isSettingsPage,
} from '@/providers/menu-item-provider';
import { dashboard } from '@/routes';
import { SharedData } from '@/types';
import { Link, usePage } from '@inertiajs/react';
import { LucideIcon } from 'lucide-react';
import { useMemo } from 'react';
import AppLogo from './app-logo';

export function AppSidebar() {
    const page = usePage<SharedData>();
    // The UI language, not the `locale` prop: that one is the format region,
    // and a reader may want the app in English with Mexican numbers.
    const language = page.props.auth.user?.locale ?? page.props.locale;
    const mainNavItems = useMemo(
        () => getMainNavItems(page.props.features, language),
        [page.props.features, language],
    );
    const mobileNavItems = getMobileNavItems(mainNavItems);
    // More is lit while the page open is one only the sheet leads to.
    const inMore =
        [...getMoreNavItems(mainNavItems), ...getOrganizeNavItems()].some(
            (item) => isNavItemActive(page.url, item),
        ) || isSettingsPage(page.url);
    const { trigger } = useWebHaptics();
    const collapsed = useSidebar().state === 'collapsed';

    return (
        <>
            {/* The selection bar takes the nav's place while rows are being picked. */}
            <div
                className="fixed right-4 bottom-6 left-4 z-50 flex items-center justify-evenly gap-1 rounded-full border border-border/75 bg-sidebar/50 px-2 py-2 shadow-lg shadow-black/20 backdrop-blur group-has-[[data-test=mobile-bulk-actions-bar]]/sidebar-wrapper:hidden md:hidden"
                data-test="mobile-nav"
            >
                {/* Labels are the sidebar's own words, so the padding stays
                    tight: at 390px the longest set (Flujo de Caja …
                    Movimientos) needs every pixel the old px-3 spent on
                    padding. */}
                {mobileNavItems.map((item) => {
                    const isActive = page.url.startsWith(resolveUrl(item.href));
                    const label = item.mobileTitle ?? item.title;
                    const Icon = item.icon as LucideIcon | null;
                    return (
                        <Link
                            key={item.title}
                            href={item.href}
                            onClick={() => trigger('selection')}
                            className={mobileTabClass(isActive)}
                        >
                            {Icon && <Icon className="size-5 text-primary" />}
                            <span className={MOBILE_TAB_LABEL_CLASS}>
                                {label}
                            </span>
                        </Link>
                    );
                })}
                <MobileMoreTab
                    label={getMobileLabel('more', language)}
                    active={inMore}
                />
            </div>

            <Sidebar collapsible="icon" variant="inset">
                <SidebarHeader>
                    <SidebarMenu>
                        <SidebarMenuItem>
                            <SidebarMenuButton size="lg" asChild>
                                <Link href={dashboard()} prefetch>
                                    <AppLogo />
                                </Link>
                            </SidebarMenuButton>
                        </SidebarMenuItem>
                    </SidebarMenu>
                </SidebarHeader>

                <SidebarContent>
                    <NavMain items={mainNavItems} />
                </SidebarContent>

                <SidebarFooter>
                    <NavOrganize />
                    {footerNavItems.length > 0 && (
                        <NavFooter items={footerNavItems} className="mt-auto" />
                    )}
                    {/* The bell sits beside the account; on the icon rail it
                        stacks above the avatar and its panel opens sideways. */}
                    <div className="flex items-center gap-1 group-data-[collapsible=icon]:flex-col-reverse group-data-[collapsible=icon]:gap-2">
                        <NavUser className="min-w-0 flex-1" />
                        <NotificationBell
                            side={collapsed ? 'right' : 'top'}
                            align={collapsed ? 'end' : 'start'}
                        />
                    </div>
                </SidebarFooter>
            </Sidebar>
        </>
    );
}
