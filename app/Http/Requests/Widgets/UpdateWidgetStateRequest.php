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
            'value' => ['present'],
        ];
    }

    /**
     * Read the value as sent. The global TrimStrings and
     * ConvertEmptyStringsToNull middleware would otherwise rewrite it: an
     * empty string would arrive as null and be refused, and text the user
     * typed would lose its spaces.
     */
    protected function prepareForValidation(): void
    {
        $sent = json_decode($this->getContent(), true);

        if (is_array($sent) && array_key_exists('value', $sent)) {
            $this->merge(['value' => $sent['value']]);
        }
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
