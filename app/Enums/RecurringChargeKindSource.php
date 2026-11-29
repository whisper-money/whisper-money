<?php

namespace App\Enums;

/**
 * Who gave a recurring charge its kind: the user, by moving it to a tab, or
 * the AI, which classifies the charges of Pro users with AI consent.
 */
enum RecurringChargeKindSource: string
{
    case User = 'user';
    case Ai = 'ai';
}
