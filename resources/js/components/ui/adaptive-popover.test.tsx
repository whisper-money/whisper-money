import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { type DrawerLayout, PopoverOrDrawer } from './adaptive-popover';

const documentListeners: Array<(event: Event) => void> = [];

/** Records every `touchmove` that reaches `document`, where RemoveScroll listens. */
function listenOnDocument(): ReturnType<typeof vi.fn> {
    const listener = vi.fn();
    documentListeners.push(listener);
    document.addEventListener('touchmove', listener);

    return listener;
}

afterEach(() => {
    documentListeners
        .splice(0)
        .forEach((listener) =>
            document.removeEventListener('touchmove', listener),
        );
});

/**
 * A finger sliding 5px down over `element`, the move a sloppy tap makes.
 * Returns false when a listener cancelled it, as RemoveScroll does.
 */
function slideFingerDown(element: Element): boolean {
    fireEvent.touchStart(element, {
        touches: [{ clientX: 120, clientY: 381 }],
        changedTouches: [{ clientX: 120, clientY: 381 }],
    });

    return fireEvent.touchMove(element, {
        touches: [{ clientX: 120, clientY: 386 }],
        changedTouches: [{ clientX: 120, clientY: 386 }],
    });
}

function DrawerPicker({
    onPick,
    layout,
    onOpenChange = () => {},
}: {
    onPick: () => void;
    layout?: DrawerLayout;
    onOpenChange?: (open: boolean) => void;
}) {
    return (
        <PopoverOrDrawer
            asDrawer
            open
            drawerLayout={layout}
            onOpenChange={onOpenChange}
            trigger={<button type="button">Open</button>}
            title="Change category"
            description="1 selected"
        >
            <button type="button" onClick={onPick}>
                Groceries
            </button>
        </PopoverOrDrawer>
    );
}

describe.each<DrawerLayout>(['panel', 'picker'])(
    'PopoverOrDrawer as a %s drawer',
    (layout) => {
    it('keeps a touchmove in its body from the scroll lock, so the tap is not cancelled', async () => {
        const reachedDocument = listenOnDocument();
        render(<DrawerPicker layout={layout} onPick={() => {}} />);

        const notCancelled = slideFingerDown(
            await screen.findByText('Groceries'),
        );

        expect(reachedDocument).not.toHaveBeenCalled();
        expect(notCancelled).toBe(true);
    });

    it('still locks a touchmove outside its body', async () => {
        const reachedDocument = listenOnDocument();
        render(<DrawerPicker layout={layout} onPick={() => {}} />);

        const notCancelled = slideFingerDown(
            await screen.findByText('1 selected'),
        );

        expect(reachedDocument).toHaveBeenCalledOnce();
        expect(notCancelled).toBe(false);
    });

    it('still picks a row after the finger slides on it', async () => {
        const onPick = vi.fn();
        render(<DrawerPicker layout={layout} onPick={onPick} />);

        const row = await screen.findByText('Groceries');
        slideFingerDown(row);
        fireEvent.click(row);

        expect(onPick).toHaveBeenCalledOnce();
    });
    },
);

/** The drawer's top: 16px under the status bar, `panned` px down the page. */
const BELOW_STATUS_BAR = (panned: number) =>
    `calc(${panned}px + env(safe-area-inset-top) + 16px)`;

/** A visual viewport a phone's keyboard has shrunk by `keyboard` px. */
function stubVisualViewport({
    keyboard,
    offsetTop = 0,
}: {
    keyboard: number;
    offsetTop?: number;
}) {
    const viewport = Object.assign(new EventTarget(), {
        height: window.innerHeight - keyboard - offsetTop,
        offsetTop,
    });
    vi.stubGlobal('visualViewport', viewport);

    return viewport;
}

describe('PopoverOrDrawer as a picker drawer', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('closes from its close button', async () => {
        const onOpenChange = vi.fn();
        render(
            <DrawerPicker
                layout="picker"
                onPick={() => {}}
                onOpenChange={onOpenChange}
            />,
        );

        fireEvent.click(await screen.findByRole('button', { name: 'Close' }));

        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('keeps its top while the keyboard comes up, and ends above it', async () => {
        const viewport = stubVisualViewport({ keyboard: 0 });
        render(<DrawerPicker layout="picker" onPick={() => {}} />);
        const drawer = await screen.findByTestId('picker-drawer');

        const top = drawer.style.top;
        expect(top).toBe(BELOW_STATUS_BAR(0));
        expect(drawer.style.bottom).toBe('0px');

        act(() => {
            viewport.height = window.innerHeight - 300;
            viewport.dispatchEvent(new Event('resize'));
        });

        expect(drawer.style.top).toBe(top);
        expect(drawer.style.bottom).toBe('300px');
    });

    it('follows the screen when the browser pans it to show the field', async () => {
        stubVisualViewport({ keyboard: 300, offsetTop: 40 });
        render(<DrawerPicker layout="picker" onPick={() => {}} />);

        const drawer = await screen.findByTestId('picker-drawer');

        expect(drawer.style.top).toBe(BELOW_STATUS_BAR(40));
        expect(drawer.style.bottom).toBe('300px');
    });

    it('leaves the panel drawer as it was, without a close button', async () => {
        render(<DrawerPicker layout="panel" onPick={() => {}} />);

        await screen.findByText('Groceries');
        expect(
            screen.queryByRole('button', { name: 'Close' }),
        ).not.toBeInTheDocument();
        expect(screen.queryByTestId('picker-drawer')).not.toBeInTheDocument();
    });
});
