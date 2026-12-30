import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { __ } from '@/utils/i18n';

interface DiscardChangesDialogProps {
    open: boolean;
    /**
     * Whether the browser's back is this warning's own to handle. Off when the
     * dialog below takes it: back may be what opened the warning, and the
     * dialog then gets its history entry back after the warning would have
     * pushed one, so the entries would sit in the wrong order.
     */
    closesOnBack: boolean;
    onKeepEditing: () => void;
    onDiscard: () => void;
    /** Puts the focus back in the form once the warning is gone. */
    onRestoreFocus: () => void;
}

/** Asks before a dialog closes over changes that were not saved. */
export function DiscardChangesDialog({
    open,
    closesOnBack,
    onKeepEditing,
    onDiscard,
    onRestoreFocus,
}: DiscardChangesDialogProps) {
    return (
        <AlertDialog
            open={open}
            onOpenChange={closesOnBack ? onKeepEditing : undefined}
        >
            <AlertDialogContent
                onEscapeKeyDown={onKeepEditing}
                onCloseAutoFocus={(event) => {
                    // Radix would focus the trigger, and there is none.
                    event.preventDefault();
                    onRestoreFocus();
                }}
            >
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        {__('Discard changes?')}
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        {__("You have changes you haven't saved.")}
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel onClick={onKeepEditing}>
                        {__('Keep editing')}
                    </AlertDialogCancel>
                    <AlertDialogAction
                        variant="destructive"
                        onClick={onDiscard}
                    >
                        {__('Discard')}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}
