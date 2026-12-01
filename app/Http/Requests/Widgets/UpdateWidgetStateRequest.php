<?php

namespace App\Http\Requests\Widgets;

use Illuminate\Foundation\Http\FormRequest;

/**
 * One state key of a user widget and its new value, as `useWidgetState`'s
 * setter sends it from the dashboard. Whether the widget declares the key
 * and the value fits its type is the widget's own schema to say
 * (WidgetDefinitionService::setState()).
 */
class UpdateWidgetStateRequest extends FormRequest
{
    /**
     * @return array<string, mixed>
     */
    public function rules(): array
    {
        return [
            'key' => ['required', 'string', 'max:64'],
            // Any JSON value but null: false, 0, "" and [] are values too.
            'value' => ['present', 'not_in:null'],
        ];
    }

    public function key(): string
    {
        return $this->validated('key');
    }

    public function value(): mixed
    {
        return $this->input('value');
    }
}
