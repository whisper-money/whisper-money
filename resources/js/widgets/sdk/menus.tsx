import { Button as AppButton } from '@/components/ui/button';
import {
    DropdownMenu as AppDropdownMenu,
    DropdownMenuContent as AppDropdownMenuContent,
    DropdownMenuItem as AppDropdownMenuItem,
    DropdownMenuLabel as AppDropdownMenuLabel,
    DropdownMenuSeparator as AppDropdownMenuSeparator,
    DropdownMenuTrigger as AppDropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
    Popover as AppPopover,
    PopoverContent as AppPopoverContent,
    PopoverTrigger as AppPopoverTrigger,
} from '@/components/ui/popover';
import { type ComponentType, type ReactNode } from 'react';
import { useWidgetCallback } from './callbacks';
import { BUTTON_SIZES, BUTTON_VARIANTS } from './primitives';
import { classNameOf, oneOf } from './props';
import { PortalBoundary, WidgetScope } from './widget-scope';

/**
 * Menus and popovers for widgets. The trigger is a button the SDK draws (the
 * widget picks its variant and size, like `<Button>`), so no widget element
 * is ever handed to Radix as a child to clone. The content goes through a
 * portal into a `.wm-widget` scope (see WidgetScope); a click on it still
 * opens a widget gesture, because React bubbles it through the widget's tree.
 */

interface RootProps {
    open?: unknown;
    onOpenChange?: unknown;
    children?: ReactNode;
}

type Root = ComponentType<{
    open?: boolean;
    onOpenChange?: (open: boolean) => void;
    children?: ReactNode;
}>;

/** Uncontrolled unless the widget passes `open`; then `onOpenChange(open)`. */
function overlayRoot(Component: Root, displayName: string) {
    const OverlayRoot = ({ open, onOpenChange, children }: RootProps) => {
        const call = useWidgetCallback();

        return (
            <Component
                open={typeof open === 'boolean' ? open : undefined}
                onOpenChange={(next) => call(onOpenChange, next)}
            >
                {children}
            </Component>
        );
    };

    OverlayRoot.displayName = displayName;

    return OverlayRoot;
}

interface TriggerProps {
    variant?: unknown;
    size?: unknown;
    disabled?: unknown;
    className?: unknown;
    'aria-label'?: unknown;
    children?: ReactNode;
}

type Trigger = ComponentType<{ asChild?: boolean; children?: ReactNode }>;

/** A `<Button>` that opens the menu or popover around it. */
function overlayTrigger(Component: Trigger, displayName: string) {
    const OverlayTrigger = ({
        variant,
        size,
        disabled,
        className,
        'aria-label': ariaLabel,
        children,
    }: TriggerProps) => (
        <Component asChild>
            <AppButton
                type="button"
                variant={oneOf(variant, TRIGGER_VARIANTS)}
                size={oneOf(size, BUTTON_SIZES)}
                disabled={disabled === true}
                className={classNameOf(className)}
                aria-label={
                    typeof ariaLabel === 'string' ? ariaLabel : undefined
                }
            >
                {children}
            </AppButton>
        </Component>
    );

    OverlayTrigger.displayName = displayName;

    return OverlayTrigger;
}

/** A trigger is an outline button unless the widget picks another variant. */
const TRIGGER_VARIANTS = ['outline', ...BUTTON_VARIANTS] as const;
const ALIGNS = ['center', 'start', 'end'] as const;
/** A row menu opens under its trigger, flush with its end. */
const MENU_ALIGNS = ['end', 'start', 'center'] as const;
const ITEM_VARIANTS = ['default', 'destructive'] as const;
const POPOVER_SIZES = ['md', 'sm', 'lg'] as const;
const SIDES = ['bottom', 'top', 'left', 'right'] as const;

export const Popover = overlayRoot(AppPopover, 'Popover');
export const PopoverTrigger = overlayTrigger(
    AppPopoverTrigger,
    'PopoverTrigger',
);

const POPOVER_WIDTHS = {
    md: 'w-72',
    sm: 'w-56',
    lg: 'w-96',
} as const;

/**
 * The popover's panel. Its width comes from `size` (sm, md, lg) because the
 * scope inside it measures its width from the panel, never from its content.
 */
export function PopoverContent({
    size,
    align,
    side,
    className,
    children,
}: {
    size?: unknown;
    align?: unknown;
    side?: unknown;
    className?: unknown;
    children?: ReactNode;
}) {
    const width = POPOVER_WIDTHS[oneOf(size, POPOVER_SIZES)];

    return (
        <PortalBoundary>
            <AppPopoverContent
                data-slot="widget-popover"
                align={oneOf(align, ALIGNS)}
                side={oneOf(side, SIDES)}
                className={`max-w-[calc(100vw-1rem)] ${width}`}
            >
                <WidgetScope className={className}>{children}</WidgetScope>
            </AppPopoverContent>
        </PortalBoundary>
    );
}

export const DropdownMenu = overlayRoot(AppDropdownMenu, 'DropdownMenu');
export const DropdownMenuTrigger = overlayTrigger(
    AppDropdownMenuTrigger,
    'DropdownMenuTrigger',
);

/**
 * A menu hands focus back to its trigger as it closes, which would pull it
 * out of a dialog its item just opened ("See more" in a row menu) and leave
 * the keyboard on the page behind the modal.
 */
function keepFocusInOpenDialog(event: Event): void {
    if (
        document.querySelector('[data-slot="widget-dialog"][data-state="open"]')
    ) {
        event.preventDefault();
    }
}

export function DropdownMenuContent({
    align,
    side,
    children,
}: {
    align?: unknown;
    side?: unknown;
    children?: ReactNode;
}) {
    return (
        <PortalBoundary>
            <AppDropdownMenuContent
                data-slot="widget-dropdown-menu"
                align={oneOf(align, MENU_ALIGNS)}
                side={oneOf(side, SIDES)}
                onCloseAutoFocus={keepFocusInOpenDialog}
            >
                <WidgetScope as="contents">{children}</WidgetScope>
            </AppDropdownMenuContent>
        </PortalBoundary>
    );
}

/**
 * One action of the menu. `onSelect` is called with no arguments, from the
 * click (or Enter) that picks it, so `wm.open` and `wm.download` work there.
 */
export function DropdownMenuItem({
    onSelect,
    variant,
    disabled,
    className,
    children,
}: {
    onSelect?: unknown;
    variant?: unknown;
    disabled?: unknown;
    className?: unknown;
    children?: ReactNode;
}) {
    const call = useWidgetCallback();

    return (
        <AppDropdownMenuItem
            variant={oneOf(variant, ITEM_VARIANTS)}
            disabled={disabled === true}
            className={classNameOf(className)}
            onSelect={() => call(onSelect)}
        >
            {children}
        </AppDropdownMenuItem>
    );
}

export function DropdownMenuLabel({
    className,
    children,
}: {
    className?: unknown;
    children?: ReactNode;
}) {
    return (
        <AppDropdownMenuLabel className={classNameOf(className)}>
            {children}
        </AppDropdownMenuLabel>
    );
}

export function DropdownMenuSeparator() {
    return <AppDropdownMenuSeparator />;
}
