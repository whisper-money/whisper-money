import {
    type ExpandableForecastItem,
    type ForecastFrequency,
    type ProjectedMonth,
    type ProjectionInput,
} from '@/lib/forecast/types';
import { type AccountType } from '@/types/account';

/**
 * The forecast page's payload, as rust/src/services/forecast/presenter.rs
 * builds it. Money is in signed minor units of the account's currency, months
 * are `YYYY-MM`. Without Pro only the month in progress and the next one carry
 * figures: the later months are listed as `locked`, with nothing in them.
 */

export type ForecastHorizon = 3 | 6 | 12;

export type ForecastAlertLevel = 'strong' | 'soft' | 'ok';

export type ForecastMonthStatus = 'current' | 'future' | 'locked';

export type ForecastLineKind =
    | 'weekly'
    | 'monthly'
    | 'bimonthly'
    | 'quarterly'
    | 'semiannual'
    | 'yearly'
    | 'once'
    | 'transfer';

/** `estimate`: a usual transfer between the user's accounts, read-only. */
export type ForecastLineSource =
    'detected' | 'manual' | 'suggested' | 'estimate';

/**
 * The line an account with only a balance history is projected along, from
 * its month-end balances of the last 12 complete months. `monthly` is null
 * when fewer than 4 of them had a balance: the account is then kept flat.
 */
export interface ForecastTrend {
    monthly: number | null;
    band: number | null;
    points: number;
}

export interface ForecastAccountTab {
    id: string;
    name: string;
    type: AccountType;
    currencyCode: string;
    /** Counted in the total but never warns nor lends. */
    projectionOnly: boolean;
    /** Null when the account is projected from its movements. */
    trend: ForecastTrend | null;
    hasAlert: boolean;
}

/** An account of the space, and whether the forecast covers it. */
export interface ForecastAccountChoice {
    id: string;
    name: string;
    type: string;
    included: boolean;
    projectionOnly: boolean;
}

export interface ForecastAccountSummary {
    id: string;
    name: string;
    type: string;
    currencyCode: string;
    minimumBalance: number | null;
    /** Yearly growth of an investment or property, in basis points. */
    annualRateBps: number | null;
    /** Counted in the total but never warns nor lends: an investment, a pension, another kind of account. */
    projectionOnly: boolean;
    /** Null when the account is projected from its movements. */
    trend: ForecastTrend | null;
    /** The balance the warnings read against; null for an account that never warns (anything but checking and savings). */
    alertThreshold: number | null;
}

export interface ForecastMonthColumn {
    month: string;
    status: ForecastMonthStatus;
}

export interface ForecastPastMonth {
    month: string;
    income: number;
    expenses: number;
    /** Null before the account's balance history starts. */
    close: number | null;
    min: number | null;
}

export interface ForecastAlert {
    level: ForecastAlertLevel;
    month: string | null;
    min: number | null;
    minDate: string | null;
    softMonths: string[];
    causes: { name: string; amount: number }[];
    /** The transfer the strong warning offers, when another account can lend. */
    transfer: ForecastTransferSuggestion | null;
}

export interface ForecastTransferSuggestion {
    fromAccountId: string;
    /** Positive, in minor units. */
    amount: number;
    date: string;
    month: string;
}

/** A payment that paid the line, signed from the line's own account. */
export interface ForecastLinePayment {
    occurrenceDate: string;
    planned: number;
    real: number;
}

export interface ForecastKpis {
    balanceToday: number;
    end: { month: string; close: number; band: number };
    lowest: { month: string; min: number; minDate: string | null };
    /** Percentage of the spend that is concrete, or null with no spend. */
    concreteShare: number | null;
}

export interface ForecastCurrentCell {
    planned: number | null;
    real: number | null;
    /** The day the line is due this month, when it is. */
    date: string | null;
    status: 'matched' | 'pending' | 'none';
}

export interface ForecastLine {
    id: string;
    name: string;
    kind: ForecastLineKind;
    source: ForecastLineSource;
    /** The line the user is simulating: never stored, so it cannot be edited from the plan. */
    simulated: boolean;
    anchorDate: string;
    direction: 'in' | 'out' | null;
    counterpartyName: string | null;
    amounts: Record<string, number>;
    current: ForecastCurrentCell;
    accountId: string;
    categoryId: string | null;
    /** The line as the client engine expands it, up to the last month shown. */
    definition: ExpandableForecastItem;
    /** The date the schedule gives the line's occurrence in each month shown. */
    occurrenceDates: Record<string, string>;
    /** What a transaction's description must contain to pay it, when the rule is that simple. */
    matchText: string | null;
    amountTolerance: number;
    dateWindowDays: number;
    payments: ForecastLinePayment[];
}

export interface ForecastEstimate {
    /** Income comes in, spend goes out. */
    kind: 'income' | 'expense';
    basis: 'median' | 'budget' | 'adjustment' | null;
    budgetAmount: number | null;
    /** Signed amounts by month (income positive, spend negative), the month in progress left out. */
    amounts: Record<string, number>;
    /** The month in progress, all positive: `spent` is what already went out (or came in, for income). */
    current: { spent: number; planned: number; left: number } | null;
}

export interface ForecastGroup {
    key: string;
    section: 'income' | 'expenses';
    categoryId: string | null;
    name: string | null;
    icon: string | null;
    color: string | null;
    items: ForecastLine[];
    estimate: ForecastEstimate | null;
}

export interface ForecastPlan {
    income: ForecastGroup[];
    expenses: ForecastGroup[];
    transfers: ForecastLine[];
}

interface ForecastBase {
    today: string;
    horizon: ForecastHorizon;
    isPro: boolean;
    /** Every account of the space, by name, with whether the forecast covers it. */
    accountChoices: ForecastAccountChoice[];
}

export interface ForecastEmpty extends ForecastBase {
    scope: 'account' | 'all';
    account: null;
    accounts: [];
}

export interface ForecastData extends ForecastBase {
    scope: 'account';
    currencyCode: string;
    account: ForecastAccountSummary;
    accounts: ForecastAccountTab[];
    months: ForecastMonthColumn[];
    /** The month in progress (from today on) and the visible future months. */
    projection: ProjectedMonth[];
    past: ForecastPastMonth[];
    alert: ForecastAlert;
    lockedAlertCount: number | null;
    kpis: ForecastKpis;
    plan: ForecastPlan;
}

/**
 * A yearly payment the history suggests, as
 * rust/src/services/forecast/review.rs sends it. `amount` is
 * signed from the account, in its minor units; `key` is what the review
 * sends back to add or dismiss it.
 */
export interface ForecastAnnualSuggestion {
    key: string;
    name: string;
    accountId: string;
    accountName: string | null;
    currencyCode: string;
    nextDate: string;
    amount: number;
    /** The charges it stands on, oldest first. */
    evidence: { date: string; amount: number }[];
}

export interface ForecastReviewAccount {
    id: string;
    name: string;
    currencyCode: string;
}

/**
 * One row of the review's first step: what a parent category (null for
 * "Other income" / "Other spending") is expected to move on one account
 * next month, positive, in the account's currency.
 */
export interface ForecastReviewEstimate {
    accountId: string;
    accountName: string | null;
    currencyCode: string;
    categoryId: string | null;
    name: string | null;
    kind: 'income' | 'expense';
    amount: number;
    basis: 'median' | 'budget' | 'adjustment';
    budgetAmount: number | null;
}

/** A usual transfer between two of the user's accounts next month, positive. */
export interface ForecastReviewTransfer {
    key: string;
    fromAccountName: string;
    toAccountName: string;
    amount: number;
    currencyCode: string;
}

/** How next month is estimated; the totals are in the user's currency. */
export interface ForecastReviewEstimates {
    /** `Y-m`. */
    month: string;
    currencyCode: string;
    income: ForecastReviewEstimate[];
    expenses: ForecastReviewEstimate[];
    transfers: ForecastReviewTransfer[];
    totals: { income: number; expenses: number; net: number };
    /** Currencies without a rate today, left out of the totals. */
    unconvertedCurrencies: string[];
    /** Budgets the forecast cannot stand on: their categories use the median. */
    unusableBudgets: string[];
}

/**
 * Too much money without a category over the last three complete months
 * (`from`–`to`, `Y-m-d`): how many transactions, and how much a month in
 * the user's currency.
 */
export interface ForecastReviewUncategorized {
    count: number;
    monthlyAmount: number;
    currencyCode: string;
    from: string;
    to: string;
    /** The accounts counted, so the list shows only theirs. */
    accountIds: string[];
}

export interface ForecastReview {
    /** The account reviewed; null for every included account. */
    accountId: string | null;
    /** Null while 20 % or less of the money has no category. */
    uncategorized: ForecastReviewUncategorized | null;
    /** Null without an account to estimate. */
    estimates: ForecastReviewEstimates | null;
    annual: ForecastAnnualSuggestion[];
    accounts: ForecastReviewAccount[];
}

export interface ForecastReviewPrompt {
    /** Whether the space has any forecast line. */
    hasLines: boolean;
    /** Whether the user answered the review in this space. With neither, the review opens on its own. */
    reviewed: boolean;
}

/*
 * The "All accounts" view (`?account=all`), as
 * rust/src/services/forecast/all_accounts.rs builds it. The total,
 * the KPIs and each category's totals are in the user's currency
 * (`currencyCode`); each line, estimated rest and account in its own.
 */

/** The estimated rest of one account under a parent category. */
export interface ForecastAccountEstimate extends ForecastEstimate {
    accountId: string;
}

/** A parent category summed across the accounts. */
export interface ForecastAllGroup extends Omit<ForecastGroup, 'estimate'> {
    estimates: ForecastAccountEstimate[];
    /** What the category adds up to by month, in the user's currency. */
    totals: Record<string, number>;
    /** What it really added up to in the month in progress so far. */
    current: { real: number; pending: boolean };
}

/** One account's own projection, in its currency. */
export interface ForecastAccountForecast extends ForecastAccountSummary {
    projection: ProjectedMonth[];
}

/**
 * `split`: an account runs short and what the others have above their
 * threshold covers it; `short`: it does not, so the total does not hold.
 */
export type ForecastAllAlertLevel = 'split' | 'short' | 'soft' | 'ok';

export interface ForecastAllAlert {
    level: ForecastAllAlertLevel;
    /** The account in the worst trouble. */
    accountId: string | null;
    month: string | null;
    min: number | null;
    minDate: string | null;
    softMonths: string[];
    transfer: ForecastTransferSuggestion | null;
}

export interface ForecastAllKpis {
    balanceToday: number;
    accountCount: number;
    end: { month: string; close: number; band: number };
    /** Income less expenses over the months shown. */
    saved: number;
    /** The estimated growth over the months shown. */
    growth: number;
    /** What the transfers between the accounts move over the months shown. */
    moved: number;
}

export interface ForecastAllPlan {
    income: ForecastAllGroup[];
    expenses: ForecastAllGroup[];
    /** Signed from the destination: the positive amount moved. */
    transfers: ForecastLine[];
    growth: Record<string, number>;
    /** What the transfers change the total by: zero unless one leaves the forecast. */
    transferEffect: Record<string, number>;
}

/**
 * Several accounts together: `all` of them, or `mine`, the day-to-day money
 * (every account but the projection-only ones), which the page opens on and
 * the filter calls "Available money".
 */
export interface ForecastAllData extends ForecastBase {
    scope: 'all' | 'mine';
    currencyCode: string;
    account: null;
    accounts: ForecastAccountTab[];
    months: ForecastMonthColumn[];
    /** The total of every account counted. */
    projection: ProjectedMonth[];
    /** Currencies with no rate today: their accounts are left out of the total. */
    unconvertedCurrencies: string[];
    past: ForecastPastMonth[];
    accountForecasts: ForecastAccountForecast[];
    alert: ForecastAllAlert;
    lockedAlertCount: number | null;
    kpis: ForecastAllKpis;
    plan: ForecastAllPlan;
}

/** The fields of the "add" sheet, as the server validated them. */
export interface ForecastSimulationFields {
    type: 'expense' | 'income' | 'transfer';
    name?: string | null;
    account_id: string;
    destination_account_id?: string | null;
    category_id?: string | null;
    amount: number;
    date: string;
    frequency: ForecastFrequency;
    ends_on?: string | null;
}

/** One month of an account the simulated line moves, without it and with it. */
export interface ForecastSimulationMonth {
    month: string;
    before: number;
    after: number;
    beforeMin: number;
    afterMin: number;
}

export interface ForecastSimulationAccount {
    id: string;
    name: string;
    currencyCode: string;
    /** The account the money leaves, or the one it reaches. */
    role: 'from' | 'to';
    /** The balance the account warns under; null when it never warns. */
    threshold: number | null;
    months: ForecastSimulationMonth[];
}

/**
 * Whether the simulation improves or worsens the user's money, worked out
 * server-side (ForecastSimulationVerdict) over the months shown.
 */
export interface ForecastSimulationVerdict {
    level: 'improves' | 'worsens' | 'neutral';
    /** The signal the level comes from, which the supporting line tells. */
    reason: 'alert' | 'lowest' | 'growth' | 'netWorth' | 'none';
    /** What it does to the warnings: the worst it does to an account it moves. */
    alert: {
        effect:
            'fixes' | 'creates' | 'worsens' | 'eases' | 'unchanged' | 'none';
        accountId: string | null;
        accountName: string | null;
        month: string | null;
    };
    /** The lowest point of the account with a minimum it lowers the most. */
    lowest: {
        accountId: string;
        accountName: string;
        currencyCode: string;
        before: number;
        after: number;
        monthsBelowBefore: number;
        monthsBelowAfter: number;
    } | null;
    /** The total of every account at the end of the months shown, in the user's currency. */
    netWorth: {
        month: string;
        before: number;
        after: number;
        currencyCode: string;
    };
}

/** The fields of the line sheet, as the server validated them. */
export interface ForecastSimulationChangeFields {
    scope: 'occurrence' | 'from_here';
    occurrence_date: string;
    amount?: number | null;
    frequency?: ForecastFrequency | null;
    day?: number | null;
}

/** A change to one of the user's lines, being simulated. */
export interface ForecastSimulationChange {
    itemId: string;
    name: string;
    accountId: string;
    /** The positive amount the occurrence changed has without the change. */
    before: number;
    /** The line as it is stored, without the change. */
    definition: ExpandableForecastItem;
    fields: ForecastSimulationChangeFields;
}

/**
 * What the user is simulating (a new line, `fields`, or a change to one of
 * theirs, `change`), and what it does to each account it moves.
 */
export interface ForecastSimulation {
    fields: ForecastSimulationFields | null;
    change: ForecastSimulationChange | null;
    accounts: ForecastSimulationAccount[];
    verdict: ForecastSimulationVerdict;
    /** The view's balance line without the simulation; null when it does not move the view. */
    baseline: { month: string; close: number }[] | null;
}

export interface ForecastPageProps {
    forecast: ForecastData | ForecastAllData | ForecastEmpty;
    projectionInput: ProjectionInput | null;
    /** Null unless the user is simulating a line. */
    simulation: ForecastSimulation | null;
    reviewPrompt: ForecastReviewPrompt;
    /** Suggestions not answered yet; deferred, so undefined at first. */
    newSuggestionCount?: number;
    /** Only sent when the page asks for it (`only: ['review']`). */
    review?: ForecastReview;
}

/** A charge that repeats, on the Transactions page's "Recurring charges" panel. */
export interface ForecastRecurringCharge {
    /** Names the charge across visits, for moving it to a kind. */
    key: string;
    name: string;
    accountId: string;
    accountName: string | null;
    currencyCode: string;
    frequency:
        | 'weekly'
        | 'monthly'
        | 'bimonthly'
        | 'quarterly'
        | 'semiannual'
        | 'yearly';
    /** The median of its last three charges, positive, in minor units. */
    amount: number;
    /** What it costs a month and a year at its frequency. */
    monthly: number;
    yearly: number;
    /** `YYYY-MM-DD`. */
    lastChargedOn: string;
    /**
     * `YYYY-MM-DD`: when the next charge is due, one period after the one
     * `lastChargedOn` paid. Already past when the charge is late or stopped.
     */
    nextChargeOn: string;
    /** The transactions it was detected from, oldest first. */
    transactionIds: string[];
    /**
     * The tab the user moved it to or, for Pro users with AI consent, the
     * one the AI put it in; null until either does.
     */
    kind: 'subscription' | 'fixed' | null;
    /** Who set `kind`; null for a charge nobody looked at yet. */
    kindSource: 'user' | 'ai' | null;
    /**
     * The user never opened the panel with it in it. Opening the panel
     * marks every charge in it as seen.
     */
    isNew: boolean;
    /**
     * The new concept it was linked to by itself in the last 30 days: its
     * first payment was on `since` (`YYYY-MM-DD`), and deleting the link
     * `linkId` undoes it.
     */
    changedConcept: { linkId: string; name: string; since: string } | null;
}

/**
 * A charge that stopped arriving and a new concept that may have taken its
 * place, for the user to say. The charge may not be in `charges` any more.
 * Answered with `{ key: chargeKey, transaction_id: transactionId }`, sent to
 * the links to accept it or to the rejections. Amounts are positive, in minor
 * units.
 */
export interface RecurringChargeSuggestion {
    chargeKey: string;
    chargeName: string;
    accountName: string;
    currencyCode: string;
    /** What the charge's last payment took, and its `YYYY-MM-DD`. */
    chargeAmount: number;
    chargeLastDate: string;
    /** The concept's first payment. */
    transactionId: string;
    conceptName: string;
    amount: number;
    /** `YYYY-MM-DD`. */
    date: string;
    reason: 'same_amount_and_date' | 'price_changed' | 'several_candidates';
}

export interface ForecastRecurringCharges {
    /** The most expensive a month first. */
    charges: ForecastRecurringCharge[];
    /** At most one for each charge and concept. */
    suggestions: RecurringChargeSuggestion[];
    /** What they all cost a month and a year, per currency. */
    totals: { currencyCode: string; monthly: number; yearly: number }[];
    /**
     * The charges nobody classified yet (`kind` null) or new to the user
     * (`isNew`), each counted once, and the suggestions: what the header
     * button shows.
     */
    unreviewedCount: number;
    /**
     * The charges the user said are not recurring: out of `charges`, the
     * totals and the count, listed apart so they can be restored.
     */
    dismissed: ForecastDismissedRecurringCharge[];
}

/** A charge the user dismissed as not recurring. */
export type ForecastDismissedRecurringCharge = Pick<
    ForecastRecurringCharge,
    'key' | 'name' | 'accountName' | 'currencyCode' | 'frequency' | 'amount'
>;

/** One calendar month of a charge's history: what it took, and how many times. */
export interface RecurringChargeMonth {
    /** `YYYY-MM`. */
    month: string;
    /** Positive, in minor units; 0 for a month it took nothing. */
    amount: number;
    count: number;
}

/** One of the transactions a charge was detected from. */
export interface RecurringChargeTransaction {
    id: string;
    /** The linked concept that put it in the charge; null for the charge's own. */
    linkId: string | null;
    /** `YYYY-MM-DD`. */
    date: string;
    description: string;
    accountName: string | null;
    categoryName: string | null;
    /** Signed, in minor units. */
    amount: number;
    currencyCode: string;
}

/** What the bank calls some of a charge's payments. */
export interface RecurringChargeConcept {
    /** The link to undo; null for the charge's own concept. */
    id: string | null;
    name: string;
    /** `YYYY-MM-DD`; null when none of its payments are in the charge. */
    firstDate: string | null;
    lastDate: string | null;
    count: number;
    source: 'user' | 'auto' | null;
}

/** A payment that can be added to a charge. */
export interface RecurringLinkCandidate {
    id: string;
    /** `YYYY-MM-DD`. */
    date: string;
    /** Its concept, which is what gets linked. */
    name: string;
    description: string;
    /** What the bank calls it, though the user renamed it. */
    sourceText: string;
    /** The recurring charge it is in now, which it would leave. */
    chargeName: string | null;
    /** Signed, in minor units. */
    amount: number;
    currencyCode: string;
    /** The payments that share its concept, itself included. */
    count: number;
}

export interface RecurringLinkMatch extends RecurringLinkCandidate {
    reason: 'same_amount' | 'similar_amount';
}

/**
 * What the picker of a charge's detail offers, as present() in
 * rust/src/services/forecast/recurring_link_candidates.rs builds it.
 */
export interface RecurringLinkCandidates {
    /** The one that looks like the charge's next payment. */
    match: RecurringLinkMatch | null;
    /** Newest first. */
    others: RecurringLinkCandidate[];
}

/** A charge a transaction can be added to. */
export type RecurringChargeCandidate = Pick<
    ForecastRecurringCharge,
    'key' | 'name' | 'frequency' | 'amount' | 'currencyCode' | 'lastChargedOn'
>;

/**
 * What the picker of a transaction's menu offers, as present() in
 * rust/src/services/forecast/recurring_charge_candidates.rs builds it.
 */
export interface RecurringChargeCandidates {
    /** Why no charge can take it. */
    unavailable:
        | 'other_space'
        | 'no_concept'
        | 'account_left_out'
        | 'out_of_history'
        | null;
    /** What gets linked; null when no charge can take it. */
    concept:
        | (Pick<RecurringLinkCandidate, 'sourceText' | 'count'> & {
              /** The one to link it by: another with its text when it is too old. */
              transactionId: string;
              /** The charge it is in now, by a link or because it makes it up. */
              charge: {
                  key: string;
                  name: string;
                  /** The link that puts it there; null when it makes it up. */
                  linkId: string | null;
              } | null;
          })
        | null;
    /** The one the transaction looks like the next payment of. */
    match:
        (RecurringChargeCandidate & Pick<RecurringLinkMatch, 'reason'>) | null;
    /** The most expensive a month first. */
    others: RecurringChargeCandidate[];
}

/**
 * One charge opened from the "Recurring charges" panel, as
 * history_of() in rust/src/services/forecast/recurring.rs builds it: the last
 * 12 months, the current one included.
 */
export interface RecurringChargeHistory {
    /** Oldest first, always 12. */
    months: RecurringChargeMonth[];
    /** Newest first. */
    transactions: RecurringChargeTransaction[];
    /** The charge's own first, then the linked ones, oldest link first. */
    concepts: RecurringChargeConcept[];
    /** False for a charge recognized only by its amount and day. */
    canLinkConcepts: boolean;
    /** Positive; null when it took nothing in the window. */
    lastCharge: number | null;
    total: number;
    /** Over the months since it first shows up in the window. */
    average: number;
}
