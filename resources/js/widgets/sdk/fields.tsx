import { Input as AppInput } from '@/components/ui/input';
import { Label as AppLabel } from '@/components/ui/label';
import {
    SegmentedTabs,
    segmentedPanelProps,
} from '@/components/ui/segmented-tabs';
import {
    Select as AppSelect,
    SelectContent as AppSelectContent,
    SelectItem as AppSelectItem,
    SelectTrigger as AppSelectTrigger,
    SelectValue as AppSelectValue,
} from '@/components/ui/select';
import { Switch as AppSwitch } from '@/components/ui/switch';
import { cn } from '@/lib/utils';
import {
    createContext,
    useContext,
    useEffect,
    useId,
    useRef,
    useState,
    type ReactNode,
} from 'react';
import { useWidgetCallback } from './callbacks';
import { ariaLabelOf, classNameOf, oneOf, textOf } from './props';
import { useOpenWidgetGesture } from './user-gesture';
import { PortalBoundary, WidgetScope } from './widget-scope';

/**
 * Form controls for widgets. Every callback receives the new value (a string
 * or a boolean) and nothing else: no event, no element. A control is
 * controlled when the widget passes its value (`value`, `checked`) and keeps
 * its own state otherwise, starting from `defaultValue`/`defaultChecked`.
 */

/**
 * A value the widget controls when it passes one, or the control's own state
 * otherwise.
 */
function useControllable<T>(
    controlled: T | undefined,
    initial: T,
): [T, (next: T) => void] {
    const [own, setOwn] = useState(initial);

    return [controlled ?? own, setOwn];
}

/**
 * A text or number field. `onValueChange(value)` fires on every keystroke;
 * `onCommit(value)` once the user is done (Enter, or leaving the field) and
 * only when the value changed, which is where a widget saves it. Both receive
 * a string, also for `type="number"`: `Number(value)` reads it.
 */
export function Input({
    value,
    defaultValue,
    type,
    placeholder,
    disabled,
    min,
    max,
    step,
    onValueChange,
    onCommit,
    className,
    'aria-label': ariaLabel,
}: {
    value?: unknown;
    defaultValue?: unknown;
    type?: unknown;
    placeholder?: unknown;
    disabled?: unknown;
    min?: unknown;
    max?: unknown;
    step?: unknown;
    onValueChange?: unknown;
    onCommit?: unknown;
    className?: unknown;
    'aria-label'?: unknown;
}) {
    const call = useWidgetCallback();
    const openGesture = useOpenWidgetGesture();
    const [current, setCurrent] = useControllable(
        textOf(value),
        textOf(defaultValue) ?? '',
    );
    const committed = useRef(current);
    const inputType = oneOf(type, ['text', 'number']);

    const commit = () => {
        if (current !== committed.current) {
            committed.current = current;
            call(onCommit, current);
        }
    };

    // A field that unmounts with an edit pending (Escape closing its dialog)
    // gets no blur: commit it on the way out.
    const commitOnUnmount = useRef(commit);
    commitOnUnmount.current = commit;
    useEffect(() => () => commitOnUnmount.current(), []);

    return (
        <AppInput
            type={inputType}
            inputMode={inputType === 'number' ? 'decimal' : undefined}
            value={current}
            placeholder={textOf(placeholder)}
            disabled={disabled === true}
            min={textOf(min)}
            max={textOf(max)}
            step={textOf(step)}
            aria-label={ariaLabelOf(ariaLabel)}
            className={classNameOf(className)}
            onFocus={() => {
                committed.current = current;
            }}
            onChange={(event) => {
                const next = event.currentTarget.value;

                setCurrent(next);
                call(onValueChange, next);
            }}
            onBlur={(event) => {
                openGesture(event);
                commit();
            }}
            onKeyDown={(event) => {
                // Enter that confirms an IME composition is not the user's
                // commit. Escape commits before it closes the dialog around.
                if (
                    (event.key === 'Enter' || event.key === 'Escape') &&
                    !event.nativeEvent.isComposing
                ) {
                    openGesture(event);
                    commit();
                }
            }}
        />
    );
}

/**
 * A field's name. Wrap the control in it (`<Label>Rent <Input /></Label>`):
 * widgets have no ids to point a label at.
 */
export function Label({
    className,
    children,
}: {
    className?: unknown;
    children?: ReactNode;
}) {
    return <AppLabel className={classNameOf(className)}>{children}</AppLabel>;
}

/** An on/off switch; `onCheckedChange(checked)` receives the new state. */
export function Switch({
    checked,
    defaultChecked,
    onCheckedChange,
    disabled,
    className,
    'aria-label': ariaLabel,
}: {
    checked?: unknown;
    defaultChecked?: unknown;
    onCheckedChange?: unknown;
    disabled?: unknown;
    className?: unknown;
    'aria-label'?: unknown;
}) {
    const call = useWidgetCallback();
    const [isChecked, setChecked] = useControllable(
        typeof checked === 'boolean' ? checked : undefined,
        defaultChecked === true,
    );

    return (
        <AppSwitch
            checked={isChecked}
            disabled={disabled === true}
            aria-label={ariaLabelOf(ariaLabel)}
            className={classNameOf(className)}
            onCheckedChange={(next) => {
                setChecked(next);
                call(onCheckedChange, next);
            }}
        />
    );
}

/**
 * A pick-one list: `<Select value onValueChange placeholder>` with
 * `<SelectItem value>` children. `onValueChange(value)` receives the picked
 * item's value.
 */
export function Select({
    value,
    defaultValue,
    onValueChange,
    placeholder,
    disabled,
    className,
    'aria-label': ariaLabel,
    children,
}: {
    value?: unknown;
    defaultValue?: unknown;
    onValueChange?: unknown;
    placeholder?: unknown;
    disabled?: unknown;
    className?: unknown;
    'aria-label'?: unknown;
    children?: ReactNode;
}) {
    const call = useWidgetCallback();
    const openGesture = useOpenWidgetGesture();

    return (
        <AppSelect
            value={textOf(value)}
            defaultValue={textOf(defaultValue)}
            disabled={disabled === true}
            onValueChange={(next) => call(onValueChange, next)}
        >
            <AppSelectTrigger
                aria-label={ariaLabelOf(ariaLabel)}
                className={classNameOf(className)}
                // A closed select also picks by typeahead.
                onKeyDownCapture={openGesture}
            >
                <AppSelectValue placeholder={textOf(placeholder)} />
            </AppSelectTrigger>
            <PortalBoundary>
                <AppSelectContent
                    data-slot="widget-select"
                    // A mouse picks an item on pointerup, not on a click.
                    onPointerUpCapture={openGesture}
                    onKeyDownCapture={openGesture}
                >
                    <WidgetScope as="contents">{children}</WidgetScope>
                </AppSelectContent>
            </PortalBoundary>
        </AppSelect>
    );
}

export function SelectItem({
    value,
    disabled,
    className,
    children,
}: {
    value?: unknown;
    disabled?: unknown;
    className?: unknown;
    children?: ReactNode;
}) {
    const itemValue = textOf(value);

    // Radix throws on an empty value: that item could never be picked.
    if (itemValue === undefined || itemValue === '') {
        return null;
    }

    return (
        <AppSelectItem
            value={itemValue}
            disabled={disabled === true}
            className={classNameOf(className)}
        >
            {children}
        </AppSelectItem>
    );
}

interface TabsState {
    value: string;
    idPrefix: string;
}

const TabsContext = createContext<TabsState | null>(null);

interface Tab {
    value: string;
    label: string;
}

function tabsOf(value: unknown): Tab[] {
    if (!Array.isArray(value)) {
        return [];
    }

    return value.flatMap((tab: unknown) => {
        if (typeof tab !== 'object' || tab === null) {
            return [];
        }

        const tabValue = textOf((tab as Record<string, unknown>).value);
        const label = textOf((tab as Record<string, unknown>).label);

        return tabValue === undefined
            ? []
            : [{ value: tabValue, label: label ?? tabValue }];
    });
}

/**
 * The app's segmented tabs: `tabs` lists them (`[{ value, label }]`) and each
 * `<TabsContent value>` child shows while its tab is selected.
 * `onValueChange(value)` receives the selected tab's value.
 */
export function Tabs({
    tabs,
    value,
    defaultValue,
    onValueChange,
    className,
    'aria-label': ariaLabel,
    children,
}: {
    tabs?: unknown;
    value?: unknown;
    defaultValue?: unknown;
    onValueChange?: unknown;
    className?: unknown;
    'aria-label'?: unknown;
    children?: ReactNode;
}) {
    const call = useWidgetCallback();
    const openGesture = useOpenWidgetGesture();
    const idPrefix = useId();
    const list = tabsOf(tabs);
    const [selected, setSelected] = useControllable(
        textOf(value),
        textOf(defaultValue) ?? list[0]?.value ?? '',
    );

    return (
        <TabsContext.Provider value={{ value: selected, idPrefix }}>
            <div
                className={cn('flex flex-col gap-4', classNameOf(className))}
                // The arrow keys, Home and End select a tab without a click.
                onKeyDownCapture={openGesture}
            >
                <SegmentedTabs
                    idPrefix={idPrefix}
                    tabs={list}
                    value={selected}
                    aria-label={ariaLabelOf(ariaLabel)}
                    onValueChange={(next) => {
                        setSelected(next);
                        call(onValueChange, next);
                    }}
                />
                {children}
            </div>
        </TabsContext.Provider>
    );
}

export function TabsContent({
    value,
    className,
    children,
}: {
    value?: unknown;
    className?: unknown;
    children?: ReactNode;
}) {
    const tabs = useContext(TabsContext);
    const panelValue = textOf(value);

    if (
        tabs === null ||
        panelValue === undefined ||
        panelValue !== tabs.value
    ) {
        return null;
    }

    return (
        <div
            {...segmentedPanelProps(tabs.idPrefix, panelValue)}
            className={classNameOf(className)}
        >
            {children}
        </div>
    );
}
