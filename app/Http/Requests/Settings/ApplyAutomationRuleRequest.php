<?php

namespace App\Http\Requests\Settings;

use Illuminate\Foundation\Http\FormRequest;

class ApplyAutomationRuleRequest extends FormRequest
{
    public function authorize(): bool
    {
        return $this->user() !== null;
    }

    /**
     * @return array<string, mixed>
     */
    public function rules(): array
    {
        return [
            'only_uncategorized' => ['sometimes', 'boolean'],
            'excluded_ids' => ['sometimes', 'array', 'max:10000'],
            'excluded_ids.*' => ['uuid'],
        ];
    }

    /**
     * Matching transactions the user unticked in the preview.
     *
     * @return array<int, string>
     */
    public function excludedIds(): array
    {
        return array_values(array_map('strval', $this->validated('excluded_ids', [])));
    }
}
