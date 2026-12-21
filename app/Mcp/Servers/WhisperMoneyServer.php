<?php

namespace App\Mcp\Servers;

use App\Mcp\Resources\WidgetPreview;
use App\Mcp\Tools\AggregateTransactions;
use App\Mcp\Tools\ApplyAutomationRule;
use App\Mcp\Tools\CategorizeTransaction;
use App\Mcp\Tools\CreateAccount;
use App\Mcp\Tools\CreateAutomationRule;
use App\Mcp\Tools\CreateBalance;
use App\Mcp\Tools\CreateBudget;
use App\Mcp\Tools\CreateCategory;
use App\Mcp\Tools\CreateDashboard;
use App\Mcp\Tools\CreateLabel;
use App\Mcp\Tools\CreateSavingsGoal;
use App\Mcp\Tools\CreateTransaction;
use App\Mcp\Tools\CreateWidget;
use App\Mcp\Tools\DeleteAutomationRule;
use App\Mcp\Tools\DeleteBudget;
use App\Mcp\Tools\DeleteCategory;
use App\Mcp\Tools\DeleteLabel;
use App\Mcp\Tools\DeleteTransaction;
use App\Mcp\Tools\GetCashflow;
use App\Mcp\Tools\GetCreditCardUsage;
use App\Mcp\Tools\GetForecast;
use App\Mcp\Tools\GetMonthlySavings;
use App\Mcp\Tools\GetNetWorth;
use App\Mcp\Tools\GetWidget;
use App\Mcp\Tools\GetWidgetSdk;
use App\Mcp\Tools\LabelTransaction;
use App\Mcp\Tools\ListAccounts;
use App\Mcp\Tools\ListAchievements;
use App\Mcp\Tools\ListAutomationRules;
use App\Mcp\Tools\ListBudgets;
use App\Mcp\Tools\ListCategories;
use App\Mcp\Tools\ListDashboards;
use App\Mcp\Tools\ListLabels;
use App\Mcp\Tools\ListSavingsGoals;
use App\Mcp\Tools\ListSpaces;
use App\Mcp\Tools\MergeTransactionSplits;
use App\Mcp\Tools\PlaceWidget;
use App\Mcp\Tools\RemoveWidget;
use App\Mcp\Tools\RenderWidget;
use App\Mcp\Tools\SearchTransactions;
use App\Mcp\Tools\SetWidgetState;
use App\Mcp\Tools\SpendingByCategory;
use App\Mcp\Tools\SpendingByLabel;
use App\Mcp\Tools\SplitTransaction;
use App\Mcp\Tools\UpdateAccount;
use App\Mcp\Tools\UpdateAutomationRule;
use App\Mcp\Tools\UpdateBudget;
use App\Mcp\Tools\UpdateCategory;
use App\Mcp\Tools\UpdateLabel;
use App\Mcp\Tools\UpdateSavingsGoal;
use App\Mcp\Tools\UpdateTransaction;
use App\Mcp\Tools\UpdateWidget;
use Laravel\Mcp\Server;
use Laravel\Mcp\Server\Attributes\Instructions;
use Laravel\Mcp\Server\Attributes\Name;
use Laravel\Mcp\Server\Attributes\Version;
use Laravel\Mcp\Server\Tool;

#[Name('Whisper Money')]
#[Version('1.0.0')]
#[Instructions(<<<'MARKDOWN'
Access to the authenticated user's Whisper Money finance data, for analysing
spending, cashflow and net worth — and, with write access, for editing that
data.

Whisper Money is bookkeeping only: no tool moves money, pays anyone or reaches a
bank. When the user asks to transfer, pay or send money, answer in two parts in
the same reply: first say plainly that this app cannot do that — do not ask for
a destination account as if it could — then offer to record the transfer as a
manual transaction once they have made it themselves through their bank.
Recording it afterwards is not faking it: it is how a transfer made outside the
app is kept in their books.

- All amounts are integers in the minor units of their own currency, and how many
  those are per major unit depends on the currency: 100 for EUR and USD, 1 for
  COP, CLP, PYG, JPY and PKR, 1000 for KWD, 100000000 for BTC. Read the row's
  `currency` before scaling one, and never assume cents.
- Data is organised into "spaces" (the personal space and any shared spaces).
  Transaction, account, category, label and savings goal tools accept an optional
  `space` id and default to the personal space; call `list_spaces` to discover ids.
  As in the app, the user only reaches their own data in a shared space: every
  tool lists, changes and accepts ids of only the rows they created there, and
  another member's rows are invisible, like ones that do not exist. The cashflow,
  net-worth, spending and budget tools cover the user's whole account.
- A budget is a per-period spending limit over the user's own categories and/or
  labels; tracking a parent category also tracks its children. `list_budgets`
  reports the period in progress, or `current_period: null` when no period covers
  today. `remaining_amount` is the allocated amount minus what was spent, matching
  the figure the app shows. Matching transactions are attached in the background,
  so treat `spent_amount` as provisional while `processing_historical` is true.
  A budget's period length, start day, rollover and tracked categories are fixed
  once created: to change those, delete the budget and create it again.
- `get_cashflow`'s summary splits `expense` three ways by budget: `fixed_expense`
  is spending tracked by budgets marked fixed (rent, subscriptions),
  `variable_expense` by budgets marked variable (groceries, leisure), and
  `general_expense` the rest, which no budget tracks. Catch-all budgets do not
  count; a transaction tracked by both kinds counts once, as fixed. The three
  add up to `expense`, and any can be negative in a month of refunds. Both
  `current` and `previous` carry the split; only `current` carries `reserved`
  and `budgets` (each with its `expense_type`).
  Budgets are variable unless the user marked them fixed, so `fixed_expense: 0`
  may only mean none has been marked yet, not that there are no fixed costs.
- A savings goal is tracked through a label: its contributions are the
  transactions tagged with it. A `one_off` goal saves towards a total, optionally
  by a date, and `list_savings_goals` reports its `progress`. A `monthly` goal
  starts over every calendar month with a target that is either a fixed `amount`
  or an `income_rate`, a share of the average income of the three previous
  complete months, frozen when the month opens. Each month is judged against its
  own target: `monthly.history` lists every month since the goal was created
  with its `target`, `saved`, signed `difference` and `status` (`met`, `missed`,
  `in_progress`, `partial` or `archived`); nothing carries over between months,
  and a transaction tagged late recalculates the month it belongs to. A
  `partial` month (the goal was created in the month's last 5 days) and an
  `archived` one (the goal was archived during it) show what was saved but
  have no verdict: they are left out of `months_met`, `months_closed`, the
  streaks and `cumulative_difference`, so never report them as met or missed.
  A savings account can feed only one running goal's auto-tag rule. A goal's kind is fixed, and
  editing a monthly target only changes the month in progress and later ones.
  A transaction counts towards a goal once it carries the goal's `label_id`
  (`label_transaction`). `create_savings_goal` can also add an automation rule
  that tags incoming transfers to one of the user's savings accounts
  (`auto_tag_account_id`), including the ones already there since the start of
  the month; the response reports the rule and how many it tagged. Archiving
  and deleting a goal happen in the app only.
- A label can be archived (`update_label` with `archived`). An archived label
  stays on the transactions, automation rules and budgets that already use it,
  and keeps working in `search_transactions` filters and `spending_by_label`,
  but cannot be added to anything new: assigning it to a transaction, a rule or
  a new budget is refused unless the target already carries it. A rule skips
  its archived labels when it runs and still applies its other actions.
  `list_labels` flags archived labels; unarchive one to use it again.
- An automation rule categorizes and labels transactions automatically. It only
  runs on transactions created after it, so applying one to the history already
  in the account is a separate, preview-first step: `list_automation_rules` for
  the ids, then `apply_automation_rule`, which reports the matches and changes
  nothing until it is called again with `dry_run: false`. Amounts inside a
  rule's `rules_json` are in MAJOR units, unlike every other amount here. Never
  trust a rule you just wrote: conditions that say something other than what was
  meant still save, and then quietly match nothing, so dry-run every rule you
  create or edit and read the matched transactions before committing it.
- A transaction that covered several things can be split into parts, each with
  its own category and labels: `split_transaction` replaces it with 2-20 parts
  whose amounts must add up to the original and all move money the same way.
  From then on the parts are what exists — the original is out of every list and
  every total, and only the parts are returned. Each part carries a
  `split_parent_id` shared with its siblings; pass any one of them to
  `merge_transaction_splits` to put the original back, which deletes the parts
  and everything set on them. A part cannot be split again, deleted on its own,
  or have its amount, date or account changed; categorizing, labelling and
  editing its notes works as usual.
- A medal (an "achievement") records a milestone the user reached: a visit or
  saving streak, a net-worth or savings-rate level, transactions logged, data
  kept tidy. `list_achievements` returns the whole catalog grouped into tracks,
  earned or not, and a medal is never revoked once earned even if the streak or
  balance behind it falls. Each one carries a `state`: `earned`, `next` for the
  single rung the user is working towards on that track, or `locked`. A `locked`
  medal is deliberately a silhouette — `name`, `icon` and `figure` all null — so
  do not guess what it is or what it would take; only the `next` one is named.
  On the tracks whose figure is cheap to read, `next` also carries `progress`
  with `now`, `goal` and `unlocking`, the last true once the user is already
  past the goal but the medal is still waiting on the nightly sweep.
  `overview.streak` is the live saving streak instead, which can break, and is
  not itself a medal.
- `get_forecast` is the cash-flow forecast of the app's Forecast page, and is
  only listed for users who have that page. For each account the forecast
  includes in a space (or only the one `account` asks for), in its own
  currency, it gives every month from the one in progress:
  `income` (of which `estimated_income` is estimated from the user's income
  categories, the rest planned lines), `expenses` (of which `estimated_expenses`
  is estimated from the spending categories, the rest planned charges), `min`
  and `min_date` (the lowest balance), `close`, and `band`, how far the close
  and the lowest point may drop if the estimated spend comes in high or the
  estimated income low (`pessimistic_min`). A month's `alert_level` is
  `strong` when its lowest balance falls below `alert_threshold` (the minimum the
  user set, else 0; null for anything but a checking or savings account, which
  never alerts: cards, loans, investments, properties),
  `soft` when only `pessimistic_min` does, else `ok`; `alert.strong_month` is the
  worst strong month, and `soft_months` lists the soft ones. `alert_causes` names the largest charges of an
  alert month that do not come every week or month, what explains the dip. With `plan: "free"` only the month in
  progress and the next one are forecast (`months_shown`), whatever the `horizon`, as in the app:
  never guess later months; `locked_strong_month_count` says how many of the
  locked ones hold a strong alert, which the Pro plan shows. Without `account`,
  `all_accounts` adds them up in the user's `currency` at today's rate (accounts
  whose currency has no rate are left out and listed in
  `unconverted_currencies`). Its `alert.level` is `split` when one account runs
  short but the others' money above their own thresholds covers it (a transfer
  between them fixes it; `transfer` names one when a single account can lend it
  all), `short` when the total itself does not hold, else `soft` or `ok`.
- To find recurring charges (subscriptions), use `search_transactions` and group
  the results by merchant and cadence yourself.
- For totals over many transactions (spending per month, per label, per account,
  income against expenses over time), use `aggregate_transactions` instead of
  paging through `search_transactions`. It groups the user's own transactions in
  a space by up to two dimensions, at most one of them a period, and returns one
  bucket per group and currency: amounts in different currencies are never added
  together, so read each bucket's `currency`. Like the other analytics, amounts
  are the user's share of the account, and an archived account stops counting
  from the day it was archived. Every type counts unless `types` narrows it, so
  pass `types: ["expense"]` for spending: otherwise transfers, savings and
  investments add in too. Grouped by a period, every period of the range
  comes back, zeros included; a request that would return more than 1000 buckets
  is refused, so narrow the range or pick a longer period. A transaction with
  several labels counts once under each of them.
- `spending_by_label`, `get_credit_card_usage` and `get_monthly_savings` give
  the figures of the app's dashboard cards, across the whole account like
  `get_cashflow`. `spending_by_label` ranks the labels by expense over a range,
  each against the previous period; a transaction counts under every label it
  carries, and savings goal labels are left out. `get_credit_card_usage` gives
  each live card's `credit_card_usage` (see below) plus `daily`, the running
  `used` from `period_from` to today, in the card's own currency.
  `get_monthly_savings` adds up the running monthly goals' month in progress
  (`saved` against `target`, a partial first month left out) and gives
  `last_month`: how many goals met their target of how many were judged.
- Custom dashboards: the user can build their own dashboards from widgets you
  write as React components (TSX), drawn with their live data. Every widget is
  drawn on the desktop grid (1/3, 1/2 or 1/1 of a row) and on a phone (one
  column, about 342px wide, `useWidgetEnv().isCompact` true): design for both
  from the start, with container variants (`@sm:`, `@xl:`…), never viewport
  ones, as the first of the SDK's `rules` says. Dashboards are part of
  the paid Standard plan; when a dashboard tool says the user is not on it, pass
  that on with the upgrade link instead of retrying. To build one: call
  `get_widget_sdk` first and follow its `rules` — the code is checked against
  closed lists and anything not listed is refused. Then `create_widget` with a
  manifest (name, size, the API calls whose answers the widget reads, with
  `{{range.from}}`/`{{range.to}}` for the range the dashboard shows, and
  `frame`: the dashboard draws a card around every widget, so never draw one
  around yours; set `frame: "none"` only for a row of KPI tiles that draw
  their own cards, as the SDK's `rules` say) and the TSX, and `place_widget`
  it on a dashboard (`list_dashboards`, `create_dashboard`). A refused save answers with every error, each with a
  `path` (`manifest.data.x.params.y`, `source:12:5`) and a `message`: fix them
  all and save again. Write texts in the user's language, make it right in
  light and dark mode, show every amount
  with the SDK's `<Amount>` (minor units, per currency) and hide figures in
  charts when `privacyMode` is on; a widget never touches the network. A widget
  that throws on the dashboard keeps that error: `get_widget` returns it as
  `last_error` with its revision, and `update_widget` saves the fix as a new
  revision. Clients that show MCP Apps draw a live preview of the widget under
  `create_widget`, `update_widget` and `get_widget`. Whatever the client,
  `render_widget` lets you see it yourself: it draws the widget with the user's
  data in its desktop dashboard cell and on a phone (`device` `both`, the
  default; or another `width`/`height`, in `light` or `dark`) and answers, for
  each device, with its `html`, compacted, and `diagnostics` measured in the
  browser: text cut off, content the cell clips or that is wider than it,
  charts with no size or no series, a cell left mostly empty. It draws the
  widget as it first renders, so a closed `Dialog` or menu is not in it; pass
  `open_dialogs: true` to also draw every `Dialog` open (the widget code is not
  changed: never set its `open` to true to check it), each with its `html`
  and `diagnostics`, its lazy data loaded; menus and popovers stay closed. Call it after
  every save, review both the desktop and the phone render, fix what they
  find with `update_widget`, and render again. A widget can keep a little state
  the user changes from it (a month marked as skipped, a target they type): its
  manifest declares each key under `state` with its type and default (see
  `get_widget_sdk`), the widget reads and writes it with `useWidgetState(key)`
  from a user action (a click, a field committed), and it is kept with the widget, the same on every dashboard.
  It is the user's data, not code: `get_widget` returns its current values,
  `set_widget_state` writes them (no new revision), and an `update_widget` that
  drops a key or changes its type drops what was stored in it, listed in
  `state_dropped_keys`. A data call only a detail view needs (a "See more"
  Dialog with a longer history) is marked `lazy: true`: the dashboard leaves
  it out of `useWidgetData()` and the widget loads it with
  `useLazyWidgetData(key).load(params?)`, optionally with other params its
  endpoint takes (see `get_widget_sdk`); the previews answer it with the
  manifest's own params.

Write tools (create_account, update_account, create_transaction,
update_transaction, delete_transaction, split_transaction,
merge_transaction_splits, categorize_transaction, label_transaction,
create_balance, apply_automation_rule, create_savings_goal, update_savings_goal,
create_dashboard, create_widget, update_widget, place_widget, remove_widget,
set_widget_state and full CRUD for budgets, categories, labels and automation rules) require a
read & write token; a read-only token can analyse data but never change it.
Manual transactions can be created on any account, bank-connected ones included
— a sync never removes them.
Bank/imported transactions keep their core fields protected: only a
manually-created one can change its amount, currency, account or counterparty
names. Their date and description can change, as in the app, and they can be
deleted (the next sync does not bring them back). Renaming one keeps the text
it arrived with in `source_description` (read-only), which import dedup and
automation rules keep matching on, so a rename never breaks them.
To clean up descriptions (e.g. "make my bank descriptions readable"), find the
rows with `search_transactions`, then call `update_transaction` with a new
`description` for each one. A row whose `description` already differs from its
`source_description` was renamed before: skip it, so running the clean-up again
changes nothing. Skip split parts (`split_parent_id` set) too: they keep the
original's description and refuse a rename. One part of a split keeps
every core field, its date included, and cannot be deleted on its own.
Their notes and category are not locked — `update_transaction` writes those on
any transaction, split parts included — and labelling and splitting work on any
transaction too.
Balances can only be recorded on non-connected accounts, since a connected
account's balances come from the bank and would be overwritten.
Accounts come in two kinds and the difference decides what can be written.
`create_account` opens a manual account of any of the eight types — a loan or a
property takes its own details (interest rate and term, purchase price and date)
and, given a balance, gets the monthly history in between generated for it, the
older part in the background. A bank-connected account cannot be created at all:
one is only born when the user goes through their bank's consent flow in the
Whisper Money app, so ask them to connect the bank there rather than trying to
build one.
`update_account` changes only the fields it is passed. On a manual account that
is everything: name, type, currency, bank, ownership share and the loan/property
details. On a connected account only the name and the ownership fields can
change — the currency is what its whole synced history is denominated in, the
bank comes from the connection, and the type can only move between the four
types that keep a transaction ledger (checking, credit_card, savings, others),
since the others would leave the sync nowhere to write. Neither tool archives,
hides or deletes an account; the user does that in the app. Retyping a loan or a
property to something else keeps its details (interest rate, purchase price) and
any mortgage link on file but stops using them, so confirm it with the user
first.
`ownership_percentage` below 100 means the user only owns that share of the
account, and the app counts only that slice of it in their figures — changing it
also reweighs the budgets that already counted the account.
When a credit card row carries `credit_card_statement`, it is an estimate of the
next charge (`is_final` false means the cycle is still open), computed from the
statement dates in `credit_card_detail`; it is not a transaction. Those dates are
one cycle, and later cycles repeat monthly or weekly from them, as
`statement_frequency` says.
`credit_card_usage` is how much of the card is in use: `used` adds up what is
still to be charged between `period_from` and today (the pending statement plus
the open cycle, or the calendar month when the card has no statement dates),
less the payments made on those statements (none is subtracted without
statement dates), never below 0. `available` is `limit` minus it, negative when
over the limit, null while `credit_limit` is not set. A credit card has no balance:
`create_account` refuses one for it and `create_balance` rejects the card.
MARKDOWN)]
class WhisperMoneyServer extends Server
{
    /**
     * Tools served only to users with a feature flag on (each one's
     * shouldRegister() checks it). They are not public yet, so the landing
     * page's tool counts and chatgpt-app-submission.json leave them out until
     * the flag reaches everyone.
     *
     * @api Consumed by LandingToolCountTest, which static analysis does not scan.
     *
     * @var list<class-string<Tool>>
     */
    public const FLAGGED_TOOLS = [
        GetForecast::class,
    ];

    /** @var array<int, class-string<Tool>> */
    protected array $tools = [
        // Read
        SearchTransactions::class,
        SpendingByCategory::class,
        SpendingByLabel::class,
        AggregateTransactions::class,
        GetCashflow::class,
        GetNetWorth::class,
        GetForecast::class,
        GetCreditCardUsage::class,
        GetMonthlySavings::class,
        ListAccounts::class,
        ListCategories::class,
        ListLabels::class,
        ListBudgets::class,
        ListSavingsGoals::class,
        ListAutomationRules::class,
        ListSpaces::class,
        ListAchievements::class,
        ListDashboards::class,
        GetWidgetSdk::class,
        GetWidget::class,
        RenderWidget::class,

        // Write
        CreateAccount::class,
        UpdateAccount::class,
        CreateTransaction::class,
        UpdateTransaction::class,
        DeleteTransaction::class,
        SplitTransaction::class,
        MergeTransactionSplits::class,
        CategorizeTransaction::class,
        LabelTransaction::class,
        CreateBalance::class,
        CreateCategory::class,
        UpdateCategory::class,
        DeleteCategory::class,
        CreateLabel::class,
        UpdateLabel::class,
        DeleteLabel::class,
        CreateAutomationRule::class,
        UpdateAutomationRule::class,
        DeleteAutomationRule::class,
        ApplyAutomationRule::class,
        CreateBudget::class,
        UpdateBudget::class,
        DeleteBudget::class,
        CreateSavingsGoal::class,
        UpdateSavingsGoal::class,
        CreateDashboard::class,
        CreateWidget::class,
        UpdateWidget::class,
        PlaceWidget::class,
        RemoveWidget::class,
        SetWidgetState::class,
    ];

    /** @var array<int, class-string<Server\Resource>> */
    protected array $resources = [
        WidgetPreview::class,
    ];
}
