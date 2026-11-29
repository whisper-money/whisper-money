<?php

namespace App\Http\Requests\Forecast;

use App\Enums\RecurringChargeKind;
use Illuminate\Validation\Rule;

/**
 * Moving one of the user's recurring charges to Subscriptions or Fixed.
 */
class UpdateRecurringChargeKindRequest extends RecurringChargeRequest
{
    /**
     * @return array<string, list<mixed>>
     */
    public function rules(): array
    {
        return [
            ...parent::rules(),
            'kind' => ['required', Rule::enum(RecurringChargeKind::class)],
        ];
    }

    public function kind(): RecurringChargeKind
    {
        return RecurringChargeKind::from((string) $this->validated('kind'));
    }
}
