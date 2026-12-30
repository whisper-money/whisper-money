import {
    type KeyboardEvent,
    type PointerEvent,
    useEffect,
    useRef,
    useState,
} from 'react';

/** Keys cmdk moves the highlight with. */
export const NAVIGATION_KEYS = new Set(['ArrowDown', 'ArrowUp', 'Home', 'End']);
/** Letters that move it too, with Ctrl. */
const CTRL_NAVIGATION_KEYS = new Set(['n', 'j', 'p', 'k']);

/**
 * Props for a cmdk `Command` with `shouldFilter={false}` that highlight
 * `firstMatch` (the value of its row) while searching. cmdk highlights the
 * first row after every search, and a list that keeps the parents of a match
 * above it would have Enter pick a parent the user didn't search for.
 *
 * Once the user moves the highlight it is theirs until the search changes.
 * Without a `firstMatch` cmdk's own pick stays.
 */
export function useFirstMatchHighlight(
    query: string,
    firstMatch: string | undefined,
) {
    const [highlighted, setHighlighted] = useState('');
    const userMoved = useRef(false);

    useEffect(() => {
        userMoved.current = false;
    }, [query]);

    // cmdk picks its row some renders after the search changes, and ignores a
    // `value` equal to the last one it got. So its pick is let in, and this
    // runs again on it to replace it.
    useEffect(() => {
        if (firstMatch !== undefined && !userMoved.current) {
            setHighlighted(firstMatch);
        }
    }, [query, firstMatch, highlighted]);

    return {
        value: highlighted,
        onValueChange: setHighlighted,
        onKeyDown: (event: KeyboardEvent) => {
            if (
                NAVIGATION_KEYS.has(event.key) ||
                (event.ctrlKey && CTRL_NAVIGATION_KEYS.has(event.key))
            ) {
                userMoved.current = true;
            }
        },
        // Rows that move under a resting cursor fire pointermove too.
        onPointerMove: (event: PointerEvent) => {
            if (event.movementX !== 0 || event.movementY !== 0) {
                userMoved.current = true;
            }
        },
    };
}
