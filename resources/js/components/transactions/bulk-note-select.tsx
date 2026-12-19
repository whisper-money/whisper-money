import { ShortcutKbd } from '@/components/shortcuts/shortcut-kbd';
import {
    type PickerDrawer,
    PopoverOrDrawer,
} from '@/components/ui/adaptive-popover';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { useShortcut, useShortcutHint } from '@/hooks/use-shortcut';
import { __ } from '@/utils/i18n';
import {
    type FormEvent,
    type ReactElement,
    type RefObject,
    useRef,
    useState,
} from 'react';

/** "Note for 3 transactions", or for every row matching the filters. */
function bulkNoteTitle(count: number, isSelectingAll: boolean): string {
    if (isSelectingAll) {
        return __('Note for every matching transaction');
    }

    return count === 1
        ? __('Note for 1 transaction')
        : __('Note for :count transactions', { count });
}

interface BulkNoteSelectProps {
    /** One note for every selected row, replacing theirs; null removes them. */
    onNotesChange: (notes: string | null) => void;
    selectedCount: number;
    /** Every row matching the filters is selected, not only the ticked ones. */
    isSelectingAll: boolean;
    /**
     * What opens it. Left out, the caller opens it through `open`, as the
     * phone's ⋯ menu does: a menu item unmounts with the menu.
     */
    trigger?: ReactElement;
    open?: boolean;
    onOpenChange?: (open: boolean) => void;
    /** Opens the form as a bottom drawer, as the phone's bar does. */
    drawer?: PickerDrawer;
}

/**
 * Writes one note on every selected row at once. It replaces the note each
 * row had; an empty note removes them.
 */
export function BulkNoteSelect({
    onNotesChange,
    selectedCount,
    isSelectingAll,
    trigger,
    open: controlledOpen,
    onOpenChange,
    drawer,
}: BulkNoteSelectProps) {
    const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
    const open = controlledOpen ?? uncontrolledOpen;
    const textareaRef = useRef<HTMLTextAreaElement>(null);
    const title = bulkNoteTitle(selectedCount, isSelectingAll);

    function setOpen(next: boolean) {
        setUncontrolledOpen(next);
        onOpenChange?.(next);
    }

    function apply(notes: string) {
        setOpen(false);
        onNotesChange(notes.trim() || null);
    }

    return (
        <PopoverOrDrawer
            asDrawer={drawer !== undefined}
            open={open}
            onOpenChange={setOpen}
            trigger={trigger}
            title={drawer?.title ?? title}
            description={drawer?.description}
            side="top"
            align="center"
            className="w-[340px]"
            initialFocus={textareaRef}
        >
            {/* Remounted on every opening, so the field starts empty. */}
            {open && (
                <BulkNoteForm
                    // The drawer's header already says what is selected.
                    title={drawer ? undefined : title}
                    textareaRef={textareaRef}
                    onApply={apply}
                />
            )}
        </PopoverOrDrawer>
    );
}

function BulkNoteForm({
    title,
    textareaRef,
    onApply,
}: {
    title?: string;
    textareaRef: RefObject<HTMLTextAreaElement | null>;
    onApply: (notes: string) => void;
}) {
    const [notes, setNotes] = useState('');
    const isClearing = notes.trim() === '';
    const applyHint = useShortcutHint('transaction-selection.apply-note');

    function submit(event?: FormEvent) {
        event?.preventDefault();
        onApply(notes);
    }

    // Enter writes a new line in the note, so ⌘⏎ applies it.
    useShortcut('transaction-selection.apply-note', () => submit());

    return (
        <form
            className="flex flex-col gap-3 p-3"
            data-testid="bulk-note-form"
            onSubmit={submit}
        >
            {title && (
                <span className="text-sm text-muted-foreground">{title}</span>
            )}
            <Textarea
                ref={textareaRef}
                aria-label={__('Note')}
                placeholder={__('Write a note...')}
                value={notes}
                onChange={(event) => setNotes(event.target.value)}
                rows={3}
                autoFocus
            />
            <p className="text-xs text-muted-foreground">
                {__(
                    'Replaces the note of every selected transaction. Leave it empty to remove their notes.',
                )}
            </p>
            <Button
                type="submit"
                variant={isClearing ? 'outline' : 'default'}
                className="h-12 w-full md:h-9"
                aria-keyshortcuts={applyHint?.ariaKeyShortcuts}
            >
                {isClearing ? __('Remove notes') : __('Apply')}
                <ShortcutKbd id="transaction-selection.apply-note" />
            </Button>
        </form>
    );
}
