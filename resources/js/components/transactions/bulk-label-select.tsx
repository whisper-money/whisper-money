import { LabelCombobox } from '@/components/shared/label-combobox';
import { type PickerDrawer } from '@/components/ui/adaptive-popover';
import { type Label } from '@/types/label';
import { __ } from '@/utils/i18n';
import { type ReactElement } from 'react';

interface BulkLabelSelectProps {
    labels: Label[];
    /** Gets the label just picked, or none for "Remove all labels". */
    onLabelsChange: (labelIds: string[]) => void;
    onLabelCreated?: (label: Label) => void;
    disabled?: boolean;
    /** A custom trigger, e.g. a button of the bulk actions bar. */
    trigger?: ReactElement;
    /** Opens the picker as a bottom drawer, as the phone's bar does. */
    drawer?: PickerDrawer;
}

export function BulkLabelSelect({
    labels,
    onLabelsChange,
    onLabelCreated,
    disabled = false,
    trigger,
    drawer,
}: BulkLabelSelectProps) {
    return (
        <LabelCombobox
            // Always empty: each pick is applied at once. Remembering picks
            // would turn picking one again into unticking it, an empty set
            // that removes every label.
            value={[]}
            onValueChange={onLabelsChange}
            labels={labels}
            disabled={disabled}
            trigger={trigger}
            drawer={drawer}
            placeholder={__('Add labels')}
            triggerClassName="h-9 w-[180px] min-h-9"
            allowCreate={true}
            allowRemoveAll={true}
            onLabelCreated={onLabelCreated}
        />
    );
}
