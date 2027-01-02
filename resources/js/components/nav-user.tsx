import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
    SidebarMenu,
    SidebarMenuButton,
    SidebarMenuItem,
    useSidebar,
} from '@/components/ui/sidebar';
import { UserInfo } from '@/components/user-info';
import { UserMenuSheet } from '@/components/user-menu/lazy-user-menu-sheet';
import { useUserMenuOverlays } from '@/components/user-menu/use-user-menu-overlays';
import { UserMenuDropdownContent } from '@/components/user-menu/user-menu-dropdown-content';
import { useIsMobile } from '@/hooks/use-mobile';
import { ChevronsUpDown } from 'lucide-react';
import { useState } from 'react';

export function NavUser({ className }: { className?: string }) {
    const { state } = useSidebar();
    const isMobile = useIsMobile();
    const { handlers: menuHandlers, overlays } = useUserMenuOverlays();
    const [sheetOpen, setSheetOpen] = useState(false);
    // On the phone the menu is a bottom sheet, not a dropdown.
    const sheetTriggerProps = isMobile
        ? {
              onClick: () => setSheetOpen(true),
              'aria-haspopup': 'dialog' as const,
              'aria-expanded': sheetOpen,
          }
        : {};

    const trigger = (
        <SidebarMenuButton
            size="lg"
            className="group p-0 text-sidebar-accent-foreground sm:p-2 sm:data-[state=open]:bg-sidebar-accent"
            data-test="sidebar-menu-button"
            {...sheetTriggerProps}
        >
            <UserInfo user={menuHandlers.user} hideNameOnMobile />
            <ChevronsUpDown className="ml-auto hidden size-4 sm:block" />
        </SidebarMenuButton>
    );

    return (
        <SidebarMenu className={className}>
            <SidebarMenuItem>
                {isMobile ? (
                    <>
                        {trigger}
                        <UserMenuSheet
                            {...menuHandlers}
                            open={sheetOpen}
                            onOpenChange={setSheetOpen}
                        />
                    </>
                ) : (
                    <DropdownMenu>
                        <DropdownMenuTrigger asChild>
                            {trigger}
                        </DropdownMenuTrigger>
                        <DropdownMenuContent
                            className="w-(--radix-dropdown-menu-trigger-width) min-w-68 rounded-lg"
                            align="end"
                            side={state === 'collapsed' ? 'left' : 'bottom'}
                        >
                            <UserMenuDropdownContent {...menuHandlers} />
                        </DropdownMenuContent>
                    </DropdownMenu>
                )}
                {overlays}
            </SidebarMenuItem>
        </SidebarMenu>
    );
}
