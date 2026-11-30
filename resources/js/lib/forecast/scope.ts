import { type ForecastAllData, type ForecastData } from '@/types/forecast';

/**
 * What the page's `account` query names for the view shown: the account's
 * id, or `mine` / `all` for several accounts together.
 */
export function forecastView(forecast: ForecastData | ForecastAllData): string {
    return forecast.scope === 'account' ? forecast.account.id : forecast.scope;
}
