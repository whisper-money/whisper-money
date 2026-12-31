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
    onKeepEditing: () => void;
    onDiscard: () => void;
    /** Puts the focus back in the form once the warning is gone. */
    onRestoreFocus: () => void;
}

/** The question `useDiscardWarning` asks. */
export function DiscardChangesDialog({
    open,
    onKeepEditing,
    onDiscard,
    onRestoreFocus,
}: DiscardChangesDialogProps) {
    return (
        // No `onOpenChange`, so no history entry: see `useDiscardWarning`.
        <AlertDialog open={open}>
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
