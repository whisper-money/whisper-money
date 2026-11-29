<?php

namespace App\Enums;

/**
 * What a recurring charge is to the user: a subscription they could cancel,
 * or a fixed cost (rent, a loan, insurance) they live with.
 */
enum RecurringChargeKind: string
{
    case Subscription = 'subscription';
    case Fixed = 'fixed';
}
