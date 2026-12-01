<?php

namespace App\Services\Widgets;

use App\Enums\WidgetFrame;
use App\Enums\WidgetHeight;
use App\Enums\WidgetWidth;
use App\Models\Dashboard;
use App\Models\WidgetDefinition;
use App\Models\WidgetRevision;
use App\Services\Widgets\Gateway\DashboardVariables;
use App\Services\Widgets\Gateway\Endpoint;
use App\Services\Widgets\Gateway\EndpointRegistry;

/**
 * Everything an agent needs to write a widget that passes on the first try,
 * read from the same sources the save checks against: the validator's closed
 * lists (widget-sdk-reference.json, kept in step by a test), the precompiled widget
 * classes, the gateway's endpoint registry and the manifest's sizes and
 * variables. get_widget_sdk hands it over as is.
 */
class WidgetSdkReference
{
    private const string LISTS = 'resources/js/widgets/widget-sdk-reference.json';

    private const string CLASSES = 'resources/js/widgets/widget-classes.json';

    /**
     * The first rule, and the start of the widget paragraph of the server
     * instructions: agents forget the phone unless it comes first.
     */
    private const string MobileFirstRule = 'Every widget is drawn twice: in its cell of the desktop grid (1/3, 1/2 or 1/1 of a row) and on a phone, one column '.WidgetRenderer::PHONE_CELL_WIDTH.'px wide on a typical phone (narrower on small ones) where useWidgetEnv().isCompact is true (also true at 1/3). Design for both from the start: lay it out for the phone\'s narrow column and widen it with container variants (@sm:, @md:, @xl:…, see classes.container_variants), never viewport ones; let rows wrap or stack (flex-wrap, flex-col, then @xl:flex-row), give no element a fixed width or min-width wider than the phone\'s cell, and show less where isCompact is true. responsive_example is the pattern. render_widget draws both: review each.';

    /**
     * How a widget must be written, beyond what the lists say. The server
     * instructions point here.
     */
    private const array Rules = [
        self::MobileFirstRule,
        'Write every visible text in the language the user is talking to you in. There is no i18n.',
        'Amounts arrive as integers in the minor units of their currency (100 per EUR or USD, 1 per JPY or CLP, 1000 per KWD); read each row\'s currency, never assume cents. Render every amount with <Amount amount currency /> from the SDK, which formats it and blurs it in privacy mode; use formatMoney only where a component cannot go (chart ticks, tooltips) and hide those figures when useWidgetEnv().privacyMode is true.',
        'Look right in light and dark mode: use theme tokens (text-muted-foreground, bg-card, border) or pair every color with its dark: variant. useWidgetEnv().theme says which one is on.',
        'Fill the cell (h-full) and let ResponsiveContainer size charts. At m or l the cell has a fixed height on the desktop grid and clips what does not fit, so fit the content to it (cap a list to its top items); on a phone it grows with the widget, never below that height. At a the cell takes the height of the content, everywhere. Do not pin the widget to a fixed height or wrap it all in an inner scroll to fit.',
        'Pick the height by what the widget draws. a (auto) is for content with a height of its own: a row of KPI tiles, a few lines of text, a short list; it leaves no empty space under them. A chart has no height of its own (ResponsiveContainer takes the cell\'s), so a chart, or a widget whose main part is one, needs m or l, never a. On a wider dashboard every widget in a row is as tall as the tallest one, so an a widget beside an m one is at least 16rem tall.',
        'No network, no links and no browser APIs: the data comes only from the manifest, through useWidgetData() (and useLazyWidgetData() for the calls it marks lazy), and the environment from useWidgetEnv(). Two SDK calls lead out of the widget, and both only work from a user action on the widget (an onClick on a <Button>, a row or any element, or an SDK control\'s callback such as an <Input> committed, a <Select> picked or a <DropdownMenuItem> chosen; called from render, an effect or a timer they do nothing): wm.download(filename, content) hands data to the user as a CSV, and wm.open(destination) takes the user to one of the app\'s pages or opens one of its dialogs.',
        'wm.open(destination) takes exactly one of: { account: accountId } (the account\'s page), { budget: budgetId } (the budget\'s page), { newTransaction: { accountId? } } (the app\'s new-transaction dialog, over the dashboard), { import: { accountId? } } (the app\'s importer drawer, over the dashboard), or { transactions: { categoryIds, categoryTypes, accountIds, labelIds, dateFrom, dateTo, cashflowBlock, amountMin, amountMax, currency, creditorName, debtorName, categorySource, search } } (the transactions list with those filters active, each optional and combinable; categoryIds and labelIds widen each other, a row in one of the categories or with one of the labels, as on the page, while every other filter narrows the list). ids are lists of the ids the API answers, "uncategorized" stands for transactions without a category; categoryTypes is a list of "income", "expense", "transfer", "savings", "investment"; dates are YYYY-MM-DD; cashflowBlock is one of "fixed", "variable", "general", "saved", "invested" (the rows behind that block of the cashflow screen) and needs both dateFrom and dateTo, or nothing opens; amountMin and amountMax are signed integers in minor units like every amount (expenses are negative: { amountMin: -5000, amountMax: 0, currency: \'EUR\' } is spending up to 50 €) and need currency, the code of the currency they are written in, since the list compares the same figure against each transaction in its own currency; creditorName and debtorName match part of the name (up to 255 characters), search up to 200; categorySource: "ai" keeps only what the AI categorized. A category has no page of its own: link it as { transactions: { categoryIds: [categoryId] } }; a block of the cashflow screen as { transactions: { cashflowBlock: \'fixed\', dateFrom: \'2026-11-01\', dateTo: \'2026-11-30\' } }. Never a URL. Take the ids from useWidgetData(), never a name. Prefer a <Button variant="ghost"> (keyboard and screen reader users reach it), e.g. <Button variant="ghost" size="sm" onClick={() => wm.open({ budget: budget.id })}>{budget.name}</Button>; a whole row (<li onClick>) also works, with a cursor-pointer and a hover state so the user sees it is clickable, but never put one clickable thing inside another. The two dialogs are the app\'s own: they only fill in, and nothing is saved or imported until the user confirms there; once they do, the dashboard reloads and the widget gets fresh data. accountId is optional and starts the dialog on that account, e.g. a "+" next to a cash account is <Button variant="ghost" size="sm" onClick={() => wm.open({ newTransaction: { accountId: account.id } })}>+ Add</Button>, an "Import" on a card is wm.open({ import: { accountId: card.id } }); an account the user cannot file transactions in (an investment or archived account, or an id that is not theirs) is ignored and the dialog opens on its usual default. It returns true once the page visit starts or the dialog is asked for, false (logging why) for anything else, and does nothing while the dashboard is being edited.',
        'Read a key computed at run time with get(obj, key) from the SDK, and a field named target with get(obj, \'target\'): obj.target and obj[\'target\'] are rejected, as are the other forbidden property names.',
        'Regex literals work as usual (/^foo/i.test(text), text.replace(/-/g, \' \')). To build one from a value, call new RegExp(pattern, flags) or RegExp(pattern): the globals in constructor_only can only be called, never read from (RegExp.$1, RegExp.input) nor kept as a value (const R = RegExp). Escape text that comes from data before putting it in a pattern, text.replace(/[.*+?^${}()|[\\]\\\\]/g, \'\\\\$&\'), or match plain text with includes().',
        'Event handlers on native tags take no parameters; Recharts handlers and render props (content, shape, label, a custom dot) are not allowed. For a styled chart tooltip, put <ChartTooltip valueFormatter labelFormatter /> from the SDK inside the chart in place of <Tooltip>.',
        'The dashboard already draws a card around every widget: never draw a card, border or bg-card wrapper around the whole widget, and never nest cards inside it. When the widget is a row of KPI tiles that each draw their own card, set frame: "none" in the manifest and render a heading (title and subtitle) followed by the tiles directly, leaving the top right corner of the heading free for the dashboard\'s menu button. Every other widget (charts, tables, lists) keeps the default frame.',
        'For a detail view or a few settings, use the SDK\'s interactive primitives, never a hand-made overlay: <Dialog> (a dialog on a computer, a bottom drawer on a phone), <DropdownMenu> for a row menu, <Popover>, <Tabs>, and the fields <Input>, <Switch>, <Select> and <Label>. Their callbacks (onValueChange, onCheckedChange, onOpenChange, onCommit) receive the new value (a string or a boolean), never an event: pass a useState or useWidgetState setter (onValueChange={setTab}) or a function taking that value. A Dialog is controlled: keep open in useState, open it from a <Button onClick>, and close it in onOpenChange. Its children, and those of a menu or a popover, are part of the widget, so they share its state, its classes and useWidgetData(), and what the user does there is a user action on the widget. The callbacks of the SDK controls run in one too: onCommit (Enter, or leaving the field), onValueChange of a <Select> or <Tabs>, onCheckedChange, onSelect, and onOpenChange when the user closes a dialog, so setValue of useWidgetState, wm.open and wm.download work from them. An <Input>\'s onValueChange runs on every keystroke: save in onCommit. A click inside them never reaches an onClick of the widget around them, so a menu in a clickable row is fine. A closed dialog drops what is inside it: keep its tab and field values in the widget\'s useState, as the example does. Wrap a field in its <Label> (there are no ids). render_widget draws the widget as it first renders, so a closed dialog, menu or popover is not in its cell; call it with open_dialogs: true to also get every Dialog drawn open (without touching the widget\'s open state: never set open to true to check one), each with its html and diagnostics. Menus and popovers stay closed there. component_docs.Dialog has each prop and an example.',
        'Draw bank logos with <BankLogo accountId /> from the SDK; there is no <img>.',
        'List transactions with <TransactionList transactions={…} /> from the SDK, not a hand-made Table: it draws the app\'s own list (newest first, a header per day with its total, each row with its category, account, labels and notes; the desktop table when the widget is wide enough, the phone\'s compact list otherwise) and blurs it in privacy mode. Shape it with its props (component_docs.TransactionList), never by mapping rows into Table cells.',
        'Handle empty data (a new user, a month without transactions) with a short message or <EmptyState>, never a blank chart.',
        'State: when the user should change something from the widget and find it there next time (a month marked as not expected, a target they set), declare it in the manifest\'s state (manifest.state) and read it with const [value, setValue] = useWidgetState(\'key\') from the SDK, like useState: value is the stored one, or the declared default until the user writes it. Call setValue(next) or setValue((previous) => next) only from a user action on the widget (an onClick, or an SDK control\'s callback such as <Input onCommit> or <Switch onCheckedChange>), never from render, an effect or a timer: the widget redraws at once and the value is saved; if the save fails it goes back and the user is told. It returns true when it took the value and false (logging why) when it did not: outside a user action, while the dashboard is being edited, in a preview (render_widget and the chat preview draw the stored values but never write), on a shared account, or for a key the manifest does not declare. Keep in state only what the user decides; data comes from useWidgetData(). E.g. { skippedMonths: { type: "array", of: "string", default: [] } } and <Button variant="ghost" size="sm" onClick={() => setSkipped((months) => (months.includes(month) ? months.filter((m) => m !== month) : [...months, month]))}>…</Button>.',
        'Lazy data: a call only a detail view needs (a "See more" Dialog with a year of history, a range the user picks there) is marked lazy: true in the manifest, so the dashboard does not read it with the rest, and the widget loads it with const rent = useLazyWidgetData(\'key\') from the SDK: { status, data, error, load }. status is "idle" until load() is called, then "loading", then "success" (data is the JSON body the API answers, like useWidgetData().<key>) or "error" (error says why; load() never throws). load(params?) reads the call with params over the manifest\'s own: any parameter its endpoint takes, checked like the manifest\'s (dashboard variables included), never another endpoint or a parameter the endpoint does not take, which ends in "error". Call it from a user action (the <Button onClick> that opens the Dialog) or from a useEffect (one in the Dialog\'s children runs when it opens, since a closed Dialog drops them), never during render, and with params that stay the same from one render to the next (a date computed once, not new Date() on every render): the same params again reuse what is loading or loaded until the dashboard reads its data anew (then the next load() reads fresh data), other params replace it, the last call wins, and data keeps the previous answer while a new one loads. Draw a skeleton (animate-pulse bg-muted) while status is "loading" and the error when it is "error". The rest of the widget never waits for it. In a preview (render_widget and the chat preview) every load() answers the call read with the manifest\'s params, whatever params it gets; render_widget draws the widget as it first renders, its Dialogs closed, so its cell only shows lazy data loaded from an effect outside a Dialog; with open_dialogs: true it also draws every Dialog open and waits for what they load (from an effect in their children or from render), so a history chart there is drawn with its data. Only the Dialog is forced: an effect outside it that waits for the widget\'s own open state never runs there, so load from the Dialog\'s children. E.g. { rentYear: { endpoint: "GET /analytics/aggregate", params: { group_by: ["month"], from: "{{range.from}}", to: "{{range.to}}" }, lazy: true } } and const year = useLazyWidgetData(\'rentYear\'); <Button variant="ghost" size="sm" onClick={() => year.load({ from: twelveMonthsAgo, to: today })}>See more</Button>.',
        'A saved widget can still fail on the dashboard. create_widget, update_widget and get_widget list in data_failures every data call the API refuses, a lazy one (lazy: true) read with the manifest\'s own params: fix those right away. A runtime error only shows up once the widget is placed and the user opens the dashboard; get_widget then returns it as last_error with the revision it came from. last_error: null means no error was caught yet, not that the widget works.',
    ];

    /**
     * What each prop of the SDK components that need more than their name
     * does. The validator's lists say only which props exist and their kind.
     */
    private const array ComponentDocs = [
        'TransactionList' => [
            'summary' => 'The transactions of GET /transactions in the app\'s own transactions table, the one of /transactions and an account page: the desktop table (Category, Account, Description and Amount columns) when the widget is at least 56rem wide, as a full-width widget on a desktop is, and the phone\'s compact list when it is narrower. It picks by its own width, so there is nothing to choose. On the dashboard it works as that table does: the category is picked in place, a row opens the edit dialog, a right click or its ... button opens the row menu, and ticked rows (a long press on a phone) get the bulk actions bar. The widget\'s data reloads after every change; there is nothing to wire, and the widget never sees any of it. Draw it straight inside the widget (it fills the card edge to edge, with no padding of its own), under the widget\'s heading if it has one. It never scrolls inside the widget: give the widget height a so it grows with the list, and a limit so it starts short; at m or l, set a limit small enough to fit (about 4 rows at m, 9 at l).',
            'props' => [
                'transactions' => 'Required. The rows of GET /transactions, or the whole { data, truncated } answer of paginate "all". Rows are drawn newest first whatever order they come in.',
                'description' => 'Formatter (row) => string: the text a row shows in place of its description, e.g. (row) => row.description.replace("Pago en ", ""). The row is the API row as answered.',
                'badge' => 'Formatter (row) => string | null: a short tag drawn after the description, or null for none, e.g. (row) => (row.amount < -50000 ? "Compra" : null). Never put an amount in it: it is not masked in privacy mode.',
                'hide' => 'List of parts to leave out of every row: "account", "labels", "notes". E.g. hide={isCompact ? ["notes"] : []}.',
                'hiddenLabelId' => 'A label id every listed row carries (the one the manifest filters by), left out of each row since it says nothing.',
                'limit' => 'Rows drawn at first; a button under them adds as many again. Leave it out to draw every row. Day totals always add up every row of the day.',
                'showDayTotals' => 'false leaves the day headers without their total. Default true.',
                'emptyTitle' => 'What an empty list says (a literal or template string). Default "No transactions", in the user\'s language.',
                'emptyDescription' => 'A second line under emptyTitle.',
                'readOnly' => 'true only draws the rows: no category picker, no ticking, no menus and no edit dialog, for a list that is only there to be read. Default false.',
                'className' => 'Classes for the list\'s box.',
            ],
            'example' => [
                'manifest' => [
                    'name' => 'Moto · Movimientos',
                    'size' => ['width' => '1/2', 'height' => 'a', 'allowed_widths' => ['1/2', '1/1']],
                    'data' => ['tx' => ['endpoint' => 'GET /transactions', 'params' => ['label_ids' => ['<label id>']], 'paginate' => 'all']],
                ],
                'source' => <<<'TSX'
                    import { Button, formatMoney, TransactionList, useWidgetData, useWidgetEnv, wm } from '@whisper-money/widget-sdk';
                    import { Download } from 'lucide-react';

                    export default function MotoTransactions() {
                        const { tx } = useWidgetData();
                        const { isCompact } = useWidgetEnv();
                        const exportCsv = () =>
                            wm.download(
                                'moto',
                                tx.data.map((row) => ({ fecha: row.transaction_date, concepto: row.description, importe: formatMoney(row.amount, row.currency) })),
                            );

                        return (
                            <div className="flex h-full flex-col">
                                <div className="flex items-center justify-between gap-2 px-4 py-3">
                                    <h3 className="text-sm font-medium">Movimientos de la moto</h3>
                                    <Button variant="outline" size="sm" onClick={exportCsv}>
                                        <Download size={14} />
                                        CSV
                                    </Button>
                                </div>
                                <TransactionList
                                    transactions={tx}
                                    description={(row) => row.description.replace('Pago en ', '')}
                                    badge={(row) => (row.amount <= -50000 ? 'Compra' : null)}
                                    hide={isCompact ? ['notes'] : []}
                                    hiddenLabelId="<label id>"
                                    limit={10}
                                    emptyTitle="Sin movimientos"
                                />
                            </div>
                        );
                    }
                    TSX,
            ],
        ],
        'Dialog' => [
            'summary' => 'A detail view over the dashboard, for what does not fit the cell: a history chart, a breakdown, a few settings. A centred dialog on a computer and a bottom drawer on a phone, like the app\'s own; the widget picks its size and nothing else of the container. It is always controlled and draws nothing while closed. Its children are part of the widget (its state, its data, its classes) drawn above the page, so lay them out like the widget, with container variants that follow the dialog\'s width. The other interactive primitives: <DropdownMenu> with <DropdownMenuTrigger variant size aria-label> (a button the SDK draws: put an icon or a text in it), <DropdownMenuContent align side>, <DropdownMenuItem onSelect variant="destructive"? disabled>, <DropdownMenuLabel> and <DropdownMenuSeparator />; <Popover> with <PopoverTrigger> (like the menu\'s) and <PopoverContent size="sm|md|lg" align side>; <Tabs tabs={[{ value, label }]} value? defaultValue? onValueChange> with a <TabsContent value> per tab; <Input value? defaultValue? type="text|number" placeholder min max step onValueChange onCommit>, where onValueChange fires on every keystroke and onCommit(value) once the user presses Enter or Escape or leaves the field with a changed value, both with a string (Number(value) for a number); <Switch checked? defaultChecked? onCheckedChange>; <Select value? defaultValue? onValueChange placeholder> with <SelectItem value> children; <Label>, wrapping its field. Menus, popovers and tabs keep their own state unless given value/open, for as long as they are drawn (not across a dialog closing). Name icon-only triggers and unlabelled fields with aria-label.',
            'props' => [
                'open' => 'Required. Whether it is open: a boolean the widget keeps in useState.',
                'onOpenChange' => 'Required. Called with false when the user closes it (the X, Escape, a click outside, a swipe down on a phone): pass the setter, onOpenChange={setOpen}.',
                'title' => 'Required. Its heading, a literal or template string.',
                'description' => 'A line under the title.',
                'size' => '"sm", "md" (the default) or "lg" (the width a chart needs). A phone always draws the full-width drawer. render_widget with open_dialogs: true draws it open at that width on a desktop screen and as the drawer on the phone, on its default tab.',
                'className' => 'Classes for the box its children are laid out in, a flex column with a gap by default.',
            ],
            'example' => [
                'manifest' => [
                    'name' => 'Alquiler',
                    'size' => ['width' => '1/3', 'height' => 'a', 'allowed_widths' => ['1/3', '1/2']],
                    'data' => ['rent' => ['endpoint' => 'GET /analytics/aggregate', 'params' => ['group_by' => ['month'], 'types' => ['income'], 'label_ids' => ['<label id>'], 'from' => '{{range.from}}', 'to' => '{{range.to}}']]],
                ],
                'source' => <<<'TSX'
                    import { Amount, Button, ChartTooltip, Dialog, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, EmptyState, formatMoney, Input, Label, Switch, Tabs, TabsContent, useWidgetData, useWidgetEnv } from '@whisper-money/widget-sdk';
                    import { MoreHorizontal } from 'lucide-react';
                    import { useState } from 'react';
                    import { Bar, BarChart, ReferenceLine, ResponsiveContainer, XAxis } from 'recharts';

                    export default function Rent() {
                        const { buckets } = useWidgetData().rent.data;
                        const { privacyMode } = useWidgetEnv();
                        const [open, setOpen] = useState(false);
                        const [tab, setTab] = useState('history');
                        const [expected, setExpected] = useState('1200');
                        const [isExpected, setIsExpected] = useState(true);
                        const last = buckets.at(-1);

                        if (!last) {
                            return <EmptyState title="Sin cobros de alquiler" />;
                        }

                        return (
                            <div className="flex flex-col gap-2 p-4">
                                <div className="flex items-center justify-between gap-2">
                                    <h3 className="text-sm font-medium text-muted-foreground">Alquiler de {last.month}</h3>
                                    <DropdownMenu>
                                        <DropdownMenuTrigger variant="ghost" size="icon-sm" aria-label="Más opciones">
                                            <MoreHorizontal size={16} />
                                        </DropdownMenuTrigger>
                                        <DropdownMenuContent>
                                            <DropdownMenuItem onSelect={() => setIsExpected(!isExpected)}>
                                                {isExpected ? 'Marcar como no esperado' : 'Marcar como esperado'}
                                            </DropdownMenuItem>
                                        </DropdownMenuContent>
                                    </DropdownMenu>
                                </div>
                                <Amount amount={last.sum} currency={last.currency} className="text-2xl font-semibold" />
                                <Button variant="outline" size="sm" onClick={() => setOpen(true)}>
                                    Ver más
                                </Button>
                                <Dialog open={open} onOpenChange={setOpen} title="Alquiler" description="Cobros de los últimos meses" size="lg">
                                    <Tabs tabs={[{ value: 'history', label: 'Historial' }, { value: 'settings', label: 'Ajustes' }]} value={tab} onValueChange={setTab}>
                                        <TabsContent value="history" className="h-64">
                                            <ResponsiveContainer width="100%" height="100%">
                                                <BarChart data={buckets}>
                                                    <XAxis dataKey="month" tickLine={false} axisLine={false} />
                                                    <Bar dataKey="sum" fill="var(--color-chart-1)" radius={4} />
                                                    <ReferenceLine y={Number(expected) * 100} stroke="var(--color-muted-foreground)" strokeDasharray="4 4" />
                                                    <ChartTooltip valueFormatter={(value) => (privacyMode ? '•••' : formatMoney(value, last.currency))} />
                                                </BarChart>
                                            </ResponsiveContainer>
                                        </TabsContent>
                                        <TabsContent value="settings" className="flex flex-col gap-4">
                                            <Label className="flex flex-col gap-2">
                                                Alquiler mensual esperado
                                                <Input type="number" min={0} value={expected} onValueChange={setExpected} />
                                            </Label>
                                            <Label className="flex items-center justify-between gap-2">
                                                Este mes se espera cobro
                                                <Switch checked={isExpected} onCheckedChange={setIsExpected} />
                                            </Label>
                                        </TabsContent>
                                    </Tabs>
                                </Dialog>
                            </div>
                        );
                    }
                    TSX,
            ],
        ],
    ];

    /**
     * The pattern the first rule points at: one widget laid out for the
     * phone's column and widened with a container variant. A test compiles
     * it through the validator.
     */
    private const array ResponsiveExample = [
        'summary' => 'A chart with its legend: stacked in a narrow cell (a phone, where isCompact is true, or a tablet) and side by side from @xl (1/2 and 1/1 on a desktop). The base classes are the narrow layout; @xl: classes widen it, and show the rows that only fit side by side. On the phone the cell grows with the stack; at m the stack and the two halves both fit its height.',
        'manifest' => [
            'name' => 'Gasto por categoría',
            'size' => ['width' => '1/2', 'height' => 'm', 'allowed_widths' => ['1/2', '1/1']],
            'data' => ['spending' => ['endpoint' => 'GET /analytics/spending-by-category', 'params' => ['from' => '{{range.from}}', 'to' => '{{range.to}}']]],
        ],
        'source' => <<<'TSX'
                    import { Amount, ChartTooltip, cn, EmptyState, formatMoney, useWidgetData, useWidgetEnv } from '@whisper-money/widget-sdk';
                    import { Cell, Pie, PieChart, ResponsiveContainer } from 'recharts';

                    const COLORS = ['var(--color-chart-1)', 'var(--color-chart-2)', 'var(--color-chart-3)', 'var(--color-chart-4)', 'var(--color-chart-5)'];

                    export default function SpendingByCategory() {
                        // A resource answers inside data: { total, currency, categories }.
                        const { total, currency, categories } = useWidgetData().spending.data;
                        const { isCompact, privacyMode } = useWidgetEnv();
                        // A phone shows fewer rows: its cell grows, but the user scrolls past it.
                        const top = categories.slice(0, isCompact ? 3 : 5);

                        return (
                            <div className="flex h-full flex-col gap-3 p-4">
                                <div className="flex items-baseline justify-between gap-2">
                                    <h3 className="text-sm font-medium text-muted-foreground">Gasto por categoría</h3>
                                    <Amount amount={total} currency={currency} className="text-sm font-medium" />
                                </div>
                                {top.length === 0 ? (
                                    <EmptyState title="Sin gastos en este periodo" />
                                ) : (
                                    // Stacked in a narrow cell (a phone, a tablet); side by side from @xl (1/2 and 1/1 on a desktop).
                                    <div className="flex min-h-0 flex-1 flex-col gap-4 @xl:flex-row @xl:items-center">
                                        <div className="h-24 min-w-0 @xl:w-1/2">
                                            <ResponsiveContainer width="100%" height="100%">
                                                <PieChart>
                                                    <Pie data={top} dataKey="amount" nameKey="name" innerRadius="60%" outerRadius="90%" paddingAngle={2}>
                                                        {top.map((category, index) => (
                                                            <Cell key={category.category_id} fill={COLORS.at(index % COLORS.length)} />
                                                        ))}
                                                    </Pie>
                                                    <ChartTooltip valueFormatter={(value) => (privacyMode ? '•••' : formatMoney(value, currency))} />
                                                </PieChart>
                                            </ResponsiveContainer>
                                        </div>
                                        <ul className="flex min-w-0 flex-col gap-2 @xl:w-1/2">
                                            {top.map((category, index) => (
                                                // Past the third row only side by side: stacked, they would not fit an m cell.
                                                <li key={category.category_id} className={cn('items-center gap-2 text-sm', index < 3 ? 'flex' : 'hidden @xl:flex')}>
                                                    <span className="size-2 shrink-0 rounded-full" style={{ backgroundColor: COLORS.at(index % COLORS.length) }} />
                                                    <span className="min-w-0 flex-1 truncate">{category.name}</span>
                                                    <Amount amount={category.amount} currency={currency} className="shrink-0 tabular-nums" />
                                                </li>
                                            ))}
                                        </ul>
                                    </div>
                                )}
                            </div>
                        );
                    }
                    TSX,
    ];

    /**
     * Container variants the widget stylesheet defines, smallest first.
     */
    private const array CONTAINER_VARIANTS = ['@sm:', '@md:', '@lg:', '@xl:', '@3xl:'];

    public function __construct(private EndpointRegistry $endpoints) {}

    /**
     * @return array<string, mixed>
     */
    public function toArray(): array
    {
        return [
            'rules' => self::Rules,
            'manifest' => $this->manifest(),
            'source' => [
                'max_bytes' => WidgetDefinitionService::MaxSourceBytes,
                'shape' => 'One TSX module whose default export is a function component taking no props. Import only named exports of the modules below; no `import * as`, no default imports, no dynamic import().',
            ],
            ...$this->validatorLists(),
            'component_docs' => self::ComponentDocs,
            'responsive_example' => self::ResponsiveExample,
            'classes' => $this->classes(),
            'endpoints' => $this->endpointList(),
            'limits' => [
                'widgets_per_user' => WidgetDefinition::MAX_PER_USER,
                'revisions_kept' => WidgetRevision::MAX_KEPT,
                'dashboards_per_user' => Dashboard::MAX_PER_USER,
                'widgets_per_dashboard' => Dashboard::MAX_WIDGETS,
                'rows_per_paginated_call' => config()->integer('widgets.gateway.max_rows'),
                'state_keys_per_widget' => WidgetStateSchema::MaxKeys,
                'state_bytes_per_widget' => WidgetStateSchema::MaxBytes,
            ],
        ];
    }

    /**
     * @return array<string, mixed>
     */
    private function manifest(): array
    {
        return [
            'shape' => '{ name, size: { width, height, allowed_widths?, allowed_heights? }, frame?, data: { <key>: { endpoint, params?, paginate?, lazy? } }, state?: { <key>: { type, of?, default? } } }',
            'name' => 'Up to 80 characters, in the user\'s language.',
            'widths' => array_column(WidgetWidth::cases(), 'value'),
            'heights' => WidgetHeight::values(),
            'sizes' => 'Widths are fractions of a dashboard row: 1/3, 1/2 or 1/1. Heights are m (16rem), l (33.5rem, two m rows and the gap) or a (auto: the height of the content, see rules). size.width and size.height are the default; allowed_widths and allowed_heights list every size the widget can be resized to and must include the default. Without them, only the default size is allowed.',
            'frames' => array_column(WidgetFrame::cases(), 'value'),
            'frame' => 'What the dashboard draws around the widget. "card" (the default, when frame is left out) is a rounded, bordered bg-card box with no padding of its own, which the widget fills. "none" draws nothing, so the widget sits on the dashboard background: only for a row of KPI tiles that each draw their own card (see rules). Loading and error states keep the card either way.',
            'data' => 'Each key is a JavaScript identifier the widget reads from useWidgetData(). endpoint is "GET <path>" from the endpoints below, with path ids in params. paginate: "all" reads a whole list (only on listable endpoints, without limit/starting_after/ending_before), up to rows_per_paginated_call rows; past it the answer carries truncated: true. lazy: true leaves the call out of useWidgetData(): the widget reads it on demand with useLazyWidgetData(key), and may pass other params then (see rules). At most 20 calls, lazy ones included.',
            'answer' => 'useWidgetData().<key> is the JSON body the API answers for that call, as documented for /api/v1 (a list read with paginate "all" is { data: [every row], truncated }). When a call fails (a param the endpoint refuses, an id that is not the user\'s), the dashboard shows that error in the widget\'s place instead of drawing it.',
            'state' => 'Optional: what the widget keeps that the user changes from it (see rules), read and written with useWidgetState(key). Each key is a JavaScript identifier, at most '.WidgetStateSchema::MaxKeys.'. type is one of the state_types; "array" (a list) and "record" (an object by string keys of up to '.WidgetStateSchema::MaxRecordKeyLength.' characters) also take of, the type of their items, one of the state_item_types; nothing nests deeper. default is the value until the user writes one, of that type; without it a string starts "", a number 0, a boolean false, an array [] and a record {}. All the values of a widget together stay under '.WidgetStateSchema::MaxBytes.' bytes of JSON. A record keeps its entries, not their order: sort its keys in the widget when the order matters. It is kept with the widget, the same on every dashboard it is on, and get_widget returns it; set_widget_state writes it. An update_widget keeps every stored value its new state still accepts and drops the rest (listed in state_dropped_keys), so rename or retype a key only on purpose.',
            'state_types' => WidgetStateSchema::Types,
            'state_item_types' => WidgetStateSchema::ItemTypes,
            'variables' => array_map(fn (string $name): string => '{{'.$name.'}}', DashboardVariables::Names),
            'variables_note' => 'A param value may reference the range the dashboard shows, as "{{range.from}}" and "{{range.to}}" (Y-m-d). Without a range picked, it is the user\'s current month.',
            'example' => [
                'name' => 'Groceries by month',
                'size' => ['width' => '1/2', 'height' => 'm', 'allowed_widths' => ['1/2', '1/1']],
                'data' => [
                    'months' => [
                        'endpoint' => 'GET /analytics/aggregate',
                        'params' => ['group_by' => ['month'], 'types' => ['expense'], 'category_ids' => ['<category id>'], 'from' => '{{range.from}}', 'to' => '{{range.to}}'],
                    ],
                ],
            ],
            'example_with_state' => [
                'name' => 'Alquiler cobrado',
                'size' => ['width' => '1/2', 'height' => 'm'],
                'data' => [
                    'rent' => [
                        'endpoint' => 'GET /analytics/aggregate',
                        'params' => ['group_by' => ['month'], 'types' => ['income'], 'category_ids' => ['<category id>'], 'from' => '{{range.from}}', 'to' => '{{range.to}}'],
                    ],
                ],
                'state' => [
                    'expectedRent' => ['type' => 'number', 'default' => 0],
                    'skippedMonths' => ['type' => 'array', 'of' => 'string', 'default' => []],
                ],
            ],
            'example_with_lazy_data' => [
                'name' => 'Alquiler cobrado',
                'size' => ['width' => '1/2', 'height' => 'm'],
                'data' => [
                    'rent' => [
                        'endpoint' => 'GET /analytics/aggregate',
                        'params' => ['group_by' => ['month'], 'types' => ['income'], 'category_ids' => ['<category id>'], 'from' => '{{range.from}}', 'to' => '{{range.to}}'],
                    ],
                    'rentYear' => [
                        'endpoint' => 'GET /analytics/aggregate',
                        'params' => ['group_by' => ['month'], 'types' => ['income'], 'category_ids' => ['<category id>'], 'from' => '{{range.from}}', 'to' => '{{range.to}}'],
                        'lazy' => true,
                    ],
                ],
            ],
            'example_frameless' => [
                'name' => 'This month at a glance',
                'size' => ['width' => '1/1', 'height' => 'a'],
                'frame' => 'none',
                'data' => [
                    'cashflow' => [
                        'endpoint' => 'GET /analytics/cashflow',
                        'params' => ['from' => '{{range.from}}', 'to' => '{{range.to}}'],
                    ],
                ],
            ],
        ];
    }

    /**
     * The validator's closed lists, as scripts/widgets/generate-sdk-reference.ts wrote them.
     *
     * @return array<string, mixed>
     */
    private function validatorLists(): array
    {
        /** @var array<string, mixed> */
        return json_decode((string) file_get_contents(base_path(self::LISTS)), true, flags: JSON_THROW_ON_ERROR);
    }

    /**
     * The precompiled classes, folded by utility so the list stays readable:
     * `text-{xs,sm,base}`. Container variants share one list.
     *
     * @return array<string, mixed>
     */
    private function classes(): array
    {
        /** @var array{classes: list<string>} $file */
        $file = json_decode((string) file_get_contents(base_path(self::CLASSES)), true, flags: JSON_THROW_ON_ERROR);

        $byVariant = [];

        foreach ($file['classes'] as $class) {
            $separator = strrpos($class, ':');
            $variant = $separator === false ? '' : substr($class, 0, $separator + 1);
            $byVariant[$variant][] = substr($class, $separator === false ? 0 : $separator + 1);
        }

        $containerVariants = array_values(array_intersect(self::CONTAINER_VARIANTS, array_keys($byVariant)));

        return [
            'note' => 'Only these classes exist in widgets; anything else, arbitrary values like w-[37%] included, is rejected. Write them as literals or cn() of literals.',
            'base' => $this->fold($byVariant[''] ?? []),
            'dark:' => $this->fold($byVariant['dark:'] ?? []),
            'hover:' => $this->fold($byVariant['hover:'] ?? []),
            'container_variants' => [
                'variants' => $containerVariants,
                'classes' => $this->fold($byVariant[$containerVariants[0] ?? ''] ?? []),
                'note' => 'The widget is an inline-size container: on a desktop grid a 1/3 widget is about @sm, 1/2 about @xl and 1/1 about @3xl; on a phone every widget is under @sm. Use these, not viewport breakpoints.',
            ],
        ];
    }

    /**
     * @param  list<string>  $classes
     * @return list<string>
     */
    private function fold(array $classes): array
    {
        $groups = [];

        foreach ($classes as $class) {
            $negative = str_starts_with($class, '-') ? '-' : '';
            [$utility, $rest] = array_pad(explode('-', ltrim($class, '-'), 2), 2, null);
            $groups[$negative.$utility][] = $rest;
        }

        $folded = [];

        foreach ($groups as $utility => $suffixes) {
            $bare = in_array(null, $suffixes, true);
            $suffixes = array_values(array_filter($suffixes, fn (?string $suffix): bool => $suffix !== null));

            if ($bare) {
                $folded[] = $utility;
            }

            if ($suffixes !== []) {
                $folded[] = count($suffixes) === 1 ? "{$utility}-{$suffixes[0]}" : $utility.'-{'.implode(',', $suffixes).'}';
            }
        }

        return $folded;
    }

    /**
     * @return list<array{endpoint: string, params: array<string, 'list'|'value'>, listable: bool}>
     */
    private function endpointList(): array
    {
        return array_values(array_map(fn (Endpoint $endpoint): array => [
            'endpoint' => $endpoint->name(),
            'params' => $endpoint->parameters(),
            'listable' => $endpoint->listable,
        ], $this->endpoints->all()));
    }
}
