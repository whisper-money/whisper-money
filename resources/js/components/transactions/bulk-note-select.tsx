import { ShortcutKbd } from '@/components/shortcuts/shortcut-kbd';
import {
    type PickerDrawer,
    PopoverOrDrawer,
} from '@/components/ui/adaptive-popover';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { useShortcut, useShortcutHint } from '@/hooks/use-shortcut';
import { bulkSelectionTitle } from '@/lib/bulk-selection-title';
import { __ } from '@/utils/i18n';
import {
    type FormEvent,
    type ReactElement,
    type RefObject,
    useRef,
    useState,
} from 'react';

interface BulkNoteSelectCommonProps {
    /** One note for every selected row, replacing theirs; null removes them. */
    onNotesChange: (notes: string | null) => void;
    selectedCount: number;
    /** Every row matching the filters is selected, not only the ticked ones. */
    isSelectingAll: boolean;
    /** A bulk edit is running: applying another would race it. */
    isUpdating?: boolean;
}

type BulkNoteSelectProps = BulkNoteSelectCommonProps &
    (
        | {
              trigger: ReactElement;
              /** Opens the form as a bottom drawer, as the phone's bar does. */
              drawer?: PickerDrawer;
              open?: never;
              onOpenChange?: never;
          }
        | {
              /**
               * No trigger: the caller opens it, as the phone's ⋯ menu does,
               * since a menu item unmounts with its menu. Only as a drawer,
               * which needs nothing to anchor to.
               */
              trigger?: never;
              drawer: PickerDrawer;
              open: boolean;
              onOpenChange: (open: boolean) => void;
          }
    );

/**
 * Writes one note on every selected row at once. It replaces the note each
 * row had; an empty note removes them.
 */
export function BulkNoteSelect({
    onNotesChange,
    selectedCount,
    isSelectingAll,
    isUpdating = false,
    trigger,
    drawer,
    open: controlledOpen,
    onOpenChange,
}: BulkNoteSelectProps) {
    const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
    const isControlled = controlledOpen !== undefined;
    const open = isControlled ? controlledOpen : uncontrolledOpen;
    const textareaRef = useRef<HTMLTextAreaElement>(null);
    const title = bulkSelectionTitle(selectedCount, isSelectingAll, {
        all: () => __('Note for every matching transaction'),
        one: () => __('Note for 1 transaction'),
        many: (count) => __('Note for :count transactions', { count }),
    });
    const clearLabel = bulkSelectionTitle(selectedCount, isSelectingAll, {
        all: () => __('Remove the notes of every matching transaction'),
        one: () => __('Remove the note of 1 transaction'),
        many: (count) =>
            __('Remove the notes of :count transactions', { count }),
    });

    function setOpen(next: boolean) {
        if (isControlled) {
            onOpenChange?.(next);
        } else {
            setUncontrolledOpen(next);
        }
    }

    function apply(notes: string) {
        setOpen(false);
        onNotesChange(notes.trim() || null);
    }

    return (
        <PopoverOrDrawer
            {...(trigger
                ? { asDrawer: drawer !== undefined, trigger }
                : { asDrawer: true as const })}
            open={open}
            onOpenChange={setOpen}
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
                    clearLabel={clearLabel}
                    isUpdating={isUpdating}
                    textareaRef={textareaRef}
                    onApply={apply}
                />
            )}
        </PopoverOrDrawer>
    );
}

function BulkNoteForm({
    title,
    clearLabel,
    isUpdating,
    textareaRef,
    onApply,
}: {
    title?: string;
    clearLabel: string;
    isUpdating: boolean;
    textareaRef: RefObject<HTMLTextAreaElement | null>;
    onApply: (notes: string) => void;
}) {
    const [notes, setNotes] = useState('');
    const isClearing = notes.trim() === '';
    const applyHint = useShortcutHint('transaction-selection.apply-note');

    function submit(event?: FormEvent) {
        event?.preventDefault();

        if (!isUpdating) {
            onApply(notes);
        }
    }

    // Enter writes a new line in the note, so ⌘⏎ applies it. Never to
    // remove every note: that takes a click on the button that says so.
    useShortcut('transaction-selection.apply-note', () => submit(), {
        enabled: !isClearing && !isUpdating,
    });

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
                // The clearing label names the count, which may take two lines.
                className="h-auto min-h-12 w-full py-2 whitespace-normal md:min-h-9"
                disabled={isUpdating}
                aria-keyshortcuts={
                    isClearing ? undefined : applyHint?.ariaKeyShortcuts
                }
            >
                {isClearing ? clearLabel : __('Apply')}
                {!isClearing && (
                    <ShortcutKbd id="transaction-selection.apply-note" />
                )}
            </Button>
        </form>
    );
}
