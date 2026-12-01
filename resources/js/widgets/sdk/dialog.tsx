import {
    Dialog as AppDialog,
    DialogContent as AppDialogContent,
    DialogDescription as AppDialogDescription,
    DialogHeader as AppDialogHeader,
    DialogTitle as AppDialogTitle,
} from '@/components/ui/dialog';
import {
    Drawer as AppDrawer,
    DrawerContent as AppDrawerContent,
    DrawerDescription as AppDrawerDescription,
    DrawerHeader as AppDrawerHeader,
    DrawerTitle as AppDrawerTitle,
} from '@/components/ui/drawer';
import { useIsMobile } from '@/hooks/use-mobile';
import { type ReactNode } from 'react';
import { useWidgetCallback } from './callbacks';
import { oneOf } from './props';
import { WidgetScope } from './widget-scope';

const DIALOG_SIZES = ['md', 'sm', 'lg'] as const;

/** `lg` leaves room for a chart; `md` is the app's usual dialog. */
const DIALOG_WIDTH: Record<(typeof DIALOG_SIZES)[number], string> = {
    sm: 'sm:max-w-sm',
    md: 'sm:max-w-lg',
    lg: 'sm:max-w-3xl',
};

/**
 * A detail view over the dashboard: a dialog on a computer, a bottom drawer
 * on a phone, like the app's own. Always controlled: the widget keeps `open`
 * in its state, opens it from a `<Button onClick>` and closes it in
 * `onOpenChange(open)`, which the X, Escape, the overlay and the drawer's
 * swipe call with `false`. Its children are part of the widget's own tree,
 * drawn in a portal inside a `.wm-widget` scope, so they share its state,
 * classes, data and error boundary. The widget picks a `size` and nothing
 * else of the container.
 */
export function Dialog({
    open,
    onOpenChange,
    title,
    description,
    size,
    className,
    children,
}: {
    open?: unknown;
    onOpenChange?: unknown;
    title?: unknown;
    description?: unknown;
    size?: unknown;
    className?: unknown;
    children?: ReactNode;
}) {
    const call = useWidgetCallback();
    const isMobile = useIsMobile();
    const isOpen = open === true;
    const changeOpen = (next: boolean) => call(onOpenChange, next);
    const heading = typeof title === 'string' ? title : '';
    const subheading = typeof description === 'string' ? description : null;
    // An explicit undefined tells Radix the missing description is on purpose.
    const describedBy =
        subheading === null ? { 'aria-describedby': undefined } : {};

    if (isMobile) {
        return (
            <AppDrawer open={isOpen} onOpenChange={changeOpen}>
                <AppDrawerContent data-slot="widget-dialog" {...describedBy}>
                    <AppDrawerHeader className="text-left group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                        <AppDrawerTitle>{heading}</AppDrawerTitle>
                        {subheading !== null && (
                            <AppDrawerDescription>
                                {subheading}
                            </AppDrawerDescription>
                        )}
                    </AppDrawerHeader>
                    <div className="overflow-y-auto px-4 pb-6">
                        <WidgetScope className={className}>
                            {children}
                        </WidgetScope>
                    </div>
                </AppDrawerContent>
            </AppDrawer>
        );
    }

    return (
        <AppDialog open={isOpen} onOpenChange={changeOpen}>
            <AppDialogContent
                data-slot="widget-dialog"
                className={DIALOG_WIDTH[oneOf(size, DIALOG_SIZES)]}
                {...describedBy}
            >
                <AppDialogHeader>
                    <AppDialogTitle>{heading}</AppDialogTitle>
                    {subheading !== null && (
                        <AppDialogDescription>
                            {subheading}
                        </AppDialogDescription>
                    )}
                </AppDialogHeader>
                <WidgetScope className={className}>{children}</WidgetScope>
            </AppDialogContent>
        </AppDialog>
    );
}
