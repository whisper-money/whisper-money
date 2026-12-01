import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerHeader,
    DrawerTitle,
    DrawerTrigger,
} from '@/components/ui/drawer';
import {
    Popover,
    PopoverContent,
    PopoverTrigger,
} from '@/components/ui/popover';
import { useIsMobile } from '@/hooks/use-mobile';
import { cn } from '@/lib/utils';
import {
    type ComponentProps,
    type HTMLAttributes,
    type ReactNode,
    type RefObject,
    type TouchEvent,
    useEffect,
    useRef,
} from 'react';

export type PopoverSide = ComponentProps<typeof PopoverContent>['side'];
export type PopoverAlign = ComponentProps<typeof PopoverContent>['align'];

/**
 * Above the toaster, which sonner pins at 999999999.
 *
 * A panel is opened on purpose and closes on its own; a toast is ambient, and
 * the categorize prompt in particular never leaves until it is answered. Left at
 * the `z-50` these primitives ship with, that prompt paints straight over the
 * streak panel and the bell — the reader opens a panel and reads a toast.
 *
 * On the phone this also puts the drawer over the toast rather than under it,
 * which is the whole point: the drawer owns the bottom of the screen, and that
 * is exactly where the toast sits.
 */
const ABOVE_TOASTS = 'z-[1000000000]';

/**
 * A `Command` picker in a drawer: a taller list than the popover's 300px, and
 * rows tall enough for a thumb. Its list contains its own overscroll, which
 * `keepTouchMoveFromScrollLock` counts on to keep the page behind still.
 */
export const DRAWER_COMMAND_CLASS =
    '[&_[cmdk-list]]:max-h-[55vh] [&_[cmdk-list]]:overscroll-contain [&_[cmdk-item]]:min-h-11 [&_[cmdk-input]]:text-base';

/**
 * Keeps a `touchmove` inside the drawer's body from reaching the scroll lock of
 * the modal drawer, so a tap whose finger slides a few pixels still selects.
 *
 * The drawer is a modal Radix Dialog, which locks the page with
 * react-remove-scroll: a `touchmove` listener on `document` that cancels the
 * move when what is under the finger can't scroll that way — the list at its
 * top and the finger moving down, which is what a sloppy tap does. Per the
 * Touch Events spec a cancelled first `touchmove` lets the browser drop the
 * click, and iOS does: the row highlights but cmdk's `onSelect` never runs.
 *
 * Stopped here, the event never bubbles past the portal to `document`. The
 * page behind still can't scroll: the body and the list it scrolls are
 * `overscroll-behavior: contain`. Only `touchmove` stops; vaul drags on pointer
 * events, so the handle and header still swipe the drawer shut.
 */
function keepTouchMoveFromScrollLock(event: TouchEvent<HTMLElement>) {
    event.stopPropagation();
}

/** A picker opened as a bottom drawer, with the header it shows there. */
export interface PickerDrawer {
    title: string;
    description?: string;
}

/**
 * The panel itself, with the caller deciding which one: a popover, or a bottom
 * drawer. `AdaptivePopover` decides by the viewport; a picker that only some
 * callers want as a drawer (the phone's bulk-actions bar) passes it explicitly.
 */
export function PopoverOrDrawer({
    asDrawer,
    open,
    onOpenChange,
    trigger,
    title,
    description,
    children,
    side = 'bottom',
    align = 'end',
    modal = false,
    className,
    drawerClassName,
    triggerProps,
    contentProps,
    initialFocus,
}: {
    asDrawer: boolean;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    trigger: ReactNode;
    /** The drawer's name, read out to a screen reader. */
    title: string;
    /** Shows the drawer's header, title included, with this line under it. */
    description?: string;
    children: ReactNode;
    side?: PopoverSide;
    align?: PopoverAlign;
    modal?: boolean;
    /** Classes of the popover. */
    className?: string;
    /** Classes of the drawer's body. */
    drawerClassName?: string;
    triggerProps?: HTMLAttributes<HTMLElement>;
    contentProps?: Omit<ComponentProps<typeof PopoverContent>, 'children'>;
    /**
     * The field the drawer focuses as it opens, keyboard included on a phone.
     * The popover needs none: it already focuses its first field.
     */
    initialFocus?: RefObject<HTMLElement | null>;
}) {
    const keyboardHandoff = useKeyboardHandoff(initialFocus);

    if (asDrawer) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerTrigger asChild onClick={keyboardHandoff.onTriggerClick}>
                    {trigger}
                </DrawerTrigger>
                <DrawerContent
                    className={ABOVE_TOASTS}
                    onOpenAutoFocus={keyboardHandoff.onOpenAutoFocus}
                >
                    <DrawerHeader
                        className={description ? 'text-left' : 'sr-only'}
                    >
                        <DrawerTitle>{title}</DrawerTitle>
                        {description && (
                            <DrawerDescription>{description}</DrawerDescription>
                        )}
                    </DrawerHeader>
                    <div
                        onTouchMove={keepTouchMoveFromScrollLock}
                        className={cn(
                            'overflow-y-auto overscroll-contain pb-3',
                            drawerClassName,
                        )}
                    >
                        {children}
                    </div>
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Popover modal={modal} open={open} onOpenChange={onOpenChange}>
            <PopoverTrigger asChild {...triggerProps}>
                {trigger}
            </PopoverTrigger>
            <PopoverContent
                side={side}
                align={align}
                {...contentProps}
                className={cn('overflow-hidden p-0', ABOVE_TOASTS, className)}
            >
                {children}
            </PopoverContent>
        </Popover>
    );
}

/**
 * Focuses `target` when the drawer opens, so the phone's keyboard comes up.
 *
 * iOS Safari only raises the keyboard for a focus() made inside the tap
 * itself, and the drawer's field does not exist yet at that moment. So the tap
 * focuses an invisible stand-in input, which raises the keyboard, and the
 * drawer hands focus over to its field the moment it mounts: moving focus
 * from one field to another keeps the keyboard up. The stand-in leaves the
 * page as soon as it loses focus, whether to the drawer or anywhere else.
 */
function useKeyboardHandoff(target?: RefObject<HTMLElement | null>) {
    const standInRef = useRef<HTMLInputElement | null>(null);

    useEffect(() => () => standInRef.current?.remove(), []);

    if (!target) {
        return { onTriggerClick: undefined, onOpenAutoFocus: undefined };
    }

    return {
        onTriggerClick: () => {
            standInRef.current?.remove();
            standInRef.current = focusKeyboardStandIn();
        },
        onOpenAutoFocus: (event: Event) => {
            if (!target.current) {
                standInRef.current?.remove();

                return;
            }
            event.preventDefault();
            target.current.focus({ preventScroll: true });
        },
    };
}

/** How long the stand-in waits for a drawer that may never open. */
const STAND_IN_TIMEOUT_MS = 1000;

/**
 * Focuses an invisible input on screen, raising the keyboard. It removes
 * itself once it loses focus, or after a second if nothing claimed it.
 */
function focusKeyboardStandIn(): HTMLInputElement {
    const input = document.createElement('input');
    input.dataset.keyboardStandIn = '';
    input.setAttribute('aria-hidden', 'true');
    input.tabIndex = -1;
    // 16px so iOS doesn't zoom in on it; on screen, or iOS ignores it.
    input.style.cssText =
        'position:fixed;top:0;left:0;width:1px;height:1px;opacity:0;font-size:16px;pointer-events:none;';
    input.addEventListener('blur', () => input.remove(), { once: true });
    setTimeout(() => input.remove(), STAND_IN_TIMEOUT_MS);
    document.body.appendChild(input);
    input.focus({ preventScroll: true });

    return input;
}

/**
 * A panel hung off a button in the chrome: a popover on desktop, a bottom
 * drawer on the phone, where a popover would fight the thumb.
 *
 * The bell and the streak pill both do exactly this, so the switch lives here
 * rather than twice — one place to fix when the phone breakpoint moves, and one
 * clone fewer for the duplication check to fail the build over.
 */
export function AdaptivePopover({
    open,
    onOpenChange,
    trigger,
    title,
    children,
    side = 'bottom',
    align = 'end',
    className,
    openOnHover = false,
}: {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    trigger: ReactNode;
    /** Read out to a screen reader as the drawer's name. */
    title: string;
    children: ReactNode;
    side?: PopoverSide;
    align?: PopoverAlign;
    className?: string;
    /**
     * Open the popover on hover as well as on click. Desktop only: there is no
     * hover on a phone, and the drawer stays a deliberate tap either way.
     */
    openOnHover?: boolean;
}) {
    const isMobile = useIsMobile();
    const hover = useHoverToOpen(openOnHover && !isMobile, onOpenChange);

    return (
        <PopoverOrDrawer
            asDrawer={isMobile}
            open={open}
            onOpenChange={onOpenChange}
            trigger={trigger}
            title={title}
            side={side}
            align={align}
            className={cn('w-[360px]', className)}
            triggerProps={hover}
            contentProps={{
                ...hover,
                // Hovering is not asking to be moved: pulling focus into the
                // panel the moment the pointer grazes the trigger steals the
                // keyboard from whatever the reader was doing.
                onOpenAutoFocus: openOnHover
                    ? (event) => event.preventDefault()
                    : undefined,
            }}
        >
            {children}
        </PopoverOrDrawer>
    );
}

/**
 * Open on pointer enter, close on pointer leave — with a beat before closing,
 * so the pointer can cross the gap between the trigger and the panel without
 * the panel disappearing out from under it.
 */
function useHoverToOpen(enabled: boolean, onOpenChange: (open: boolean) => void) {
    const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

    useEffect(() => () => clearTimeout(timer.current), []);

    if (!enabled) {
        return {};
    }

    return {
        onMouseEnter: () => {
            clearTimeout(timer.current);
            onOpenChange(true);
        },
        onMouseLeave: () => {
            timer.current = setTimeout(() => onOpenChange(false), 120);
        },
    };
}
