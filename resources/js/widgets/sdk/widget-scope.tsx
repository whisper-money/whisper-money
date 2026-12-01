import { cn } from '@/lib/utils';
import { type ReactNode } from 'react';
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
        >
            <div className={cn('flex flex-col gap-4', classNameOf(className))}>
                {children}
            </div>
        </div>
    );
}
