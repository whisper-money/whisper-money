<?php

namespace App\Http\Requests\Forecast;

/**
 * Opening one of the user's recurring charges, named by the key in the URL.
 */
class ShowRecurringChargeRequest extends RecurringChargeRequest
{
    protected function prepareForValidation(): void
    {
        $this->merge(['key' => $this->route('key')]);
    }
}
