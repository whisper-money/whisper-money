import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { PopoverOrDrawer } from './adaptive-popover';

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

function DrawerPicker({ onPick }: { onPick: () => void }) {
    return (
        <PopoverOrDrawer
            asDrawer
            open
            onOpenChange={() => {}}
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

describe('PopoverOrDrawer as a drawer', () => {
    it('keeps a touchmove in its body from the scroll lock, so the tap is not cancelled', async () => {
        const reachedDocument = listenOnDocument();
        render(<DrawerPicker onPick={() => {}} />);

        const notCancelled = slideFingerDown(
            await screen.findByText('Groceries'),
        );

        expect(reachedDocument).not.toHaveBeenCalled();
        expect(notCancelled).toBe(true);
    });

    it('still locks a touchmove outside its body', async () => {
        const reachedDocument = listenOnDocument();
        render(<DrawerPicker onPick={() => {}} />);

        const notCancelled = slideFingerDown(
            await screen.findByText('1 selected'),
        );

        expect(reachedDocument).toHaveBeenCalledOnce();
        expect(notCancelled).toBe(false);
    });

    it('still picks a row after the finger slides on it', async () => {
        const onPick = vi.fn();
        render(<DrawerPicker onPick={onPick} />);

        const row = await screen.findByText('Groceries');
        slideFingerDown(row);
        fireEvent.click(row);

        expect(onPick).toHaveBeenCalledOnce();
    });
});
