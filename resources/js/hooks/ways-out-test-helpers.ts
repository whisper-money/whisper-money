import { act, fireEvent, screen } from '@testing-library/react';

/** The ways out of any dialog, and the warning they may open, for tests. */

export const warning = () => screen.queryByRole('alertdialog');

export const clickButton = (name: string) =>
    void fireEvent.click(screen.getByRole('button', { name }));

export function type(field: HTMLElement, value: string) {
    fireEvent.change(field, { target: { value } });
}

export function pressEscape() {
    fireEvent.keyDown(document.activeElement ?? document.body, {
        key: 'Escape',
    });
}

export async function goBack() {
    await act(async () => {
        window.history.back();
        // Past the wait after which a dialog that stayed open gets its history
        // entry back.
        await new Promise((resolve) => setTimeout(resolve, 200));
    });
}

export type WayOut = [name: string, leave: () => void | Promise<void>];

export const DIALOG_WAYS_OUT: WayOut[] = [
    ['Esc', pressEscape],
    ['the X', () => void fireEvent.click(screen.getByText('Close'))],
    [
        'a click outside',
        async () => {
            // Radix listens for it a task after opening.
            await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
            const overlay = document.querySelector(
                '[data-slot="dialog-overlay"]',
            )!;
            fireEvent.pointerDown(overlay, { button: 0 });
            fireEvent.click(overlay);
        },
    ],
    ["the browser's back", goBack],
];
