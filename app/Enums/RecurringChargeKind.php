<?php

namespace App\Enums;

/**
 * What a recurring charge is to the user: a subscription they could cancel,
 * a fixed cost (rent, a loan, insurance) they live with, or not a recurring
 * charge at all (purchases that only happened to repeat), which only the user
 * can say and which takes the charge out of the list (see
 * RecurringChargesPresenter).
 */
enum RecurringChargeKind: string
{
    case Subscription = 'subscription';
    case Fixed = 'fixed';
    case NotRecurring = 'not_recurring';

    /**
     * The kinds the AI may give a charge: never NotRecurring.
     *
     * @return list<self>
     */
    public static function aiChoices(): array
    {
        return [self::Subscription, self::Fixed];
    }
}
