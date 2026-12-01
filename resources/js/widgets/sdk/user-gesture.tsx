import {
    createContext,
    type ReactNode,
    useCallback,
    useContext,
    useMemo,
} from 'react';
import { beginWidgetGesture, type WidgetGestureOptions } from './gesture';

/**
 * What the host lets a gesture of this widget do (`canNavigate`, its
 * dialogs), as `<UserWidget>` passes it to the click gesture. Without a host
 * (the MCP preview), a gesture can do nothing beyond what the SDK allows
 * everywhere.
 */
const WidgetGestureHostContext = createContext<WidgetGestureOptions>({});

export function WidgetGestureHost({
    canNavigate,
    openDialog,
    children,
}: WidgetGestureOptions & { children: ReactNode }) {
    const options = useMemo(
        () => ({ canNavigate, openDialog }),
        [canNavigate, openDialog],
    );

    return (
        <WidgetGestureHostContext.Provider value={options}>
            {children}
        </WidgetGestureHostContext.Provider>
    );
}

/** A React event, a DOM event, or the CustomEvent Radix wraps one in. */
export type UserEvent =
    | { nativeEvent?: { isTrusted?: boolean } }
    | Event
    | null
    | undefined;

function asGestureEvent(event: UserEvent): {
    nativeEvent?: { isTrusted?: boolean };
} {
    if (event instanceof CustomEvent) {
        const original = (event.detail as { originalEvent?: unknown } | null)
            ?.originalEvent;

        return {
            nativeEvent: original instanceof Event ? original : event,
        };
    }

    if (event instanceof Event) {
        return { nativeEvent: event };
    }

    // Without an event there is nothing to vouch for a user: no gesture.
    return event ?? { nativeEvent: { isTrusted: false } };
}

/**
 * Opens a widget gesture for a user action that is not a click: a field
 * committed with Enter or by leaving it, a pick in a select's list, a tab
 * chosen with the arrow keys, a dialog closed with Escape. Called by the SDK
 * right before it hands the new value to the widget's callback, so what the
 * callback does (`useWidgetState`'s setValue, `wm.open`) counts as that
 * action. Only a trusted event opens one, with the host's own options; it
 * closes once the event's dispatch is over, so code running on mount, in an
 * effect or a timer still has none.
 */
export function useOpenWidgetGesture(): (event: UserEvent) => void {
    const host = useContext(WidgetGestureHostContext);

    return useCallback(
        (event: UserEvent) => beginWidgetGesture(asGestureEvent(event), host),
        [host],
    );
}
