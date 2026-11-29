<?php

namespace App\Http\Requests\Forecast;

use Illuminate\Foundation\Http\FormRequest;

/**
 * The recurring charges the panel showed as new when the user opened it, by
 * their keys (see RecurringCharge::$key). The keys are not looked up among
 * the user's charges: a seen key only ever touches the user's own rows in
 * their space, so one that names no charge of theirs changes nothing they
 * see, and the detector does not run again for it.
 */
class MarkRecurringChargesSeenRequest extends FormRequest
{
    /** More keys than any space has charges: a bound on what one request writes. */
    private const MAX_KEYS = 500;

    public function authorize(): bool
    {
        return true;
    }

    /**
     * @return array<string, list<string>>
     */
    public function rules(): array
    {
        return [
            'keys' => ['required', 'array', 'list', 'max:'.self::MAX_KEYS],
            'keys.*' => ['required', 'string', 'size:40', 'distinct'],
        ];
    }

    /**
     * @return list<string>
     */
    public function keys(): array
    {
        return array_values($this->validated('keys'));
    }
}
