import {
    breakdown as cashflowBreakdown,
    sankey as cashflowSankey,
    summary as cashflowSummary,
    trend as cashflowTrend,
} from '@/actions/App/Http/Controllers/Api/CashflowAnalyticsController';
import { useJsonResources } from '@/hooks/use-json-resources';
import { type CashflowPeriodType, rangeQuery } from '@/lib/cashflow-view';
import { Category } from '@/types/category';
import { endOfMonth, startOfMonth } from 'date-fns';

export type { CashflowPeriodType };

export interface CashflowSummary {
    income: number;
    expense: number;
    net: number;
    savings_rate: number;
    savings: number;
    investments: number;
    /** Positive margins of the open budget periods overlapping the range: yearly budgets when it is longer than a quarter, weekly to monthly ones (plus quarterly ones when it is longer than a month) otherwise. */
    reserved?: number;
    budgets?: CashflowBudgetMargin[];
    /** Present on both the current and the previous period, unlike reserved and budgets. Expenses on what budgets marked fixed track; counts a transaction also tracked by a variable budget. */
    fixed_expense?: number;
    /** Expenses on what budgets marked variable track (and no fixed one does). */
    variable_expense?: number;
    /** Expenses no budget tracks; fixed + variable + general adds up to expense. */
    general_expense?: number;
}

export interface CashflowBudgetMargin {
    budget_id: string;
    budget_period_id: string;
    name: string;
    start_date: string;
    end_date: string;
    expense_type: 'fixed' | 'variable';
    allocated: number;
    spent: number;
    /** allocated − spent; negative when over budget. */
    margin: number;
}

export interface SankeyCategory {
    category: Category;
    category_id: string;
    amount: number;
    has_children?: boolean;
    is_direct?: boolean;
}

export interface SankeyData {
    income_categories: SankeyCategory[];
    expense_categories: SankeyCategory[];
    total_income: number;
    total_expense: number;
}

export interface TrendDataPoint {
    month: string;
    income: number;
    expense: number;
    net: number;
}

export interface BreakdownItem {
    category: Category | null;
    category_id: string | null;
    amount: number;
    percentage: number;
    previous_amount: number;
    has_children?: boolean;
    is_direct?: boolean;
}

/**
 * A breakdown row's identity: a parent's "direct" row shares its category id
 * with the parent. The server (rust/src/services/cashflow_analytics.rs) keys
 * rows the same way.
 */
export function breakdownRowKey(item: BreakdownItem): string {
    return `${item.category_id ?? 'uncategorized'}:${item.is_direct ? 'direct' : 'node'}`;
}

export interface BreakdownData {
    data: BreakdownItem[];
    total: number;
    previous_total: number;
}

export interface CashflowData {
    summary: {
        current: CashflowSummary;
        previous: CashflowSummary;
    };
    sankey: SankeyData;
    trend: TrendDataPoint[];
    incomeBreakdown: BreakdownData;
    expenseBreakdown: BreakdownData;
    isLoading: boolean;
    hasError: boolean;
}

interface UseCashflowDataOptions {
    from: Date;
    to: Date;
    periodType: CashflowPeriodType;
    /** Narrows the trend and the sankey to this category and its subcategories. */
    categoryId?: string | null;
}

const emptyBreakdown: BreakdownData = {
    data: [],
    total: 0,
    previous_total: 0,
};

const emptySummary: CashflowSummary = {
    income: 0,
    expense: 0,
    net: 0,
    savings_rate: 0,
    savings: 0,
    investments: 0,
};

const emptyData: Omit<CashflowData, 'isLoading' | 'hasError'> = {
    summary: { current: emptySummary, previous: emptySummary },
    sankey: {
        income_categories: [],
        expense_categories: [],
        total_income: 0,
        total_expense: 0,
    },
    trend: [],
    incomeBreakdown: emptyBreakdown,
    expenseBreakdown: emptyBreakdown,
};

type CashflowAnswers = [
    summary: CashflowData['summary'],
    sankey: CashflowData['sankey'],
    trend: { data: CashflowData['trend'] },
    incomeBreakdown: CashflowData['incomeBreakdown'],
    expenseBreakdown: CashflowData['expenseBreakdown'],
];

export function useCashflowData({
    from,
    to,
    periodType,
    categoryId = null,
}: UseCashflowDataOptions): CashflowData & { refetch: () => void } {
    const periodQuery = rangeQuery({ from, to });
    const isolation = categoryId ? { category_id: categoryId } : {};
    const trendQuery =
        periodType === 'month'
            ? { months: 12, to: periodQuery.to, ...isolation }
            : { ...periodQuery, ...isolation };

    const { data, isLoading, hasError, refetch } =
        useJsonResources<CashflowAnswers>([
            cashflowSummary.url({ query: periodQuery }),
            cashflowSankey.url({ query: { ...periodQuery, ...isolation } }),
            cashflowTrend.url({ query: trendQuery }),
            cashflowBreakdown.url({
                query: { ...periodQuery, type: 'income' },
            }),
            cashflowBreakdown.url({
                query: { ...periodQuery, type: 'expense' },
            }),
        ]);

    if (data === null) {
        return { ...emptyData, isLoading, hasError, refetch };
    }

    const [summary, sankey, trend, incomeBreakdown, expenseBreakdown] = data;

    return {
        summary,
        sankey,
        trend: trend.data,
        incomeBreakdown,
        expenseBreakdown,
        isLoading,
        hasError,
        refetch,
    };
}

export function getDefaultPeriod(): { from: Date; to: Date } {
    const now = new Date();
    return {
        from: startOfMonth(now),
        to: endOfMonth(now),
    };
}
