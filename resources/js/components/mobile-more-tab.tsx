import { useUserMenuOverlays } from '@/components/user-menu/use-user-menu-overlays';
import { UserMenuSheet } from '@/components/user-menu/user-menu-sheet';
import { useConnectionsNeedingAction } from '@/hooks/use-connections-needing-action';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { Menu } from 'lucide-react';
import { useState } from 'react';

/** One tab of the phone's bottom bar, a page link or More. */
export function mobileTabClass(isActive: boolean): string {
    return cn([
        'flex flex-1 flex-col items-center justify-center gap-1 rounded-full px-1 py-2 transition-all duration-200',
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
 * what the four tabs leave out (Budgets, Connections, and Accounts when
 * Forecast took its place), the Organize pages, settings, profile and plan.
 * The avatar in the header opens the same sheet. A dot says a connection
 * inside needs the user.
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
    const actionRequired = useConnectionsNeedingAction() !== null;

    return (
        <>
            <div className="relative flex flex-1">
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
                    {actionRequired && (
                        <>
                            {' '}
                            <span className="sr-only">
                                {__('Action required')}
                            </span>
                        </>
                    )}
                </button>
                {/* Beside the button, not in it: an idle tab is half
                    transparent, and the dot must not fade with it. */}
                {actionRequired && (
                    <span
                        aria-hidden="true"
                        className="pointer-events-none absolute top-1.5 left-1/2 ml-1.5 size-2 rounded-full bg-warning"
                        data-test="mobile-nav-more-dot"
                    />
                )}
            </div>
            <UserMenuSheet {...handlers} open={open} onOpenChange={setOpen} />
            {overlays}
        </>
    );
}
