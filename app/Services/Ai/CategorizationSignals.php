<?php

namespace App\Services\Ai;

use App\Models\Transaction;
use App\Support\Money;

/**
 * What a categorization backend is told about one transaction. The "text" is
 * the description as the bank or import delivered it, since that is what the
 * rules learned from the answer match on; when the user renamed the row, their
 * name for it rides along as "user_description", a strong hint of what it is.
 */
class CategorizationSignals
{
    /**
     * @return array{text: string, user_description?: string, amount: float, direction: string, creditor_name: ?string, debtor_name: ?string}
     */
    public static function for(Transaction $transaction): array
    {
        $signals = ['text' => $transaction->sourceDescriptionOrDescription()];

        if ($transaction->isDescriptionEdited()) {
            $signals['user_description'] = (string) $transaction->description;
        }

        return $signals + [
            'amount' => Money::toMajor($transaction->amount, $transaction->currency_code),
            'direction' => $transaction->amount < 0 ? 'outflow' : 'inflow',
            'creditor_name' => $transaction->creditor_name,
            'debtor_name' => $transaction->debtor_name,
        ];
    }
}
