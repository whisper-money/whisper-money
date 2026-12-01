import { cn } from '@/lib/utils';
import { type KeyboardEvent, type ReactNode, useRef } from 'react';

export interface SegmentedTab<Value extends string> {
    value: Value;
    label: ReactNode;
    /** Shown after the label: a dot for unsaved changes, an error mark… */
    marker?: ReactNode;
}

interface SegmentedTabsProps<Value extends string> {
    /** Prefixes the tab and panel ids, so two sets on a page never clash. */
    idPrefix: string;
    tabs: SegmentedTab<Value>[];
    value: Value;
    onValueChange: (value: Value) => void;
    'aria-label'?: string;
    className?: string;
}

export function segmentedTabId(idPrefix: string, value: string): string {
    return `${idPrefix}-tab-${value}`;
}

export function segmentedPanelId(idPrefix: string, value: string): string {
    return `${idPrefix}-panel-${value}`;
}

/**
 * Props for the panel a tab controls, so the pair is announced together.
 */
export function segmentedPanelProps(idPrefix: string, value: string) {
    return {
        role: 'tabpanel' as const,
        id: segmentedPanelId(idPrefix, value),
        'aria-labelledby': segmentedTabId(idPrefix, value),
        tabIndex: 0,
    };
}

/**
 * A segmented control that behaves as a WAI-ARIA tablist: one tab in the tab
 * order, arrow keys, Home and End move between tabs and select them.
 */
export function SegmentedTabs<Value extends string>({
    idPrefix,
    tabs,
    value,
    onValueChange,
    className,
    ...props
}: SegmentedTabsProps<Value>) {
    const tabRefs = useRef(new Map<Value, HTMLButtonElement>());

    function select(index: number) {
        const tab = tabs[(index + tabs.length) % tabs.length];
        onValueChange(tab.value);
        tabRefs.current.get(tab.value)?.focus();
    }

    function handleKeyDown(event: KeyboardEvent<HTMLDivElement>) {
        const current = tabs.findIndex((tab) => tab.value === value);
        const moves: Record<string, () => void> = {
            ArrowRight: () => select(current + 1),
            ArrowLeft: () => select(current - 1),
            Home: () => select(0),
            End: () => select(tabs.length - 1),
        };
        const move = moves[event.key];

        if (move) {
            event.preventDefault();
            move();
        }
    }

    return (
        <div
            role="tablist"
            aria-label={props['aria-label']}
            onKeyDown={handleKeyDown}
            className={cn('flex gap-0.5 rounded-lg bg-muted p-[3px]', className)}
        >
            {tabs.map((tab) => {
                const selected = tab.value === value;

                return (
                    <button
                        key={tab.value}
                        ref={(element) => {
                            if (element) {
                                tabRefs.current.set(tab.value, element);
                            } else {
                                tabRefs.current.delete(tab.value);
                            }
                        }}
                        type="button"
                        role="tab"
                        id={segmentedTabId(idPrefix, tab.value)}
                        aria-selected={selected}
                        aria-controls={segmentedPanelId(idPrefix, tab.value)}
                        tabIndex={selected ? 0 : -1}
                        onClick={() => onValueChange(tab.value)}
                        className={cn(
                            'inline-flex h-8 min-w-0 flex-1 items-center justify-center gap-1.5 rounded-md px-2 text-sm font-medium text-muted-foreground transition-[color,box-shadow] outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 max-md:h-9',
                            selected &&
                                'bg-background text-foreground shadow-sm dark:bg-input/50',
                        )}
                    >
                        <span className="truncate">{tab.label}</span>
                        {tab.marker}
                    </button>
                );
            })}
        </div>
    );
}
