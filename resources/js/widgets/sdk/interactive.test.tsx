import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
    within,
} from '@testing-library/react';
import { Component, type ReactNode, useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { inspectOpenDialogs } from '../preview/render-mode';
import { type WidgetEnv, WidgetSdkProvider } from './context';
import { ForceDialogsOpen } from './dialog';
import * as sdk from './index';
import { type WidgetStateHost } from './state';

const env: WidgetEnv = {
    theme: 'light',
    width: '1/2',
    height: 'm',
    isCompact: false,
    privacyMode: false,
    currency: 'EUR',
    locale: 'es-ES',
};

function stubViewport({ phone }: { phone: boolean }) {
    vi.stubGlobal('matchMedia', (query: string) => ({
        matches: phone && query.includes('max-width'),
        media: query,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
    }));
}

class Boundary extends Component<
    { children: ReactNode },
    { error: Error | null }
> {
    state = { error: null as Error | null };

    static getDerivedStateFromError(error: Error) {
        return { error };
    }

    render() {
        return this.state.error ? (
            <p role="alert">{this.state.error.message}</p>
        ) : (
            this.props.children
        );
    }
}

/** Mounted like the runtime does: inside `.wm-widget` and the SDK context. */
function renderInWidget(
    children: ReactNode,
    state: WidgetStateHost = { values: {} },
) {
    return render(
        <div className="wm-widget" data-testid="widget">
            <Boundary>
                <WidgetSdkProvider
                    value={{
                        data: { name: 'Piso centro' },
                        env,
                        accounts: {},
                        categories: [],
                        labels: [],
                        state,
                    }}
                >
                    {children}
                </WidgetSdkProvider>
            </Boundary>
        </div>,
    );
}

function DataName() {
    return <span>{String(sdk.useWidgetData().name)}</span>;
}

beforeEach(() => stubViewport({ phone: false }));
afterEach(() => vi.unstubAllGlobals());

describe('<Dialog>', () => {
    function Detail({ onOpenChange }: { onOpenChange?: () => void }) {
        const [open, setOpen] = useState(false);

        return (
            <>
                <sdk.Button onClick={() => setOpen(true)}>More</sdk.Button>
                <sdk.Dialog
                    open={open}
                    onOpenChange={(next: boolean) => {
                        onOpenChange?.();
                        setOpen(next);
                    }}
                    title="Rent"
                    description="Last months"
                    size="lg"
                >
                    <p className="text-success">Inside</p>
                    <DataName />
                </sdk.Dialog>
            </>
        );
    }

    it('draws nothing while closed', () => {
        renderInWidget(<Detail />);

        expect(screen.queryByRole('dialog')).toBeNull();
        expect(screen.queryByText('Inside')).toBeNull();
    });

    it('portals its children into a .wm-widget scope, with the widget data', () => {
        renderInWidget(<Detail />);

        fireEvent.click(screen.getByRole('button', { name: 'More' }));

        const dialog = screen.getByRole('dialog', { name: 'Rent' });
        const inside = within(dialog).getByText('Inside');
        const scope = inside.closest('.wm-widget');

        expect(scope).not.toBeNull();
        expect(scope).toHaveAttribute('data-slot', 'widget-portal-scope');
        // Out of the widget's cell, in the page's portal.
        expect(screen.getByTestId('widget').contains(inside)).toBe(false);
        expect(within(dialog).getByText('Piso centro')).toBeInTheDocument();
        expect(within(dialog).getByText('Last months')).toBeInTheDocument();
        expect(dialog.className).toContain('sm:max-w-3xl');
    });

    it('closes through onOpenChange with false, never an event', () => {
        const onOpenChange = vi.fn();
        const Spy = () => {
            const [open, setOpen] = useState(true);

            return (
                <sdk.Dialog
                    open={open}
                    onOpenChange={(...args: unknown[]) => {
                        onOpenChange(...args);
                        setOpen(args[0] as boolean);
                    }}
                    title="Rent"
                >
                    Body
                </sdk.Dialog>
            );
        };

        renderInWidget(<Spy />);
        fireEvent.click(screen.getByRole('button', { name: 'Close' }));

        expect(onOpenChange).toHaveBeenCalledWith(false);
        expect(onOpenChange.mock.calls[0]).toHaveLength(1);
        expect(screen.queryByRole('dialog')).toBeNull();
    });

    it('lets the user close it even when the widget forgot onOpenChange', () => {
        renderInWidget(
            <sdk.Dialog open title="Stuck">
                Body
            </sdk.Dialog>,
        );

        fireEvent.click(screen.getByRole('button', { name: 'Close' }));

        expect(screen.queryByRole('dialog')).toBeNull();
    });

    it('never bubbles a click inside it to the widget element around it', () => {
        const onRowClick = vi.fn();

        renderInWidget(
            <div onClick={onRowClick}>
                <sdk.Dialog open title="Rent" onOpenChange={() => {}}>
                    <sdk.Button>Inside</sdk.Button>
                </sdk.Dialog>
            </div>,
        );

        fireEvent.click(screen.getByRole('button', { name: 'Inside' }));

        expect(onRowClick).not.toHaveBeenCalled();
    });

    it('never bubbles focus inside it to the widget element around it', () => {
        const onRowFocus = vi.fn();
        const onRowBlur = vi.fn();

        renderInWidget(
            <div onFocus={onRowFocus} onBlur={onRowBlur}>
                <sdk.Dialog open title="Rent" onOpenChange={() => {}}>
                    <sdk.Button>Inside</sdk.Button>
                </sdk.Dialog>
            </div>,
        );
        const inside = screen.getByRole('button', { name: 'Inside' });

        fireEvent.focus(inside);
        fireEvent.blur(inside);

        expect(onRowFocus).not.toHaveBeenCalled();
        expect(onRowBlur).not.toHaveBeenCalled();
    });

    it('is a bottom drawer on a phone', () => {
        stubViewport({ phone: true });
        renderInWidget(
            <sdk.Dialog open title="Rent" onOpenChange={() => {}}>
                <p>Inside</p>
            </sdk.Dialog>,
        );

        const dialog = screen.getByRole('dialog', { name: 'Rent' });

        expect(dialog).toHaveAttribute('data-vaul-drawer-direction', 'bottom');
        expect(
            within(dialog).getByText('Inside').closest('.wm-widget'),
        ).not.toBeNull();
    });
});

describe('<Dialog> forced open by render_widget (open_dialogs)', () => {
    beforeEach(() => {
        // jsdom lays nothing out and has no boxes for text.
        Range.prototype.getBoundingClientRect = () =>
            new DOMRect(0, 0, 100, 20);
    });

    function Detail({ onOpenChange }: { onOpenChange: () => void }) {
        const [open, setOpen] = useState(false);

        return (
            <>
                <p>Cell</p>
                <sdk.Dialog
                    open={open}
                    onOpenChange={(next: boolean) => {
                        onOpenChange();
                        setOpen(next);
                    }}
                    title="Rent"
                    size="lg"
                >
                    <DataName />
                </sdk.Dialog>
                <sdk.Dialog open={false} title="Settings" size="sm">
                    <p>Fields</p>
                </sdk.Dialog>
            </>
        );
    }

    it('draws every dialog open, whatever its open says, without telling the widget', () => {
        const onOpenChange = vi.fn();

        renderInWidget(
            <ForceDialogsOpen>
                <Detail onOpenChange={onOpenChange} />
            </ForceDialogsOpen>,
        );

        const rent = screen.getByRole('dialog', { name: 'Rent' });

        expect(within(rent).getByText('Piso centro')).toBeInTheDocument();
        expect(rent).toHaveAttribute('data-size', 'lg');
        expect(rent.className).toContain('sm:max-w-3xl');
        expect(
            screen.getByRole('dialog', { name: 'Settings' }),
        ).toHaveAttribute('data-size', 'sm');
        // No overlay over the cell, and nothing hidden from the page.
        expect(
            document.querySelector('[data-slot="dialog-overlay"]'),
        ).toBeNull();
        expect(screen.getByText('Cell')).toBeVisible();
        expect(
            screen.getByTestId('widget').closest('[aria-hidden]'),
        ).toBeNull();

        // Not closable either: forcing is the host's, not a user's.
        fireEvent.click(within(rent).getByRole('button', { name: 'Close' }));
        fireEvent.keyDown(rent, { key: 'Escape' });

        expect(
            screen.getByRole('dialog', { name: 'Rent' }),
        ).toBeInTheDocument();
        expect(onOpenChange).not.toHaveBeenCalled();
    });

    it('is the drawer on a phone', () => {
        stubViewport({ phone: true });
        renderInWidget(
            <ForceDialogsOpen>
                <Detail onOpenChange={() => {}} />
            </ForceDialogsOpen>,
        );

        // vaul's drawer is always modal: the second hides the first from
        // assistive tech, which render_widget lifts while it reads them.
        const drawers = screen.getAllByRole('dialog', { hidden: true });

        expect(drawers.map((drawer) => drawer.dataset.size)).toEqual([
            'lg',
            'sm',
        ]);
        drawers.forEach((drawer) =>
            expect(drawer).toHaveAttribute(
                'data-vaul-drawer-direction',
                'bottom',
            ),
        );
        expect(drawers[0]).toHaveAttribute('aria-hidden', 'true');
        expect(inspectOpenDialogs(10_000).map((dialog) => dialog.html)).toEqual(
            [expect.not.stringContaining(' aria-hidden='), expect.any(String)],
        );
        expect(drawers[0]).toHaveAttribute('aria-hidden', 'true');
    });

    it('is read by render_widget: title, size and markup of each', () => {
        renderInWidget(
            <ForceDialogsOpen>
                <Detail onOpenChange={() => {}} />
            </ForceDialogsOpen>,
        );

        const [rent, settings] = inspectOpenDialogs(10_000);

        expect(rent).toMatchObject({
            title: 'Rent',
            size: 'lg',
            truncated: false,
        });
        expect(rent.html).toContain('Piso centro');
        expect(settings).toMatchObject({ title: 'Settings', size: 'sm' });
        expect(settings.html).toContain('Fields');
        expect(settings.html).not.toContain('Piso centro');
    });
});

describe('<Input>', () => {
    it('hands the widget strings, and commits once on Enter or blur', () => {
        const onValueChange = vi.fn();
        const onCommit = vi.fn();

        renderInWidget(
            <sdk.Input
                type="number"
                defaultValue={1200}
                aria-label="Rent"
                onValueChange={onValueChange}
                onCommit={onCommit}
            />,
        );

        const input = screen.getByRole('spinbutton', { name: 'Rent' });

        fireEvent.focus(input);
        fireEvent.change(input, { target: { value: '1300' } });

        expect(onValueChange.mock.calls).toEqual([['1300']]);
        expect(onCommit).not.toHaveBeenCalled();

        fireEvent.keyDown(input, { key: 'Enter' });
        fireEvent.blur(input);

        expect(onCommit.mock.calls).toEqual([['1300']]);

        fireEvent.focus(input);
        fireEvent.blur(input);

        expect(onCommit).toHaveBeenCalledTimes(1);
    });

    it('commits a pending edit when it unmounts while focused', () => {
        const onCommit = vi.fn();
        const { unmount } = renderInWidget(
            <sdk.Input aria-label="Rent" onCommit={onCommit} />,
        );
        const input = screen.getByRole('textbox', { name: 'Rent' });

        fireEvent.focus(input);
        fireEvent.change(input, { target: { value: '900' } });
        unmount();

        expect(onCommit.mock.calls).toEqual([['900']]);
    });

    it('follows the value the widget controls', () => {
        function Controlled() {
            const [value, setValue] = useState('a');

            return (
                <>
                    <sdk.Input
                        aria-label="Name"
                        value={value}
                        onValueChange={setValue}
                    />
                    <span>Value: {value}</span>
                </>
            );
        }

        renderInWidget(<Controlled />);
        fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), {
            target: { value: 'ab' },
        });

        expect(screen.getByText('Value: ab')).toBeInTheDocument();
    });
});

describe('<Switch>', () => {
    it('hands the widget the new state, and rethrows what it throws', () => {
        vi.spyOn(console, 'error').mockImplementation(() => {});
        const onCheckedChange = vi.fn();

        const { unmount } = renderInWidget(
            <sdk.Label>
                Expected
                <sdk.Switch onCheckedChange={onCheckedChange} />
            </sdk.Label>,
        );

        fireEvent.click(screen.getByRole('switch', { name: 'Expected' }));

        expect(onCheckedChange.mock.calls).toEqual([[true]]);
        expect(screen.getByRole('switch')).toHaveAttribute(
            'aria-checked',
            'true',
        );
        unmount();

        renderInWidget(
            <sdk.Switch
                aria-label="Boom"
                onCheckedChange={() => {
                    throw new Error('boom');
                }}
            />,
        );
        fireEvent.click(screen.getByRole('switch', { name: 'Boom' }));

        expect(screen.getByRole('alert')).toHaveTextContent('boom');
    });
});

describe('<Tabs>', () => {
    it('shows the selected tab and hands the widget its value', () => {
        const onValueChange = vi.fn();

        renderInWidget(
            <sdk.Tabs
                tabs={[
                    { value: 'history', label: 'History' },
                    { value: 'settings', label: 'Settings' },
                    { label: 'No value' },
                ]}
                onValueChange={onValueChange}
            >
                <sdk.TabsContent value="history">Chart</sdk.TabsContent>
                <sdk.TabsContent value="settings">Form</sdk.TabsContent>
            </sdk.Tabs>,
        );

        expect(screen.getAllByRole('tab')).toHaveLength(2);
        expect(screen.getByRole('tabpanel')).toHaveTextContent('Chart');

        fireEvent.click(screen.getByRole('tab', { name: 'Settings' }));

        expect(onValueChange.mock.calls).toEqual([['settings']]);
        expect(screen.getByRole('tabpanel')).toHaveTextContent('Form');
    });
});

describe('<DropdownMenu>', () => {
    it('portals its items into a .wm-widget scope and calls onSelect with nothing', async () => {
        const onSelect = vi.fn();

        const onRowClick = vi.fn();

        renderInWidget(
            <div onClick={onRowClick}>
                <sdk.DropdownMenu>
                    <sdk.DropdownMenuTrigger aria-label="More options">
                        ...
                    </sdk.DropdownMenuTrigger>
                    <sdk.DropdownMenuContent>
                        <sdk.DropdownMenuLabel>
                            This month
                        </sdk.DropdownMenuLabel>
                        <sdk.DropdownMenuItem onSelect={onSelect}>
                            Mark as not expected
                        </sdk.DropdownMenuItem>
                    </sdk.DropdownMenuContent>
                </sdk.DropdownMenu>
            </div>,
        );

        fireEvent.keyDown(
            screen.getByRole('button', { name: 'More options' }),
            { key: 'Enter' },
        );

        const item = await screen.findByRole('menuitem', {
            name: 'Mark as not expected',
        });

        expect(item.closest('.wm-widget')).not.toBeNull();
        expect(screen.getByTestId('widget').contains(item)).toBe(false);

        act(() => item.click());

        expect(onSelect).toHaveBeenCalledTimes(1);
        expect(onSelect).toHaveBeenCalledWith();
        // The row the menu sits in never hears about the item.
        expect(onRowClick).not.toHaveBeenCalled();
        await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
    });
});

describe('a Dialog opened from a menu item', () => {
    it('keeps the focus in the dialog instead of the menu trigger', async () => {
        function RowMenu() {
            const [open, setOpen] = useState(false);

            return (
                <>
                    <sdk.DropdownMenu>
                        <sdk.DropdownMenuTrigger aria-label="Row menu">
                            ...
                        </sdk.DropdownMenuTrigger>
                        <sdk.DropdownMenuContent>
                            <sdk.DropdownMenuItem
                                onSelect={() => setOpen(true)}
                            >
                                See more
                            </sdk.DropdownMenuItem>
                        </sdk.DropdownMenuContent>
                    </sdk.DropdownMenu>
                    <sdk.Dialog
                        open={open}
                        onOpenChange={setOpen}
                        title="Detail"
                    >
                        <sdk.Input aria-label="Rent" />
                    </sdk.Dialog>
                </>
            );
        }

        renderInWidget(<RowMenu />);
        const trigger = screen.getByRole('button', { name: 'Row menu' });

        trigger.focus();
        fireEvent.keyDown(trigger, { key: 'Enter' });
        act(() => screen.getByRole('menuitem', { name: 'See more' }).click());

        const dialog = await screen.findByRole('dialog', { name: 'Detail' });

        await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
        expect(dialog.contains(document.activeElement)).toBe(true);
    });
});

/**
 * A finger on a touch screen: Radix waits for the click that follows a touch
 * pointerdown, on the document, before it treats it as outside a layer.
 */
function tap(element: Element) {
    const pointerDown = new Event('pointerdown', {
        bubbles: true,
        cancelable: true,
    });

    Object.defineProperty(pointerDown, 'pointerType', { value: 'touch' });
    fireEvent(element, pointerDown);
    fireEvent.click(element);
}

describe('a menu or popover opened inside a Dialog', () => {
    // vaul captures the pointer of a press on the drawer; jsdom has no capture.
    beforeEach(() => {
        Element.prototype.setPointerCapture ??= () => {};
        Element.prototype.releasePointerCapture ??= () => {};
    });

    function DetailWithMenus() {
        const [open, setOpen] = useState(true);

        return (
            <sdk.Dialog open={open} onOpenChange={setOpen} title="Rent">
                <sdk.DropdownMenu>
                    <sdk.DropdownMenuTrigger aria-label="Row menu">
                        ...
                    </sdk.DropdownMenuTrigger>
                    <sdk.DropdownMenuContent>
                        <sdk.DropdownMenuItem>
                            Mark as reviewed
                        </sdk.DropdownMenuItem>
                    </sdk.DropdownMenuContent>
                </sdk.DropdownMenu>
                <sdk.Popover>
                    <sdk.PopoverTrigger>Info</sdk.PopoverTrigger>
                    <sdk.PopoverContent>
                        <p>Details</p>
                    </sdk.PopoverContent>
                </sdk.Popover>
            </sdk.Dialog>
        );
    }

    /** Radix starts listening for outside taps a tick after it opens. */
    const nextTick = () =>
        act(() => new Promise((resolve) => setTimeout(resolve, 0)));

    it.each([
        ['a phone', true],
        ['a computer', false],
    ])(
        'closes the menu, and only the menu, on a tap outside it on %s',
        async (_, phone) => {
            stubViewport({ phone });
            renderInWidget(<DetailWithMenus />);
            const dialog = screen.getByRole('dialog', { name: 'Rent' });

            fireEvent.keyDown(
                within(dialog).getByRole('button', { name: 'Row menu' }),
                { key: 'Enter' },
            );
            await screen.findByRole('menu');
            await nextTick();

            tap(within(dialog).getByText('Rent'));

            await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
            expect(screen.getByRole('dialog', { name: 'Rent' })).toBeVisible();
        },
    );

    it('closes the popover, and only the popover, on a tap outside it', async () => {
        stubViewport({ phone: true });
        renderInWidget(<DetailWithMenus />);
        const dialog = screen.getByRole('dialog', { name: 'Rent' });

        fireEvent.click(within(dialog).getByRole('button', { name: 'Info' }));
        await screen.findByText('Details');
        await nextTick();

        tap(within(dialog).getByText('Rent'));

        await waitFor(() => expect(screen.queryByText('Details')).toBeNull());
        expect(screen.getByRole('dialog', { name: 'Rent' })).toBeVisible();
    });
});

describe('<Popover>', () => {
    it('opens its panel in a .wm-widget scope, controlled by the widget', () => {
        function Controlled() {
            const [open, setOpen] = useState(false);

            return (
                <sdk.Popover open={open} onOpenChange={setOpen}>
                    <sdk.PopoverTrigger>Info</sdk.PopoverTrigger>
                    <sdk.PopoverContent size="sm">
                        <p>Details</p>
                    </sdk.PopoverContent>
                </sdk.Popover>
            );
        }

        renderInWidget(<Controlled />);
        fireEvent.click(screen.getByRole('button', { name: 'Info' }));

        const details = screen.getByText('Details');

        expect(details.closest('.wm-widget')).not.toBeNull();
        expect(
            details.closest('[data-slot="widget-popover"]')?.className,
        ).toContain('w-56');
    });
});

describe('<Select>', () => {
    it('shows the picked item and never draws one without a value', () => {
        renderInWidget(
            <sdk.Select value="5" aria-label="Day" onValueChange={() => {}}>
                <sdk.SelectItem value="1">Day 1</sdk.SelectItem>
                <sdk.SelectItem value="5">Day 5</sdk.SelectItem>
                <sdk.SelectItem value="">Nothing</sdk.SelectItem>
            </sdk.Select>,
        );

        expect(screen.getByRole('combobox', { name: 'Day' })).toHaveTextContent(
            'Day 5',
        );
    });
});

describe('state writes from an SDK control', () => {
    function RentField() {
        const [rent, setRent] = sdk.useWidgetState('rent');

        return (
            <sdk.Input
                aria-label="Rent"
                defaultValue={String(rent)}
                onCommit={(value: string) => setRent(Number(value))}
            />
        );
    }

    it('saves nothing from an event the page dispatched itself', () => {
        vi.spyOn(console, 'warn').mockImplementation(() => {});
        const write = vi.fn(() => true);

        renderInWidget(<RentField />, { values: { rent: 1200 }, write });
        const input = screen.getByRole('textbox', { name: 'Rent' });

        // jsdom's events are untrusted, like a script's `el.blur()`.
        fireEvent.focus(input);
        fireEvent.change(input, { target: { value: '1300' } });
        fireEvent.blur(input);
        fireEvent.keyDown(input, { key: 'Enter' });

        expect(write).not.toHaveBeenCalled();
    });
});
