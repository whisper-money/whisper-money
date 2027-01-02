import {
    type ForecastRecurringCharge,
    type RecurringChargeSuggestion,
} from '@/types/forecast';

/**
 * A recurring charge for a test: a €15.99 monthly subscription on
 * "Checking", named after its key.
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
        kind: 'subscription',
        kindSource: 'user',
        isNew: false,
        changedConcept: null,
        ...overrides,
    };
}

/** A suggestion for a test: a reworded €29.99 subscription on "Checking". */
export function recurringChargeSuggestion(
    overrides: Partial<RecurringChargeSuggestion> = {},
): RecurringChargeSuggestion {
    return {
        chargeKey: 'youtube',
        chargeName: 'Pago en GOOGLE*YOUTUBEPREMIUM',
        accountName: 'Checking',
        currencyCode: 'EUR',
        chargeAmount: 2999,
        chargeLastDate: '2026-12-03',
        transactionId: 'reworded',
        conceptName: 'Pago en Google YouTube',
        amount: 2999,
        date: '2027-01-02',
        reason: 'same_amount_and_date',
        ...overrides,
    };
}
