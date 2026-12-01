import { useCallback, useState } from 'react';

/**
 * Calls a widget's callback with values the SDK chose (a string, a boolean,
 * or nothing), never the event that triggered it. What the callback throws is
 * rethrown while rendering, so the widget's error boundary reports it like
 * any other failure instead of it vanishing into the console.
 *
 * `call(onValueChange, value)` does nothing when the widget passed no
 * function.
 */
export function useWidgetCallback(): (
    callback: unknown,
    ...values: Array<string | boolean>
) => void {
    const [failure, setFailure] = useState<{ error: unknown } | null>(null);

    if (failure) {
        throw failure.error;
    }

    return useCallback(
        (callback: unknown, ...values: Array<string | boolean>) => {
            if (typeof callback !== 'function') {
                return;
            }

            try {
                callback(...values);
            } catch (error) {
                setFailure({ error });
            }
        },
        [],
    );
}
