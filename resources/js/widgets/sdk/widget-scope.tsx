import { cn } from '@/lib/utils';
import { type ReactNode, type SyntheticEvent } from 'react';
import { classNameOf } from './props';

/**
 * The `.wm-widget` scope for what a widget draws in a portal (a dialog, a
 * menu, a popover, a select's list). The precompiled widget CSS only applies
 * under `.wm-widget`, and a portal leaves the widget's element for
 * `document.body`; React keeps the rest (the SDK context, the error boundary,
 * the click that opens a gesture) because a portal stays in the widget's tree.
 *
 * The widget's classes go on an inner element: the CSS matches descendants of
 * `.wm-widget`, never the scope itself.
 *
 * - `block`: a box of its own, an inline-size container like the widget's
 *   cell, so container variants (`@sm:`) follow the dialog's width.
 * - `contents`: no box, for lists whose items must stay the parent's children
 *   for layout (a menu, a select).
 */
export function WidgetScope({
    as = 'block',
    className,
    children,
}: {
    as?: 'block' | 'contents';
    className?: unknown;
    children?: ReactNode;
}) {
    if (as === 'contents') {
        return (
            <div
                data-slot="widget-portal-scope"
                className="wm-widget"
                style={{ display: 'contents' }}
            >
                {children}
            </div>
        );
    }

    return (
        <div
            data-slot="widget-portal-scope"
            className="wm-widget w-full min-w-0"
            // The widget's cell clips what it paints; a dialog must not clip
            // the focus ring of a field at its edge.
            style={{ contain: 'none' }}
        >
            <div className={cn('flex flex-col gap-4', classNameOf(className))}>
                {children}
            </div>
        </div>
    );
}

/**
 * Stops the event in React's tree only. `stopPropagation()` would also stop
 * the native event, before the document: Radix waits there for the click
 * that follows a touch to close a menu, popover or select tapped outside of
 * (and for focus leaving one), so a menu opened in a widget's dialog would
 * stay open on a phone, with the page under it locked.
 */
function stopBubblingInReact(event: SyntheticEvent): void {
    event.isPropagationStopped = () => true;
}

/**
 * Wraps a portal (a dialog, a menu's or a select's list) where the widget
 * placed it. React bubbles events through the component tree, not the page,
 * so without it a click on a menu item would also reach the `onClick` of the
 * row the menu sits in, and closing a dialog would click whatever is around
 * it. The runtime's gesture is opened in the capture phase, before this.
 * Only portaled content is inside, so it never stops a click on the widget.
 * The page's own listeners still get the native event, as they do from any
 * portal of the app.
 */
export function PortalBoundary({ children }: { children?: ReactNode }) {
    return (
        <span
            data-slot="widget-portal-boundary"
            style={{ display: 'contents' }}
            onClick={stopBubblingInReact}
            onDoubleClick={stopBubblingInReact}
            onFocus={stopBubblingInReact}
            onBlur={stopBubblingInReact}
        >
            {children}
        </span>
    );
}
