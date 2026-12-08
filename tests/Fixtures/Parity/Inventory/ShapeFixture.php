<?php

namespace Tests\Fixtures\Parity\Inventory;

/**
 * Code the static array-key reader is pointed at.
 */
class ShapeFixture
{
    /**
     * @return array<string, mixed>
     */
    public function rules(): array
    {
        $rules = [
            'name' => ['required', 'string'],
            'options' => ['nested' => 'not a field'],
        ];

        $rules['amount'] = 'integer';

        if ($this->wantsMore()) {
            return [...$rules, 'extra' => 'string'];
        }

        return $rules;
    }

    private function wantsMore(): bool
    {
        return true;
    }
}
