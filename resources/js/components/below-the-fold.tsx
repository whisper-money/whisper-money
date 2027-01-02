import {
    type ReactNode,
    startTransition,
    useEffect,
    useLayoutEffect,
    useState,
} from 'react';

/** Whether the app has shown its first screen. From then on nothing waits. */
let hasOpened = false;

/** Where Inertia puts the page back after a reload, once it has been drawn. */
const savedScroll = (): number =>
    window.history.state?.documentScrollPosition?.top ?? 0;

/** Runs something once what is being drawn now is on the screen. */
function afterPaint(callback: () => void): () => void {
    let timer: ReturnType<typeof setTimeout>;
    const frame = requestAnimationFrame(() => {
        timer = setTimeout(callback);
    });

    return () => {
        cancelAnimationFrame(frame);
        clearTimeout(timer);
    };
}

/**
 * Whether to draw a part of the page now. While the app opens, a part can come
 * after the first screen instead of with it: `schedule` says when, given the
 * element that keeps its place, before anything is painted.
 */
function useDrawnLater(
    schedule: (draw: () => void, space: HTMLElement) => (() => void) | void,
) {
    const [isDrawn, setIsDrawn] = useState(
        () =>
            hasOpened ||
            // The server's markup is whole.
            typeof window === 'undefined' ||
            // The browser is going back to where the page was.
            window.scrollY > 0 ||
            savedScroll() > 0,
    );
    const [space, setSpace] = useState<HTMLElement | null>(null);

    useLayoutEffect(() => {
        if (space) {
            return schedule(() => setIsDrawn(true), space);
        }
    }, [space, schedule]);

    return { isDrawn, setSpace };
}

/** Goes with the app's first page, whichever it is, to say it has been shown. */
export function OpeningEnd() {
    // Not in the effect itself: it runs before the parts on screen are drawn,
    // and what they hold would not wait.
    useEffect(
        () =>
            afterPaint(() => {
                hasOpened = true;
            }),
        [],
    );

    return null;
}

interface Props {
    /** About what the content takes, in pixels, so what follows keeps its place. */
    minHeight: number;
    children: ReactNode;
}

/** Screens from the top of the page at which content is about to be seen. */
const NEAR = 1.5;

function atOnceOnScreen(draw: () => void, space: HTMLElement) {
    const isWithin = (screens: number) =>
        space.getBoundingClientRect().top < window.innerHeight * screens;

    if (isWithin(1)) {
        draw();
        return;
    }

    startTransition(draw);

    // Who scrolls right away must not wait for a transition to end.
    const drawIfNear = () => {
        if (isWithin(NEAR)) {
            draw();
        }
    };
    window.addEventListener('scroll', drawIfNear, { passive: true });

    return () => window.removeEventListener('scroll', drawIfNear);
}

/**
 * While the app opens, draws its content right after the first screen instead
 * of with it, so the figures on screen do not wait for those nobody sees yet.
 * Content that does fall on the screen is drawn before it is painted, and what
 * a scroll brings near is drawn at once.
 */
export function BelowTheFold({ minHeight, children }: Props) {
    const { isDrawn, setSpace } = useDrawnLater(atOnceOnScreen);

    return isDrawn ? (
        children
    ) : (
        <div ref={setSpace} aria-hidden style={{ minHeight }} />
    );
}

/** Not a transition: those end together, and the chart is on the screen. */
function onceTheFiguresArePainted(draw: () => void, space: HTMLElement) {
    if (space.clientHeight === 0) {
        // Without a layout (hidden, or in jsdom) there is nothing to go first.
        draw();
        return;
    }

    return afterPaint(draw);
}

/**
 * While the app opens, draws a chart right after the figures around it. Its
 * place is blank until then, as it is in the server's markup, which knows no
 * sizes to draw charts with.
 */
export function AfterTheFigures({ children }: { children: ReactNode }) {
    const { isDrawn, setSpace } = useDrawnLater(onceTheFiguresArePainted);

    return isDrawn ? (
        children
    ) : (
        <div ref={setSpace} aria-hidden className="size-full" />
    );
}
