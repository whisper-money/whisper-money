import { FORBIDDEN_PROPERTY_NAMES } from './allowlist';
import type { ComponentProps } from './component-props';

/**
 * The contract of `@whisper-money/widget-sdk`, as the validator enforces it.
 * The SDK itself is built in T8, which must export exactly these names with
 * these props: a widget that passes validation imports nothing else.
 *
 * Values (hooks and helpers):
 * - `useWidgetData()`: the data the manifest declared, keyed by its names.
 * - `useWidgetEnv()`: `{ theme, width, height, isCompact, privacyMode, currency, locale }`.
 * - `formatMoney(minorUnits, currency, options?)`: amounts arrive in minor units.
 * - `get(obj, key)`: computed-key access; only own properties, GET_FORBIDDEN_KEYS rejected.
 * - `cn(...classes)`: joins literal classes (the validator reads its arguments).
 * - `wm`: `{ download(filename, content), open(destination) }`, from a user action
 *   only: `download` hands data to the user as a CSV, `open` takes them to an
 *   account, a budget or the transactions list with any of its filters
 *   (never a URL; see OpenTransactionsFilters in sdk/open.ts), or opens the
 *   app's new-transaction dialog or importer over the dashboard, optionally
 *   on an account (`{ newTransaction: { accountId? } }`, `{ import: { accountId? } }`).
 * - `useWidgetState(key)`: `[value, setValue]` for a state key the manifest
 *   declares, kept with the widget; `setValue` saves from a user action only.
 * - `useLazyWidgetData(name)`: `{ status, data, error?, load(params?) }` for a
 *   data call the manifest marks `lazy`; the host reads it through the
 *   gateway when `load` is called, with `params` over the manifest's own.
 */
export const SDK_VALUES: ReadonlySet<string> = new Set([
    'useWidgetData',
    'useWidgetEnv',
    'formatMoney',
    'get',
    'cn',
    'wm',
    'useWidgetState',
    'useLazyWidgetData',
]);

/**
 * Keys `get(obj, key)` must reject at runtime (and the validator rejects when
 * the key is a literal): every forbidden property name except `target`. Widgets
 * never receive events (handlers take no parameters, Recharts handlers are not
 * allowed) and `get` only reads own properties, so `get(obj, 'target')` is the
 * documented way to read data fields called `target`, like
 * SavingsGoalResource's `progress.target`. Dot and bracket access stay
 * forbidden for all of them.
 */
export const GET_FORBIDDEN_KEYS: ReadonlySet<string> = new Set(
    [...FORBIDDEN_PROPERTY_NAMES].filter((name) => name !== 'target'),
);

const KEY_AND_CLASS = { key: 'value', className: 'className' } as const;

/** The button that opens a dropdown menu or a popover. */
const OVERLAY_TRIGGER: ComponentProps = {
    ...KEY_AND_CLASS,
    variant: 'value',
    size: 'value',
    disabled: 'value',
};

/**
 * SDK components and their closed list of props. UI primitives carry our
 * design tokens for light and dark mode.
 */
export const SDK_COMPONENTS: Readonly<Record<string, ComponentProps>> = {
    /** An amount in minor units, blurred while privacy mode is on. */
    Amount: {
        ...KEY_AND_CLASS,
        amount: 'value',
        currency: 'value',
        showSign: 'value',
        compact: 'value',
    },
    /** The bank logo of an account, falling back to the account type icon. */
    BankLogo: { ...KEY_AND_CLASS, accountId: 'value', size: 'value' },
    /** Recharts tooltip with our styling; replaces `<Tooltip content>`. */
    ChartTooltip: {
        key: 'value',
        valueFormatter: 'formatter',
        labelFormatter: 'formatter',
        hideLabel: 'value',
        indicator: 'value',
        cursor: 'boolean',
    },
    Card: KEY_AND_CLASS,
    CardHeader: KEY_AND_CLASS,
    CardTitle: KEY_AND_CLASS,
    CardDescription: KEY_AND_CLASS,
    CardContent: KEY_AND_CLASS,
    CardFooter: KEY_AND_CLASS,
    Badge: { ...KEY_AND_CLASS, variant: 'value' },
    Button: {
        ...KEY_AND_CLASS,
        variant: 'value',
        size: 'value',
        disabled: 'value',
        onClick: 'handler',
    },
    Table: KEY_AND_CLASS,
    TableHeader: KEY_AND_CLASS,
    TableBody: KEY_AND_CLASS,
    TableFooter: KEY_AND_CLASS,
    TableRow: KEY_AND_CLASS,
    TableHead: { ...KEY_AND_CLASS, colSpan: 'value' },
    TableCell: { ...KEY_AND_CLASS, colSpan: 'value' },
    Progress: { ...KEY_AND_CLASS, value: 'value' },
    Separator: { ...KEY_AND_CLASS, orientation: 'value' },
    Skeleton: KEY_AND_CLASS,
    EmptyState: { ...KEY_AND_CLASS, title: 'text', description: 'text' },
    /**
     * Interactive primitives. Every callback is a `callback` prop: the SDK
     * calls it with the new value (a string or a boolean), never an event.
     * Dialog is controlled (`open` + `onOpenChange`), a drawer on a phone,
     * its children drawn in a portal inside a `.wm-widget` scope.
     */
    Dialog: {
        key: 'value',
        className: 'className',
        open: 'value',
        onOpenChange: 'callback',
        title: 'text',
        description: 'text',
        size: 'value',
    },
    Label: KEY_AND_CLASS,
    Input: {
        ...KEY_AND_CLASS,
        value: 'value',
        defaultValue: 'value',
        type: 'value',
        placeholder: 'text',
        disabled: 'value',
        min: 'value',
        max: 'value',
        step: 'value',
        onValueChange: 'callback',
        onCommit: 'callback',
    },
    Switch: {
        ...KEY_AND_CLASS,
        checked: 'value',
        defaultChecked: 'value',
        onCheckedChange: 'callback',
        disabled: 'value',
    },
    Select: {
        ...KEY_AND_CLASS,
        value: 'value',
        defaultValue: 'value',
        onValueChange: 'callback',
        placeholder: 'text',
        disabled: 'value',
    },
    SelectItem: { ...KEY_AND_CLASS, value: 'value', disabled: 'value' },
    Tabs: {
        ...KEY_AND_CLASS,
        tabs: 'value',
        value: 'value',
        defaultValue: 'value',
        onValueChange: 'callback',
    },
    TabsContent: { ...KEY_AND_CLASS, value: 'value' },
    DropdownMenu: { key: 'value', open: 'value', onOpenChange: 'callback' },
    DropdownMenuTrigger: OVERLAY_TRIGGER,
    DropdownMenuContent: { key: 'value', align: 'value', side: 'value' },
    DropdownMenuItem: {
        ...KEY_AND_CLASS,
        onSelect: 'handler',
        variant: 'value',
        disabled: 'value',
    },
    DropdownMenuLabel: KEY_AND_CLASS,
    DropdownMenuSeparator: { key: 'value' },
    Popover: { key: 'value', open: 'value', onOpenChange: 'callback' },
    PopoverTrigger: OVERLAY_TRIGGER,
    PopoverContent: {
        ...KEY_AND_CLASS,
        size: 'value',
        align: 'value',
        side: 'value',
    },
    /**
     * The app's own transaction list (newest first, a band per day with its
     * total), drawn from the rows of `GET /transactions`. Its `description`
     * and `badge` formatters receive one row and return a string.
     */
    TransactionList: {
        ...KEY_AND_CLASS,
        transactions: 'value',
        hide: 'value',
        limit: 'value',
        description: 'formatter',
        badge: 'formatter',
        hiddenLabelId: 'value',
        showDayTotals: 'value',
        emptyTitle: 'text',
        emptyDescription: 'text',
        readOnly: 'value',
    },
};
