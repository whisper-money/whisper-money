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
import { type ComponentType, type ReactNode, useState } from 'react';
import { useWidgetCallback } from './callbacks';
import { oneOf } from './props';
import { useOpenWidgetGesture } from './user-gesture';
import { PortalBoundary, WidgetScope } from './widget-scope';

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
    const isOpen = useDismissible(open === true);
    const changeOpen = (next: boolean) => {
        isOpen.changed(next);
        call(onOpenChange, next);
    };
    const heading = typeof title === 'string' ? title : '';
    const subheading = typeof description === 'string' ? description : null;
    // An explicit undefined tells Radix the missing description is on purpose.
    const describedBy =
        subheading === null ? { 'aria-describedby': undefined } : {};
    // Escape and a click outside close it without a click on the widget:
    // they open the gesture its onOpenChange(false) then runs in.
    const openGesture = useOpenWidgetGesture();
    const closedByUser = {
        onEscapeKeyDown: openGesture,
        onPointerDownOutside: openGesture,
    };
    const body = <WidgetScope className={className}>{children}</WidgetScope>;

    if (isMobile) {
        return (
            <PortalBoundary>
                <AppDrawer open={isOpen.shown} onOpenChange={changeOpen}>
                    <AppDrawerContent
                        data-slot="widget-dialog"
                        {...describedBy}
                        {...closedByUser}
                    >
                        <AppDrawerHeader className="text-left group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                            <Heading
                                Title={AppDrawerTitle}
                                Description={AppDrawerDescription}
                                heading={heading}
                                subheading={subheading}
                            />
                        </AppDrawerHeader>
                        <div className="overflow-y-auto px-4 pb-6">{body}</div>
                    </AppDrawerContent>
                </AppDrawer>
            </PortalBoundary>
        );
    }

    return (
        <PortalBoundary>
            <AppDialog open={isOpen.shown} onOpenChange={changeOpen}>
                <AppDialogContent
                    data-slot="widget-dialog"
                    className={DIALOG_WIDTH[oneOf(size, DIALOG_SIZES)]}
                    {...describedBy}
                    {...closedByUser}
                >
                    <AppDialogHeader>
                        <Heading
                            Title={AppDialogTitle}
                            Description={AppDialogDescription}
                            heading={heading}
                            subheading={subheading}
                        />
                    </AppDialogHeader>
                    {body}
                </AppDialogContent>
            </AppDialog>
        </PortalBoundary>
    );
}

type TextPart = ComponentType<{ children?: ReactNode }>;

function Heading({
    Title,
    Description,
    heading,
    subheading,
}: {
    Title: TextPart;
    Description: TextPart;
    heading: string;
    subheading: string | null;
}) {
    return (
        <>
            <Title>{heading}</Title>
            {subheading !== null && <Description>{subheading}</Description>}
        </>
    );
}

/**
 * `open` as the widget says, except that the user can always close it: a
 * widget that forgot `onOpenChange` must not trap the page under a modal. It
 * stays closed until the widget opens it again.
 */
function useDismissible(open: boolean): {
    shown: boolean;
    changed: (next: boolean) => void;
} {
    const [dismissed, setDismissed] = useState(false);
    const [lastOpen, setLastOpen] = useState(open);

    if (lastOpen !== open) {
        setLastOpen(open);
        setDismissed(false);
    }

    return {
        shown: open && !dismissed,
        changed: (next) => setDismissed(!next),
    };
}
