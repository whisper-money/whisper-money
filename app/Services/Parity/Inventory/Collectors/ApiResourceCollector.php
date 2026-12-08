<?php

namespace App\Services\Parity\Inventory\Collectors;

use Illuminate\Http\Resources\Json\JsonResource;

/**
 * Every public API v1 resource under `app/Http/Resources/V1`, with the
 * top-level fields its `toArray()` returns.
 */
class ApiResourceCollector extends ArrayShapeCollector
{
    public function kind(): string
    {
        return 'api-resource';
    }

    protected function directory(): string
    {
        return 'Http/Resources/V1';
    }

    protected function parent(): string
    {
        return JsonResource::class;
    }

    protected function method(): string
    {
        return 'toArray';
    }

    protected function label(): string
    {
        return 'fields';
    }
}
