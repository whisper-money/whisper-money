import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { listenAsThePage } from '@/hooks/back-closes-test-page';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { PopoverOrDrawer } from './adaptive-popover';

describe('a popover and the browser back', () => {
    const pageListener = listenAsThePage();

    function Picker() {
        const [open, setOpen] = useState(false);

        return (
            <PopoverOrDrawer
                asDrawer={false}
                open={open}
                onOpenChange={setOpen}
                trigger={<button type="button">Open</button>}
                title="Category"
            >
                Groceries
            </PopoverOrDrawer>
        );
    }

    async function goBack() {
        await act(async () => {
            window.history.back();
            await new Promise((resolve) => setTimeout(resolve, 50));
        });
    }

    it('closes before the dialog it is in', async () => {
        const onDialogChange = vi.fn();
        render(
            <Dialog open onOpenChange={onDialogChange}>
                <DialogContent>
                    <DialogTitle>Split</DialogTitle>
                    <Picker />
                </DialogContent>
            </Dialog>,
        );
        fireEvent.click(screen.getByText('Open'));
        expect(screen.getByText('Groceries')).toBeVisible();
        await goBack();

        expect(screen.queryByText('Groceries')).toBeNull();
        expect(onDialogChange).not.toHaveBeenCalled();

        await goBack();
        expect(onDialogChange).toHaveBeenCalledExactlyOnceWith(false);
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('takes no history entry on the page itself', () => {
        const entries = window.history.length;
        render(<Picker />);
        fireEvent.click(screen.getByText('Open'));

        expect(screen.getByText('Groceries')).toBeVisible();
        expect(window.history.length).toBe(entries);
    });
});
