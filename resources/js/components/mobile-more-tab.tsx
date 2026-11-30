import { useUserMenuOverlays } from '@/components/user-menu/use-user-menu-overlays';
import { UserMenuSheet } from '@/components/user-menu/user-menu-sheet';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { cn } from '@/lib/utils';
import { Menu } from 'lucide-react';
import { useState } from 'react';

/** One tab of the phone's bottom bar, a page link or More. */
export function mobileTabClass(isActive: boolean): string {
    return cn([
        'flex flex-1 flex-col items-center justify-center gap-1 rounded-full px-1.5 py-2 transition-all duration-200',
        {
            'bg-primary/5 dark:bg-primary/15': isActive,
            'opacity-50 hover:opacity-75': !isActive,
        },
    ]);
}

export const MOBILE_TAB_LABEL_CLASS =
    'text-[11px] leading-none font-medium whitespace-nowrap text-primary';

/**
 * The bar's last tab, labelled: it opens the user menu's sheet, which holds
 * what the four tabs leave out (Budgets, and Accounts when Forecast took its
 * place), the Organize pages, settings, profile and plan. The avatar in the
 * header opens the same sheet.
 */
export function MobileMoreTab({
    label,
    active,
}: {
    label: string;
    /** The page open is one the sheet leads to. */
    active: boolean;
}) {
    const [open, setOpen] = useState(false);
    const { handlers, overlays } = useUserMenuOverlays();
    const { trigger } = useWebHaptics();

    return (
        <>
            <button
                type="button"
                aria-haspopup="dialog"
                aria-expanded={open}
                onClick={() => {
                    trigger('selection');
                    setOpen(true);
                }}
                className={mobileTabClass(active || open)}
                data-test="mobile-nav-more"
            >
                <Menu className="size-5 text-primary" />
                <span className={MOBILE_TAB_LABEL_CLASS}>{label}</span>
            </button>
            <UserMenuSheet {...handlers} open={open} onOpenChange={setOpen} />
            {overlays}
        </>
    );
}
