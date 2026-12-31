import { Command } from '@/components/ui/command';
import { useCommandState } from 'cmdk';
import {
    type ComponentProps,
    type RefObject,
    useEffect,
    useRef,
} from 'react';

/** Keys cmdk moves the highlight with. */
export const NAVIGATION_KEYS = new Set(['ArrowDown', 'ArrowUp', 'Home', 'End']);
/** Letters that move it too, with Ctrl. */
const CTRL_NAVIGATION_KEYS = new Set(['n', 'j', 'p', 'k']);

interface FirstMatch {
    /** The search as typed: cmdk starts over on any change, even a space. */
    query: string;
    /** The value of the row to highlight. Without one, cmdk's pick stays. */
    firstMatch: string | undefined;
}

/**
 * A `Command` for a list the caller filters with `searchTree`. cmdk highlights
 * the first row after every search, which can be a parent listed only for
 * context, and Enter would pick it. This highlights `firstMatch` instead, until
 * the user moves the highlight.
 */
export function TreeSearchCommand({
    query,
    firstMatch,
    children,
    onKeyDown,
    onPointerMove,
    ...props
}: ComponentProps<typeof Command> & FirstMatch) {
    const rootRef = useRef<HTMLDivElement>(null);
    const userMovedRef = useRef(false);

    return (
        <Command
            shouldFilter={false}
            {...props}
            ref={rootRef}
            onKeyDown={(event) => {
                if (
                    NAVIGATION_KEYS.has(event.key) ||
                    (event.ctrlKey && CTRL_NAVIGATION_KEYS.has(event.key))
                ) {
                    userMovedRef.current = true;
                }
                onKeyDown?.(event);
            }}
            onPointerMove={(event) => {
                // Rows that move under a resting cursor fire it too.
                if (event.movementX !== 0 || event.movementY !== 0) {
                    userMovedRef.current = true;
                }
                onPointerMove?.(event);
            }}
            onClick={() => {
                userMovedRef.current = true;
            }}
        >
            {children}
            <FirstMatchHighlighter
                query={query}
                firstMatch={firstMatch}
                rootRef={rootRef}
                userMovedRef={userMovedRef}
            />
        </Command>
    );
}

function FirstMatchHighlighter({
    query,
    firstMatch,
    rootRef,
    userMovedRef,
}: FirstMatch & {
    rootRef: RefObject<HTMLDivElement | null>;
    userMovedRef: RefObject<boolean>;
}) {
    const highlighted = useCommandState((state) => state.value);

    useEffect(() => {
        userMovedRef.current = false;
    }, [query, userMovedRef]);

    // cmdk picks its row some renders after the search changes, so this runs
    // again on that pick. Pointing at the row moves the highlight from inside
    // cmdk: with a controlled `value`, the row it scrolls to and announces lags
    // one step behind the highlighted one.
    useEffect(() => {
        if (
            firstMatch === undefined ||
            firstMatch === highlighted ||
            userMovedRef.current
        ) {
            return;
        }
        Array.from(
            rootRef.current?.querySelectorAll<HTMLElement>('[cmdk-item]') ?? [],
        )
            .find((row) => row.dataset.value === firstMatch)
            ?.dispatchEvent(new PointerEvent('pointermove', { bubbles: true }));
    }, [query, firstMatch, highlighted, rootRef, userMovedRef]);

    return null;
}
