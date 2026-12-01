<?php

namespace App\Http\Requests\Widgets;

use Closure;

/**
 * What the page sends when a widget loads one of its lazy data calls
 * (useLazyWidgetData().load(params)): the dashboard's variables, as for the
 * rest of its data, and `params`, a JSON object of the endpoint parameters
 * to read with instead of the manifest's. Which parameters the endpoint takes
 * and what they may hold is the endpoint's to say
 * (WidgetDefinitionService::loadLazy()).
 */
class LoadLazyWidgetDataRequest extends WidgetDataRequest
{
    /**
     * A query string is no place for more; no endpoint takes that much.
     */
    private const int MaxParamsLength = 4_000;

    /**
     * @return array<string, mixed>
     */
    public function rules(): array
    {
        return [
            ...parent::rules(),
            'params' => ['sometimes', 'string', 'max:'.self::MaxParamsLength, function (string $attribute, mixed $value, Closure $fail): void {
                $decoded = json_decode($value, true);

                if (! is_array($decoded) || ($decoded !== [] && array_is_list($decoded))) {
                    $fail('The params must be a JSON object of the endpoint\'s parameters.');
                }
            }],
        ];
    }

    /**
     * The parameters to read with over the manifest's, by name.
     *
     * @return array<string, mixed>
     */
    public function overrides(): array
    {
        $params = $this->validated('params');

        return $params === null ? [] : json_decode($params, true);
    }
}
