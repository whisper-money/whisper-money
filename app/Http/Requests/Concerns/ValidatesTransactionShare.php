<?php

namespace App\Http\Requests\Concerns;

use Illuminate\Foundation\Http\FormRequest;

/**
 * The user's share of a transaction, overriding its account's share for that
 * row.
 *
 * @mixin FormRequest
 */
trait ValidatesTransactionShare
{
    /**
     * 0 to 100 with at most two decimals (0 is "none of it is mine", unlike an
     * account's share). Null resets the row to its account's share.
     *
     * @return array<string, list<string>>
     */
    protected function transactionShareRules(): array
    {
        return [
            'ownership_percentage' => ['nullable', 'numeric', 'between:0,100', 'decimal:0,2'],
        ];
    }

    /**
     * Whether the request sets the share (null included, which resets it).
     */
    public function setsTransactionShare(): bool
    {
        return $this->has('ownership_percentage');
    }
}
