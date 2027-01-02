import { UserAvatar } from '@/components/user-info';
import { UserMenuSheet } from '@/components/user-menu/lazy-user-menu-sheet';
import { useUserMenuOverlays } from '@/components/user-menu/use-user-menu-overlays';
import { useConnectionsNeedingAction } from '@/hooks/use-connections-needing-action';
import { useWebHaptics } from '@/hooks/use-web-haptics';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { useState } from 'react';

const MOBILE_TAB_CLASS =
    'flex flex-1 flex-col items-center justify-center gap-1 rounded-full px-1 py-2 transition-all duration-200';
const ACTIVE_MOBILE_TAB_CLASS = 'bg-primary/5 dark:bg-primary/15';

/** A page link of the phone's bottom bar, which fades whole while idle. */
export function mobileTabClass(isActive: boolean): string {
    return cn(
        MOBILE_TAB_CLASS,
        isActive ? ACTIVE_MOBILE_TAB_CLASS : 'opacity-50 hover:opacity-75',
    );
}

export const MOBILE_TAB_LABEL_CLASS =
    'text-[11px] leading-none font-medium whitespace-nowrap text-primary';

/**
 * The bar's last tab, the user's avatar with a label: it opens the user
 * menu's sheet, which holds what the four tabs leave out (Budgets,
 * Connections, and Accounts when Forecast took its place), the Organize pages,
 * settings, profile and plan. It is the phone's only way into that menu. A dot
 * says a connection inside needs the user.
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
    const lit = active || open;
    const actionRequired = useConnectionsNeedingAction() !== null;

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
                className={cn(
                    'group',
                    MOBILE_TAB_CLASS,
                    lit && ACTIVE_MOBILE_TAB_CLASS,
                )}
                data-test="mobile-nav-more"
            >
                {/* 24px in the 20px the other tabs' icons take, so the bar
                    keeps its height. Hidden: it draws the name's initial as
                    text, which would join the button's name. */}
                <span aria-hidden="true" className="relative -my-0.5">
                    <UserAvatar name={handlers.user.name} size={24} />
                    {actionRequired && (
                        <span
                            className="absolute -top-0.5 -right-0.5 size-3 rounded-full border-2 border-sidebar bg-warning"
                            data-test="mobile-nav-more-dot"
                        />
                    )}
                </span>
                {/* Only the label fades while idle: a faded avatar would look
                    disabled, and take the dot with it. */}
                <span
                    className={cn(
                        MOBILE_TAB_LABEL_CLASS,
                        'transition-opacity duration-200',
                        !lit && 'opacity-50 group-hover:opacity-75',
                    )}
                >
                    {label}
                </span>
                {actionRequired && (
                    <>
                        {' '}
                        <span className="sr-only">{__('Action required')}</span>
                    </>
                )}
            </button>
            <UserMenuSheet {...handlers} open={open} onOpenChange={setOpen} />
            {overlays}
        </>
    );
}
