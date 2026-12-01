import { useCallback } from 'react';
import { useWidgetSdk } from './context';
import { currentWidgetGesture } from './gesture';

/** What `setValue` takes: the new value, or a function of the current one. */
export type WidgetStateUpdate = unknown | ((previous: unknown) => unknown);

/**
 * The state a widget's manifest declares, as the host hands it over: every
 * declared key with its value (the stored one, else the default), and how to
 * write one. `write` is absent where the widget only reads it: while the
 * dashboard is edited, in the MCP preview, on a shared account.
 */
export interface WidgetStateHost {
    values: Readonly<Record<string, unknown>>;
    /**
     * Draws the value at once and saves it, taking it back (with a toast) if
     * the save fails. `update` gets the latest value, writes of the same
     * click included. False when it took nothing (the update gave undefined).
     */
    write?: (key: string, update: (previous: unknown) => unknown) => boolean;
}

/**
 * `useWidgetState(key)`: one state key the widget's manifest declares, like
 * React's `useState` but kept with the widget. `value` is the stored one, or
 * the manifest's default until the user writes it. `setValue(next)` (or
 * `setValue((previous) => next)`) only works inside a user action on the widget (a click, an SDK control's callback),
 * like `wm.open`, and only where the host lets the widget write; it returns
 * whether it took the value, and never throws.
 */
export function useWidgetState(
    key: string,
): [unknown, (update: WidgetStateUpdate) => boolean] {
    const { state } = useWidgetSdk();
    const declared =
        typeof key === 'string' && Object.hasOwn(state.values, key);
    const value = declared ? state.values[key] : undefined;

    const setValue = useCallback(
        (update: WidgetStateUpdate) => writeWidgetState(state, key, update),
        [state, key],
    );

    return [value, setValue];
}

function writeWidgetState(
    state: WidgetStateHost,
    key: string,
    update: WidgetStateUpdate,
): boolean {
    if (typeof key !== 'string' || !Object.hasOwn(state.values, key)) {
        console.warn(
            `useWidgetState('${String(key)}'): the manifest declares no state key with that name; nothing was saved.`,
        );

        return false;
    }

    if (currentWidgetGesture() === null) {
        console.warn(
            'useWidgetState() only saves inside a user action on the widget (an onClick, or the callback of an SDK control such as Input onCommit); nothing was saved.',
        );

        return false;
    }

    if (state.write === undefined) {
        console.warn(
            'useWidgetState() saves nothing here: the state is only read while the dashboard is being edited, in a preview and on a shared account.',
        );

        return false;
    }

    try {
        return state.write(key, (previous) =>
            typeof update === 'function'
                ? (update as (previous: unknown) => unknown)(previous)
                : update,
        );
    } catch (error) {
        console.warn(
            `useWidgetState('${key}'): the update threw, so nothing was saved.`,
            error,
        );

        return false;
    }
}
