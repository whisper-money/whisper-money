import {
    AlertDialog,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogTitle,
    DialogTrigger,
} from '@/components/ui/dialog';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerTitle,
} from '@/components/ui/drawer';
import {
    installBackClosesOverlays,
    resetBackClosesForTests,
} from '@/hooks/use-back-closes';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
} from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** Stands in for Inertia's popstate handler, which remounts the page. */
const pageListener = vi.fn();

function back() {
    act(() => window.history.back());
}

function UncontrolledDialog(props: { defaultOpen?: boolean }) {
    return (
        <Dialog {...props}>
            <DialogTrigger>Open</DialogTrigger>
            <DialogContent>
                <DialogTitle>Edit</DialogTitle>
                <DialogDescription>An uncontrolled dialog</DialogDescription>
            </DialogContent>
        </Dialog>
    );
}

/** A dialog asking to confirm on top of another, as a delete does. */
function ConfirmInsideDialog() {
    const [open, setOpen] = useState(true);
    const [confirming, setConfirming] = useState(true);

    return (
        <Dialog open={open} onOpenChange={setOpen}>
            <DialogContent>
                <DialogTitle>Edit</DialogTitle>
                <DialogDescription>The dialog underneath</DialogDescription>
                <AlertDialog open={confirming} onOpenChange={setConfirming}>
                    <AlertDialogContent>
                        <AlertDialogTitle>Delete?</AlertDialogTitle>
                        <AlertDialogDescription>Sure?</AlertDialogDescription>
                    </AlertDialogContent>
                </AlertDialog>
            </DialogContent>
        </Dialog>
    );
}

describe('the modal primitives and the browser back', () => {
    beforeEach(() => {
        installBackClosesOverlays();
        // A page to go back to.
        window.history.replaceState({ page: 'dashboard' }, '', '/dashboard');
        window.history.pushState({ page: 'transactions' }, '', '/start');
        window.addEventListener('popstate', pageListener);
    });

    afterEach(() => {
        window.removeEventListener('popstate', pageListener);
        pageListener.mockClear();
        resetBackClosesForTests();
        vi.restoreAllMocks();
    });

    it('closes an uncontrolled dialog and stays on the page', async () => {
        render(<UncontrolledDialog />);
        fireEvent.click(screen.getByRole('button', { name: 'Open' }));
        expect(screen.getByRole('dialog')).toBeInTheDocument();

        back();

        await waitFor(() =>
            expect(screen.queryByRole('dialog')).not.toBeInTheDocument(),
        );
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('closes one that opened with the page, after a single entry', async () => {
        render(<UncontrolledDialog defaultOpen />);
        expect(screen.getByRole('dialog')).toBeInTheDocument();

        back();

        await waitFor(() =>
            expect(screen.queryByRole('dialog')).not.toBeInTheDocument(),
        );
        expect(pageListener).not.toHaveBeenCalled();

        back();

        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
    });

    it('closes the confirmation first, then the dialog under it', async () => {
        render(<ConfirmInsideDialog />);
        expect(screen.getByRole('alertdialog')).toBeInTheDocument();

        back();

        await waitFor(() =>
            expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument(),
        );
        expect(screen.getByRole('dialog')).toBeInTheDocument();

        back();

        await waitFor(() =>
            expect(screen.queryByRole('dialog')).not.toBeInTheDocument(),
        );
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('closes a drawer, telling its owner', async () => {
        const onOpenChange = vi.fn();
        render(
            <Drawer open onOpenChange={onOpenChange}>
                <DrawerContent>
                    <DrawerTitle>Notifications</DrawerTitle>
                    <DrawerDescription>What happened</DrawerDescription>
                </DrawerContent>
            </Drawer>,
        );

        back();

        await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('leaves back to the page for one its owner keeps open', async () => {
        render(
            <AlertDialog open>
                <AlertDialogContent>
                    <AlertDialogTitle>Answer first</AlertDialogTitle>
                    <AlertDialogDescription>No way out</AlertDialogDescription>
                </AlertDialogContent>
            </AlertDialog>,
        );

        back();

        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
        expect(screen.getByRole('alertdialog')).toBeInTheDocument();
    });
});
