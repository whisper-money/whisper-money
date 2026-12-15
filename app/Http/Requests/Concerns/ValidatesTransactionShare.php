<?php

namespace App\Http\Requests\Concerns;

use App\Features\TransactionShare;
use Illuminate\Foundation\Http\FormRequest;
use Laravel\Pennant\Feature;

/**
 * The user's share of a transaction, overriding its account's share for that
 * row. Only accepted behind the TransactionShare flag: with it off the field
 * has no rule, so it never reaches the validated data and is ignored.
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
        if (! $this->acceptsTransactionShare()) {
            return [];
        }

        return [
            'ownership_percentage' => ['nullable', 'numeric', 'between:0,100', 'decimal:0,2'],
        ];
    }

    /**
     * Whether the request sets the share, flag included.
     */
    public function setsTransactionShare(): bool
    {
        return $this->acceptsTransactionShare() && $this->has('ownership_percentage');
    }

    private function acceptsTransactionShare(): bool
    {
        return Feature::for($this->user())->active(TransactionShare::class);
    }
}
