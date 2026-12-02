import { store } from '@/actions/App/Http/Controllers/Settings/LabelController';
import {
    labelComboboxOptions,
    normalizeLabelComboboxState,
} from '@/components/shared/label-combobox-state';
import { LabelIcon } from '@/components/shared/label-icon';
import {
    PopoverOrDrawer,
    type PickerDrawer,
} from '@/components/ui/adaptive-popover';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
    Command,
    CommandEmpty,
    CommandInput,
    CommandItem,
    CommandList,
} from '@/components/ui/command';
import { getCsrfToken } from '@/lib/csrf';
import { cn } from '@/lib/utils';
import {
    getLabelColorClasses,
    isArchivedLabel,
    LABEL_COLORS,
    type Label,
    type LabelColor,
} from '@/types/label';
import { __ } from '@/utils/i18n';
import { Archive, Check, ChevronsUpDown, Plus, X } from 'lucide-react';
import { useMemo, useRef, useState, type ReactElement } from 'react';

/** Kept outside the component: react-hooks' purity rule rejects Math.random() in its body. */
function pickRandomLabelColor(): LabelColor {
    return LABEL_COLORS[Math.floor(Math.random() * LABEL_COLORS.length)];
}

interface LabelComboboxProps {
    value?: string[] | null;
    onValueChange: (value: string[]) => void;
    labels?: Label[] | null;
    disabled?: boolean;
    placeholder?: string;
    triggerClassName?: string;
    allowCreate?: boolean;
    allowRemoveAll?: boolean;
    onLabelCreated?: (label: Label) => void;
    /**
     * Replaces the default trigger button. It must forward its ref and props,
     * and handles `disabled` itself: the prop only reaches the default one.
     */
    trigger?: ReactElement;
    /** Opens as a bottom drawer with this header instead of a popover. */
    drawer?: PickerDrawer;
}

export function LabelCombobox({
    value,
    onValueChange,
    labels = [],
    disabled = false,
    placeholder = 'Add labels...',
    triggerClassName,
    allowCreate = true,
    allowRemoveAll = false,
    onLabelCreated,
    trigger,
    drawer,
}: LabelComboboxProps) {
    const [open, setOpen] = useState(false);
    const [inputValue, setInputValue] = useState('');
    const [isCreating, setIsCreating] = useState(false);
    const [createdLabels, setCreatedLabels] = useState<Label[]>([]);
    const searchRef = useRef<HTMLInputElement>(null);

    const mergedLabels = useMemo(() => {
        const labelsById = new Map<string, Label>();

        for (const label of [...(labels ?? []), ...createdLabels]) {
            labelsById.set(label.id, label);
        }

        return Array.from(labelsById.values());
    }, [labels, createdLabels]);

    const { value: safeValue, labels: safeLabels } =
        normalizeLabelComboboxState(value, mergedLabels);

    const { selectedLabels, options, exactMatch, archivedMatch, nameTaken } =
        labelComboboxOptions(safeValue, safeLabels, inputValue);

    const handleSelect = (labelId: string) => {
        if (safeValue.includes(labelId)) {
            onValueChange(safeValue.filter((id) => id !== labelId));
        } else {
            onValueChange([...safeValue, labelId]);
        }
    };

    const handleRemove = (labelId: string, e: React.MouseEvent) => {
        e.stopPropagation();
        onValueChange(safeValue.filter((id) => id !== labelId));
    };

    const handleCreate = async () => {
        if (!inputValue.trim() || isCreating) return;

        if (exactMatch) {
            handleSelect(exactMatch.id);
            setInputValue('');
            return;
        }

        // An archived label already holds the name: it can't be picked nor
        // created again, and the list says why.
        if (nameTaken) {
            return;
        }

        setIsCreating(true);
        try {
            const randomColor = pickRandomLabelColor();

            const response = await fetch(store.url(), {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json',
                    'X-XSRF-TOKEN': getCsrfToken(),
                    Accept: 'application/json',
                },
                body: JSON.stringify({
                    name: inputValue.trim(),
                    color: randomColor,
                }),
            });

            if (!response.ok) {
                throw new Error('Failed to create label');
            }

            const data = await response.json();
            const newLabel = data.data || data;

            if (newLabel) {
                setCreatedLabels((previousLabels) => {
                    const existingLabelIndex = previousLabels.findIndex(
                        (label) => label.id === newLabel.id,
                    );

                    if (existingLabelIndex === -1) {
                        return [...previousLabels, newLabel];
                    }

                    return previousLabels.map((label) =>
                        label.id === newLabel.id ? newLabel : label,
                    );
                });
                onValueChange([...safeValue, newLabel.id]);
                setInputValue('');
                onLabelCreated?.(newLabel);
            }
        } catch (error) {
            console.error('Failed to create label:', error);
        } finally {
            setIsCreating(false);
        }
    };

    const showCreateOption = allowCreate && inputValue.trim() && !nameTaken;

    return (
        <PopoverOrDrawer
            asDrawer={drawer !== undefined}
            title={drawer?.title ?? placeholder}
            description={drawer?.description}
            modal
            open={open}
            onOpenChange={setOpen}
            align="start"
            className="w-[300px]"
            drawerLayout="picker"
            initialFocus={searchRef}
            trigger={
                trigger ?? (
                    <Button
                        variant="outline"
                        role="combobox"
                        aria-expanded={open}
                        className={cn(
                            'min-h-10 w-full justify-between',
                            triggerClassName,
                        )}
                        disabled={disabled}
                        data-testid="label-combobox-trigger"
                        onClick={(e) => e.stopPropagation()}
                    >
                        {selectedLabels.length > 0 ? (
                            <div className="flex flex-wrap gap-1">
                                {selectedLabels.map((label) => {
                                    const colorClasses = getLabelColorClasses(
                                        label.color,
                                    );
                                    return (
                                        <Badge
                                            key={label.id}
                                            className={cn(
                                                'gap-1 px-2 py-0.5',
                                                colorClasses.bg,
                                                colorClasses.text,
                                                isArchivedLabel(label) &&
                                                    'opacity-60',
                                            )}
                                            title={
                                                isArchivedLabel(label)
                                                    ? __(
                                                          'Archived: once removed, it cannot be added again.',
                                                      )
                                                    : undefined
                                            }
                                        >
                                            <LabelIcon
                                                label={label}
                                                className="h-3 w-3"
                                            />
                                            {label.name}
                                            <span
                                                role="button"
                                                tabIndex={0}
                                                onClick={(e) =>
                                                    handleRemove(label.id, e)
                                                }
                                                onKeyDown={(e) => {
                                                    if (
                                                        e.key === 'Enter' ||
                                                        e.key === ' '
                                                    ) {
                                                        handleRemove(
                                                            label.id,
                                                            e as unknown as React.MouseEvent,
                                                        );
                                                    }
                                                }}
                                                className="ml-0.5 cursor-pointer rounded-full hover:bg-black/10"
                                            >
                                                <X className="h-3 w-3" />
                                            </span>
                                        </Badge>
                                    );
                                })}
                            </div>
                        ) : (
                            <span className="text-muted-foreground">
                                {placeholder}
                            </span>
                        )}
                        <ChevronsUpDown className="ml-2 h-4 w-4 shrink-0 opacity-50" />
                    </Button>
                )
            }
        >
            <Command shouldFilter={false}>
                <CommandInput
                    ref={searchRef}
                    placeholder={__('Search or create labels...')}
                    value={inputValue}
                    onValueChange={setInputValue}
                    onClear={drawer ? () => setInputValue('') : undefined}
                />

                <CommandList>
                    {options.length === 0 &&
                        !showCreateOption &&
                        !archivedMatch && (
                            <CommandEmpty>
                                {__('No labels found.')}
                            </CommandEmpty>
                        )}
                    {allowRemoveAll && (
                        <CommandItem
                            onSelect={() => {
                                onValueChange([]);
                                setOpen(false);
                            }}
                            className="gap-2"
                        >
                            <X className="h-4 w-4" />
                            {__('Remove all labels')}
                        </CommandItem>
                    )}
                    {showCreateOption && (
                        <CommandItem
                            onSelect={handleCreate}
                            disabled={isCreating}
                            className="gap-2"
                            data-testid="label-create-option"
                        >
                            <Plus className="h-4 w-4" />
                            {isCreating
                                ? 'Creating...'
                                : `Create "${inputValue.trim()}"`}
                        </CommandItem>
                    )}
                    {archivedMatch && (
                        <CommandItem
                            disabled
                            value="archived-label-hint"
                            className="text-muted-foreground"
                            data-testid="label-archived-hint"
                        >
                            <Archive className="h-4 w-4" />
                            {__(
                                'The label “:name” is archived. Unarchive it in Categorization → Labels to use it.',
                                { name: archivedMatch.name },
                            )}
                        </CommandItem>
                    )}
                    {options.map((label) => {
                        const colorClasses = getLabelColorClasses(label.color);
                        const isSelected = safeValue.includes(label.id);
                        return (
                            <CommandItem
                                key={label.id}
                                value={label.name}
                                onSelect={() => handleSelect(label.id)}
                                data-testid="label-option"
                                data-label-name={label.name}
                            >
                                <div className="flex items-center gap-2">
                                    <div
                                        className={cn(
                                            'flex h-5 w-5 items-center justify-center rounded-full',
                                            colorClasses.bg,
                                        )}
                                    >
                                        <LabelIcon
                                            label={label}
                                            className={cn(
                                                'h-3 w-3',
                                                colorClasses.text,
                                            )}
                                        />
                                    </div>
                                    <span className="truncate">
                                        {label.name}
                                    </span>
                                </div>
                                <Check
                                    className={cn(
                                        'ml-auto h-4 w-4',
                                        isSelected
                                            ? 'opacity-100'
                                            : 'opacity-0',
                                    )}
                                />
                            </CommandItem>
                        );
                    })}
                </CommandList>
            </Command>
        </PopoverOrDrawer>
    );
}

export function LabelBadge({ label }: { label: Label }) {
    const colorClasses = getLabelColorClasses(label.color);
    return (
        <Badge
            className={cn(
                'gap-1 px-2 py-0.5',
                colorClasses.bg,
                colorClasses.text,
            )}
        >
            <LabelIcon label={label} className="h-3 w-3" />
            {label.name}
        </Badge>
    );
}

export function LabelBadges({
    labels,
    max = 3,
}: {
    labels: Label[];
    max?: number;
}) {
    if (!labels || labels.length === 0) return null;

    const displayLabels = labels.slice(0, max);
    const remainingCount = labels.length - max;

    return (
        <div className="flex flex-wrap gap-1">
            {displayLabels.map((label) => (
                <LabelBadge key={label.id} label={label} />
            ))}
            {remainingCount > 0 && (
                <Badge variant="outline" className="px-2 py-0.5">
                    +{remainingCount}
                </Badge>
            )}
        </div>
    );
}
