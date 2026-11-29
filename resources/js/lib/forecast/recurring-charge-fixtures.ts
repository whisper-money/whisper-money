import { type ForecastRecurringCharge } from '@/types/forecast';

/**
 * A recurring charge for a test: a €15.99 monthly subscription on
 * "Checking", named after its key, nothing kept or dropped.
 */
export function recurringCharge(
    overrides: Partial<ForecastRecurringCharge> &
        Pick<ForecastRecurringCharge, 'key'>,
): ForecastRecurringCharge {
    return {
        name: overrides.key,
        accountId: 'checking',
        accountName: 'Checking',
        currencyCode: 'EUR',
        frequency: 'monthly',
        amount: 1599,
        monthly: 1599,
        yearly: 19188,
        lastChargedOn: '2026-11-05',
        nextChargeOn: '2026-12-05',
        transactionIds: [],
        canDrop: true,
        kind: 'subscription',
        kindSource: 'user',
        drop: null,
        kept: false,
        ...overrides,
    };
}
