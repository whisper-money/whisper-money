import { type ProjectionInput } from '@/lib/forecast/types';
import {
    type ForecastSimulationAccount,
    type ForecastSimulationFields,
} from '@/types/forecast';

/**
 * The id of the line being simulated, as the server gives it
 * (ForecastItem::SIMULATED_ID): it is never stored.
 */
export const SIMULATED_LINE_ID = '00000000-0000-0000-0000-000000000000';

/**
 * The projection input without the line being simulated: what the forecast
 * is when the simulation is left out, so the sheet that changes it compares
 * against the forecast without it rather than counting it twice.
 */
export function withoutSimulation(input: ProjectionInput): ProjectionInput {
    return {
        ...input,
        occurrences: input.occurrences.filter(
            (occurrence) => occurrence.itemId !== SIMULATED_LINE_ID,
        ),
    };
}

/** What the "add" sheet opens on to change the simulation. */
export function simulationPrefill(fields: ForecastSimulationFields) {
    return {
        type: fields.type,
        name: fields.name ?? '',
        accountId: fields.account_id,
        destinationAccountId: fields.destination_account_id ?? null,
        categoryId: fields.category_id ?? null,
        amount: fields.amount,
        date: fields.date,
        frequency: fields.frequency,
        endsOn: fields.ends_on ?? '',
    };
}

/** The last month shown of an account the simulation moves, and how it changes. */
export function simulationEnd(account: ForecastSimulationAccount) {
    const last = account.months[account.months.length - 1];
    const firstShort =
        account.threshold === null
            ? undefined
            : account.months.find(
                  (month) =>
                      month.afterMin < (account.threshold ?? 0) &&
                      month.beforeMin >= (account.threshold ?? 0),
              );

    return {
        month: last?.month ?? null,
        before: last?.before ?? 0,
        after: last?.after ?? 0,
        change: (last?.after ?? 0) - (last?.before ?? 0),
        /** The first month the simulation takes the account under its threshold, when it does. */
        shortMonth: firstShort?.month ?? null,
        lowest: Math.min(...account.months.map((month) => month.afterMin)),
    };
}
