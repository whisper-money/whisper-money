<?php

namespace App\Enums;

/**
 * The kind of forecast suggestion a user dismissed, so it is not proposed
 * again. `Kept` was a recurring charge the user said they keep; it is no
 * longer written or read, and stays for the rows already stored. It never
 * hides a suggestion.
 */
enum ForecastSuggestionKind: string
{
    case Recurring = 'recurring';
    case Annual = 'annual';
    case Transfer = 'transfer';
    case Spike = 'spike';
    case Kept = 'kept';
}
