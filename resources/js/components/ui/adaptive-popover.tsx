import { Button } from '@/components/ui/button';
import {
    Drawer,
    DrawerClose,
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
import { useBackCloses } from '@/hooks/use-back-closes';
import { useIsMobile } from '@/hooks/use-mobile';
import { ShortcutLayerContext } from '@/hooks/use-shortcut';
import { ROOT_LAYER } from '@/lib/shortcut-registry';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { X } from 'lucide-react';
import {
    type ComponentProps,
    type HTMLAttributes,
    type ReactNode,
    type RefObject,
    type TouchEvent,
    useContext,
    useEffect,
    useRef,
    useSyncExternalStore,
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
 * How far a picker drawer starts below the status bar. The status bar is the
 * safe area's top inset in a home-screen app (`viewport-fit=cover`) and none in
 * a browser tab, whose page already starts under it: on a 47pt status bar the
 * drawer's top is the design's 63pt either way.
 */
const PICKER_DRAWER_GAP_PX = 16;

/**
 * A picker drawer is one surface, near full screen: the drawer's own
 * background behind the search and the list alike (no `bg-popover` box on top
 * of it), a rounder top and a slimmer handle. Its top and bottom come from
 * {@link useVisualViewportFrame}, so `max-h` and `mt` are lifted.
 */
const PICKER_DRAWER_CONTENT_CLASS = cn(
    'data-[vaul-drawer-direction=bottom]:mt-0 data-[vaul-drawer-direction=bottom]:max-h-none data-[vaul-drawer-direction=bottom]:rounded-t-[28px]',
    '[&_[data-slot=drawer-handle]]:mt-2 [&_[data-slot=drawer-handle]]:h-[5px] [&_[data-slot=drawer-handle]]:w-10',
);

/**
 * The `Command` inside a picker drawer: it fills the drawer and only its list
 * scrolls, with rows tall enough for a thumb. The search is a filled 44px
 * field with 16px text (iOS zooms into anything smaller). The list contains
 * its own overscroll, which `keepTouchMoveFromScrollLock` counts on to keep
 * the page behind still, and leaves room at its end for the fade.
 */
const PICKER_DRAWER_BODY_CLASS = cn(
    '[&_[cmdk-root]]:min-h-0 [&_[cmdk-root]]:flex-1 [&_[cmdk-root]]:rounded-none [&_[cmdk-root]]:bg-transparent',
    '[&_[data-slot=command-input-wrapper]]:mx-4 [&_[data-slot=command-input-wrapper]]:my-1.5 [&_[data-slot=command-input-wrapper]]:h-11 [&_[data-slot=command-input-wrapper]]:shrink-0 [&_[data-slot=command-input-wrapper]]:gap-2.5 [&_[data-slot=command-input-wrapper]]:rounded-xl [&_[data-slot=command-input-wrapper]]:border-0 [&_[data-slot=command-input-wrapper]]:bg-muted [&_[data-slot=command-input-wrapper]]:px-3.5 [&_[data-slot=command-input-wrapper]]:text-muted-foreground',
    '[&_[data-slot=command-input-wrapper]>svg]:size-5 [&_[data-slot=command-input-wrapper]>svg]:opacity-100',
    '[&_[cmdk-input]]:h-full [&_[cmdk-input]]:py-0 [&_[cmdk-input]]:text-base [&_[cmdk-input]]:text-foreground [&_[cmdk-input]]:placeholder:text-muted-foreground',
    '[&_[cmdk-list]]:max-h-none [&_[cmdk-list]]:flex-1 [&_[cmdk-list]]:overscroll-contain [&_[cmdk-list]]:px-2 [&_[cmdk-list]]:pt-0.5 [&_[cmdk-list]]:pb-[calc(3.5rem+env(safe-area-inset-bottom))] [&_[cmdk-list]]:[scrollbar-width:none]',
    '[&_[cmdk-item]]:min-h-11',
);

/**
 * How a drawer opened by {@link PopoverOrDrawer} is laid out: `panel` is a
 * plain sheet that grows with its content (the bell, the streak); `picker` is
 * the near-full-screen search-and-list shell of the phone's pickers.
 */
export type DrawerLayout = 'panel' | 'picker';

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

interface PopoverOrDrawerCommonProps {
    open: boolean;
    onOpenChange: (open: boolean) => void;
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
    /** How the drawer is laid out; the popover is the same either way. */
    drawerLayout?: DrawerLayout;
    triggerProps?: HTMLAttributes<HTMLElement>;
    contentProps?: Omit<ComponentProps<typeof PopoverContent>, 'children'>;
    /**
     * The field the drawer focuses as it opens, keyboard included on a phone.
     * The popover needs none: it already focuses its first field.
     */
    initialFocus?: RefObject<HTMLElement | null>;
}

/**
 * What opens it. A drawer may go without one when the caller opens it through
 * `open`, from a menu item that unmounts with its menu; a popover needs it, to
 * anchor to.
 */
type PopoverOrDrawerProps = PopoverOrDrawerCommonProps &
    (
        | { asDrawer: boolean; trigger: NonNullable<ReactNode> }
        | { asDrawer: true; trigger?: undefined }
    );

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
    drawerLayout = 'panel',
    triggerProps,
    contentProps,
    initialFocus,
}: PopoverOrDrawerProps) {
    const keyboardHandoff = useKeyboardHandoff(initialFocus);

    // Inside a dialog, back closes the popover before the dialog under it. A
    // drawer already does, and on the page itself back still leaves the page.
    const isInsideModal = useContext(ShortcutLayerContext) !== ROOT_LAYER;
    useBackCloses(open && !asDrawer && isInsideModal, () =>
        onOpenChange(false),
    );

    if (asDrawer && drawerLayout === 'picker') {
        return (
            <PickerDrawer
                open={open}
                onOpenChange={onOpenChange}
                trigger={trigger}
                title={title}
                description={description}
                keyboardHandoff={keyboardHandoff}
            >
                {children}
            </PickerDrawer>
        );
    }

    if (asDrawer) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                {trigger && (
                    <DrawerTrigger
                        asChild
                        onClick={keyboardHandoff.onTriggerClick}
                    >
                        {trigger}
                    </DrawerTrigger>
                )}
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
                        className="overflow-y-auto overscroll-contain pb-3"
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
 * The phone's picker drawer: a left-aligned header with a close button, then
 * the picker (a search field over a list) filling the rest of the drawer as
 * one surface, its list fading out at the bottom.
 */
function PickerDrawer({
    open,
    onOpenChange,
    trigger,
    title,
    description,
    keyboardHandoff,
    children,
}: {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    trigger?: ReactNode;
    title: string;
    description?: string;
    keyboardHandoff: KeyboardHandoff;
    children: ReactNode;
}) {
    const frame = useVisualViewportFrame();

    return (
        // vaul's own keyboard handling (`repositionInputs`) resizes the drawer
        // from its measured height and moves its bottom; the frame below does
        // both from the visual viewport instead, so the top stays put.
        <Drawer
            open={open}
            onOpenChange={onOpenChange}
            repositionInputs={false}
        >
            {trigger && (
                <DrawerTrigger asChild onClick={keyboardHandoff.onTriggerClick}>
                    {trigger}
                </DrawerTrigger>
            )}
            <DrawerContent
                className={cn(ABOVE_TOASTS, PICKER_DRAWER_CONTENT_CLASS)}
                style={frame}
                onOpenAutoFocus={keyboardHandoff.onOpenAutoFocus}
                data-testid="picker-drawer"
            >
                <DrawerHeader className="flex-row items-center gap-3 pt-1 pr-2 pb-0 pl-5 text-left group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <DrawerTitle className="truncate text-lg tracking-tight">
                            {title}
                        </DrawerTitle>
                        {description && (
                            <DrawerDescription className="truncate text-[13px]">
                                {description}
                            </DrawerDescription>
                        )}
                    </div>
                    <DrawerClose asChild>
                        <Button
                            type="button"
                            variant="ghost"
                            size="icon"
                            aria-label={__('Close')}
                            className="size-11 shrink-0 rounded-full text-muted-foreground hover:bg-transparent dark:hover:bg-transparent"
                        >
                            <X className="size-5" />
                        </Button>
                    </DrawerClose>
                </DrawerHeader>
                <div
                    onTouchMove={keepTouchMoveFromScrollLock}
                    className={cn(
                        'relative flex min-h-0 flex-1 flex-col overscroll-contain',
                        PICKER_DRAWER_BODY_CLASS,
                    )}
                >
                    {children}
                    <div
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-x-0 bottom-0 h-14 bg-linear-to-b from-transparent to-background to-70%"
                    />
                </div>
            </DrawerContent>
        </Drawer>
    );
}

/** The parts of the visual viewport a picker drawer is framed by. */
function subscribeToVisualViewport(onChange: () => void): () => void {
    const viewport = window.visualViewport;
    viewport?.addEventListener('resize', onChange);
    viewport?.addEventListener('scroll', onChange);

    return () => {
        viewport?.removeEventListener('resize', onChange);
        viewport?.removeEventListener('scroll', onChange);
    };
}

/** Where the visible screen starts, in the page's fixed coordinates. */
function visibleTop(): number {
    return window.visualViewport?.offsetTop ?? 0;
}

/**
 * How much of the bottom of the page the visible screen leaves out: the
 * on-screen keyboard's height while it is up, 0 otherwise.
 */
function keyboardInset(): number {
    const viewport = window.visualViewport;
    if (!viewport) {
        return 0;
    }

    return Math.max(
        0,
        Math.round(window.innerHeight - viewport.height - viewport.offsetTop),
    );
}

const atRest = () => 0;

/**
 * Pins a fixed drawer between a set distance below the status bar, at the top
 * of what is visible, and the top of the keyboard, or the bottom of the screen
 * without one.
 *
 * A phone's keyboard shrinks the visual viewport but not the layout one a
 * `position: fixed` element is laid out in (iOS, and Android Chrome since
 * 108), so `bottom: 0` would sit under the keyboard. The visual viewport
 * reports both its height and how far the browser panned it to show the
 * focused field; the drawer's top and bottom follow them, and so the drawer
 * keeps its top whether the keyboard is up or not.
 */
function useVisualViewportFrame(): { top: string; bottom: number } {
    const top = useSyncExternalStore(
        subscribeToVisualViewport,
        visibleTop,
        atRest,
    );
    const bottom = useSyncExternalStore(
        subscribeToVisualViewport,
        keyboardInset,
        atRest,
    );

    return {
        top: `calc(${top}px + env(safe-area-inset-top) + ${PICKER_DRAWER_GAP_PX}px)`,
        bottom,
    };
}

type KeyboardHandoff = ReturnType<typeof useKeyboardHandoff>;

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
    trigger: NonNullable<ReactNode>;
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
